//! Reproducible non-UI benchmark using two disposable stores and a real encrypted TCP connection.
use anyhow::{Result, ensure};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use serde_json::{Value, json};
use std::{
    hint::black_box,
    io::Write,
    net::{Ipv4Addr, TcpListener, TcpStream},
    thread,
    time::Instant,
};
#[cfg(feature = "qa")]
#[path = "support/interop.rs"]
mod interop;
#[path = "support/lan.rs"]
mod lan;
#[path = "../../core/tests/fixtures/mixed.rs"]
mod mixed;
use mixed::sample;
use tap2v_core::{Capture, Library, PasteMode, compose, now_ms};
use tap2v_sync::{Channel, Identity, Peer, exchange, exchange_observed};
use tempfile::tempdir;

const ITERATIONS: usize = 1_000;
fn timed<T>(samples: &mut Vec<f64>, op: impl FnOnce() -> Result<T>) -> Result<T> {
    let t = Instant::now();
    let value = op()?;
    samples.push(t.elapsed().as_secs_f64() * 1000.);
    Ok(value)
}
fn summary(name: &str, scale: usize, times: &[f64]) -> Value {
    let mut sorted = times.to_vec();
    sorted.sort_by(f64::total_cmp);
    let q = |pct: usize| (sorted[(pct * sorted.len()).div_ceil(100) - 1] * 1000.).round() / 1000.;
    json!({"name":format!("{scale} · {name}"),"n":times.len(),"p50":q(50),"p95":q(95),
        "p99":q(99),"max":q(100),"over":times.iter().filter(|x|**x>30.).count(),"samples":times})
}

fn run(count: usize, report: &mut Vec<Value>) -> Result<()> {
    let left = tempdir()?;
    let right = tempdir()?;
    let mut db = Library::open(left.path())?;
    let t = now_ms();
    for i in 0..count {
        db.capture(sample(i), t + i as i64)?;
    }
    ensure!(db.index.all().len() == count, "fixture count");
    let mut initial = Vec::with_capacity(ITERATIONS);
    for _ in 0..ITERATIONS {
        let (page, more) = timed(&mut initial, || Library::open_panel(left.path()))?;
        ensure!(
            more && page.index.all() == &db.index.all()[..96],
            "first-page order"
        );
    }
    report.push(summary("热缓存重开最近记录", count, &initial));
    let alice = Identity::create()?;
    let bob = Identity::create()?;
    let l = TcpListener::bind("127.0.0.1:0")?;
    let address = l.local_addr()?;
    let to_bob = Peer {
        address,
        key: bob.public,
    };
    let to_alice = Peer {
        address,
        key: alice.public,
    };
    let peer_key = format!("lan:{}", B64.encode(bob.public));
    let mut remote = Library::open(right.path())?;
    db.acknowledge(&peer_key, count as i64)?;
    let receiver = thread::spawn(move || -> Result<usize> {
        let mut chan = Channel::accept(l.accept()?.0, &bob, &[to_alice])?;
        for _ in 0..ITERATIONS {
            exchange(&mut chan, &mut remote, false)?;
        }
        Ok(remote.index.all().len())
    });
    let mut ch = Channel::connect(TcpStream::connect(address)?, &alice, &to_bob)?;
    let mut search = vec![];
    let mut save = vec![];
    let mut paste = vec![];
    let mut sync = vec![];
    let mut spikes = Vec::new();
    for i in 0..ITERATIONS {
        let query = match i % 4 {
            0 => "项目 release 17",
            1 => "example.org/7",
            2 => "项目 标签",
            _ => "missing-needle-12345",
        };
        let hits = timed(&mut search, || db.index.search(None, query, t))?;
        black_box(hits.len());
        let payload = Capture::text(format!("{i:08}{}", "x".repeat(1016)));
        let mut previous = Instant::now();
        let id = timed(&mut save, || {
            db.capture_observed(payload, now_ms() + count as i64, |phase| {
                let at = Instant::now();
                let ms = at.duration_since(previous).as_secs_f64() * 1000.;
                if ms > 1. {
                    spikes.push((i, phase, ms));
                }
                previous = at;
            })
        })?
        .unwrap();
        let pasteboard = timed(&mut paste, || compose(&[db.clip(&id)?], PasteMode::Plain))?;
        ensure!(pasteboard.items[0].text.len() == 1024);
        timed(&mut sync, || exchange(&mut ch, &mut db, true))?;
    }
    ensure!(receiver.join().unwrap()? == ITERATIONS, "delivery count");
    for (name, samples) in [
        ("搜索索引", search),
        ("写入历史", save),
        ("读取并准备粘贴", paste),
        ("加密回环至对端确认", sync),
    ] {
        let mut row = summary(name, count, &samples);
        if name == "写入历史" {
            row["phase_over_1ms"] = json!(spikes);
        }
        report.push(row);
    }
    Ok(())
}
/// A two-process benchmark. The test driver passes public keys over stdin,
/// never using discovery, a production profile, a clipboard or a fixed key.
/// The guest dials the listener so Android emulator NAT needs no port forwarding.
fn peer_run(
    role: &str,
    count: usize,
    reopen: bool,
    service: bool,
    lan: Option<Ipv4Addr>,
) -> Result<()> {
    ensure!(matches!(count, 10_000 | 100_000));
    let dialer = role == "guest";
    let directory = tempdir()?;
    let mut db = Library::replica(directory.path())?;
    let t = now_ms() - count as i64;
    for i in 0..count {
        db.capture(sample(i), t + i as i64)?;
    }
    if reopen {
        // Model devices that are already populated, without suppressing the
        // separate, more demanding immediately-after-import run.
        drop(db);
        db = Library::replica(directory.path())?;
        ensure!(
            db.report()?.history == count,
            "incomplete seed after reopen"
        );
    }
    let identity = Identity::create()?;
    let address = lan.unwrap_or(Ipv4Addr::LOCALHOST);
    let server = if dialer {
        None
    } else {
        Some(TcpListener::bind((address, 0))?)
    };
    let port = if let Some(listener) = &server {
        listener.local_addr()?.port()
    } else {
        1
    };
    let invite = format!("tap2v1@{address}:{port}#{}", B64.encode(identity.public));
    if lan.is_some() {
        // Keep invitations out of the JSON saved by stdout redirection.
        eprintln!("{invite}");
        eprintln!("Enter the other device's test invitation. Enter it on the host first.");
    } else {
        println!("{invite}");
        std::io::stdout().flush()?;
    }
    let mut code = String::new();
    std::io::stdin().read_line(&mut code)?;
    let peer = Peer::parse(code.trim())?;
    if let Some(local) = lan {
        lan::check_pair(local, peer.address.ip())?;
    }
    let key = format!("lan:{}", B64.encode(peer.key));
    db.acknowledge(&key, count as i64)?;
    let io = if let Some(server) = server {
        server.accept()?.0
    } else if lan.is_some() {
        TcpStream::connect_timeout(&peer.address, std::time::Duration::from_secs(10))?
    } else {
        TcpStream::connect(peer.address)?
    };
    if let Some(local) = lan {
        lan::check_route(&io, local, peer.address.ip())?;
    }
    let begin = Instant::now();
    let channel = if dialer {
        Channel::connect(io, &identity, &peer)?
    } else {
        Channel::accept(io, &identity, &[peer])?
    };
    let handshake_ms = begin.elapsed().as_secs_f64() * 1000.;
    let mut channel = Some(channel);
    if lan.is_some() {
        lan::agree(channel.as_mut().unwrap(), dialer, count, reopen)?;
    }
    #[cfg(feature = "qa")]
    let (tx, rx) = std::sync::mpsc::channel();
    #[cfg(feature = "qa")]
    let session = if service {
        let mut step = Instant::now();
        let worker = tap2v_sync::Service::connected(
            directory.path().into(),
            identity,
            channel.take().unwrap(),
            move |n, phase| {
                let at = Instant::now();
                let ms = at.duration_since(step).as_secs_f64() * 1000.;
                if ms > 3. && n < 2 * ITERATIONS {
                    let tag = if n < ITERATIONS { "h" } else { "g" };
                    let _ = tx.send((tag, n % ITERATIONS, phase, ms));
                }
                step = at;
            },
        );
        ensure!(worker.wait()? == tap2v_sync::Status::Connected);
        Some(worker)
    } else {
        None
    };
    #[cfg(not(feature = "qa"))]
    ensure!(!service, "rebuild with --features qa for service timing");
    let mut times = Vec::with_capacity(ITERATIONS);
    let mut results = Vec::new();
    let mut spikes = Vec::new();
    let mut confirmed = Vec::with_capacity(ITERATIONS);
    // Both devices send and receive 1,000 distinct, exactly 1 KiB text clips.
    for guest_sends in [false, true] {
        let sender = guest_sends == dialer;
        let tag = if guest_sends { "g" } else { "h" };
        for i in 0..ITERATIONS {
            // Service workers are woken by the local commit. Start before the
            // capture to avoid omitting work that overlaps the notifying thread.
            let start = Instant::now();
            if sender {
                let clip = Capture::text(format!("{tag}{i:07}{}", "x".repeat(1016)));
                let mut previous = start;
                let saved = db.capture_observed(clip, now_ms(), |phase| {
                    if service {
                        let at = Instant::now();
                        let ms = at.duration_since(previous).as_secs_f64() * 1000.;
                        if ms > 3. {
                            spikes.push((tag, i, phase, ms));
                        }
                        previous = at;
                    }
                })?;
                ensure!(saved.is_some());
            }
            let begin = if service { start } else { Instant::now() };
            #[cfg(feature = "qa")]
            if let Some(worker) = &session {
                // For a sender this is posted only after the encrypted response
                // and local cursor transaction. Include the normal idle interval.
                ensure!(
                    worker.wait()? == tap2v_sync::Status::Changed(1),
                    "missing payload or unexpected echo in service"
                );
                if sender {
                    times.push(begin.elapsed().as_secs_f64() * 1000.);
                }
                continue;
            }
            let mut step = begin;
            let n = exchange_observed(
                channel.as_mut().unwrap(),
                &mut db,
                // Service::start dials from the lower-key device, which always
                // initiates the exchange. Keep this ordering through the entire
                // session, including the first packet after the IK handshake.
                dialer,
                || true,
                |phase| {
                    let at = Instant::now();
                    // For either sending direction, "response" follows the
                    // authenticated reply and precedes the local cursor write.
                    // Use the same start as the original inclusive measurement.
                    if sender && phase == "response" {
                        confirmed.push(at.duration_since(begin).as_secs_f64() * 1000.);
                    }
                    let ms = at.duration_since(step).as_secs_f64() * 1000.;
                    if ms > 3. {
                        spikes.push((tag, i, phase, ms));
                    }
                    step = at;
                },
            )?;
            if sender {
                times.push(begin.elapsed().as_secs_f64() * 1000.);
            }
            ensure!(n == 1, "missing payload or unexpected echo");
        }
        if sender {
            let direction = if guest_sends {
                "客机 → 主机"
            } else {
                "主机 → 客机"
            };
            let mut row = summary(direction, count, &times);
            if !service {
                ensure!(confirmed.len() == ITERATIONS, "incomplete confirmations");
                ensure!(
                    confirmed
                        .iter()
                        .zip(&times)
                        .all(|(ack, total)| ack <= total),
                    "confirmation timestamp out of bounds"
                );
                row["ack_received_ms"] = json!(confirmed);
            }
            results.push(row);
        }
    }
    #[cfg(feature = "qa")]
    {
        drop(session);
        spikes.extend(rx.try_iter());
    }
    // Reopen to verify the receiver's ACK was backed by durable data.
    drop(db);
    let db = Library::replica(directory.path())?;
    ensure!(
        db.report()?.history == count + 2 * ITERATIONS,
        "unexpected delivery count"
    );
    for (batch, tag) in ["h", "g"].into_iter().enumerate() {
        let first = count + batch * ITERATIONS;
        let records = db.changes_since(first as i64, ITERATIONS)?;
        ensure!(records.len() == ITERATIONS, "incomplete batch");
        for (i, (n, change)) in records.into_iter().enumerate() {
            ensure!(n == (first + i + 1) as i64, "out-of-order delivery");
            let expected = Capture::text(format!("{tag}{i:07}{}", "x".repeat(1016)));
            ensure!(db.clip(&change.id)? == expected, "payload mismatch on disk");
        }
    }
    if let Some(local) = lan {
        return lan::finish(
            channel.as_mut().unwrap(),
            dialer,
            local,
            count,
            reopen,
            confirmed,
            times,
        );
    }
    results[0]["phase_over_3ms"] = json!(spikes);
    results[0]["handshake_ms"] = json!(handshake_ms);
    println!("{}", serde_json::to_string(&results)?);
    Ok(())
}
/// Isolate the receiver's SQLite transactions across several full WAL cycles.
/// The delay simulates an established peer delivering successive 1 KiB messages.
/// It is outside each timed call. No transfer or acknowledgment is claimed here.
fn receive_burst(count: usize, report: &mut Vec<Value>) -> Result<()> {
    use tap2v_core::{Change, Content, Version, random_id};
    let directory = tempdir()?;
    let device = random_id()?;
    let change = |i: usize, data: Capture| -> Result<Change> {
        Ok(Change {
            id: random_id()?,
            version: Version {
                clock: i as i64 + 1,
                device: device.clone(),
            },
            content: Content::Clip {
                title: String::new(),
                copied_ms: now_ms(),
                data,
            },
        })
    };
    let mut db = Library::replica(directory.path())?;
    for first in (0..count).step_by(400) {
        let chunk = (first..first + 400)
            .map(|i| change(i, sample(i)))
            .collect::<Result<Vec<_>>>()?;
        ensure!(db.merge(&chunk)? == chunk.len());
    }
    drop(db);
    let mut db = Library::replica(directory.path())?;
    db.acknowledge(&device, count as i64)?;
    let mut expected = Vec::new();
    for part in 0..12 {
        let mut samples = Vec::with_capacity(ITERATIONS);
        let mut spikes = Vec::new();
        for n in 0..ITERATIONS {
            let i = count + part * ITERATIONS + n;
            let item = change(i, Capture::text(format!("{i:08}{}", "y".repeat(1016))))?;
            expected.push(item.id.clone());
            let mut prev = Instant::now();
            let saved = timed(&mut samples, || {
                db.merge_observed(Some(&device), &[item], &mut |phase| {
                    let at = Instant::now();
                    let ms = (at - prev).as_secs_f64() * 1000.;
                    if ms > 1. {
                        spikes.push((n, phase, ms));
                    }
                    prev = at;
                })
            })?;
            ensure!(saved == 1);
            thread::sleep(std::time::Duration::from_micros(540));
        }
        let mut result = summary(&format!("持续落库 · 第 {} 千条", part + 1), count, &samples);
        result["phase_over_1ms"] = json!(spikes);
        report.push(result);
    }
    drop(db);
    let db = Library::replica(directory.path())?;
    ensure!(db.report()?.history == count + expected.len());
    ensure!(db.cursor(&device)? == (count + expected.len()) as i64);
    for (n, id) in expected.iter().enumerate() {
        let i = count + n;
        ensure!(db.clip(id)? == Capture::text(format!("{i:08}{}", "y".repeat(1016))));
    }
    Ok(())
}
fn main() -> Result<()> {
    let args = std::env::args().collect::<Vec<_>>();
    #[cfg(feature = "qa")]
    if args.len() == 3 && args[1] == "--interop" {
        return interop::run(args[2].parse()?);
    }
    if args.len() >= 3 && matches!(args[1].as_str(), "host" | "guest") {
        let options = &args[3..];
        return peer_run(
            &args[1],
            args[2].parse()?,
            options.iter().any(|s| s == "--reopen"),
            options.iter().any(|s| s == "--service"),
            lan::interface(options)?,
        );
    }
    let receive = args[1..] == ["--receive"];
    ensure!(args.len() == 1 || receive, "invalid benchmark arguments");
    let mut report = Vec::new();
    for n in [10_000, 100_000] {
        if receive {
            receive_burst(n, &mut report)?;
        } else {
            run(n, &mut report)?;
        }
        eprintln!("sampled {n}");
    }
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}
