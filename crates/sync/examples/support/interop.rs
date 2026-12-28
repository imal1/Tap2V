//! Four disposable peers driven by scripts/interop.py. No system clipboard,
//! discovery, existing profile, network listener outside localhost or UI.
use super::mixed;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use std::{
    io::{BufRead, Write},
    net::{IpAddr, Ipv4Addr, TcpListener, TcpStream},
};
use tap2v_core::{
    Capture, Clause, Content, Field, Filter, Item, Library, List, Match, Representation,
};
use tap2v_sync::{Channel, Identity, Peer, exchange, reset_peer};
use tempfile::tempdir;

fn fixture(n: usize) -> Capture {
    match n {
        0 => mixed::sample(2),
        1 => Capture::text("你好 👩🏽‍💻\nTap2V"),
        2 => {
            let mut c = mixed::sample(4);
            // Exercise both external blob storage and multi-frame transfers.
            c.items[0].formats.push(Representation {
                uti: "app.tap2v.qa.external".into(),
                data: (0..180_000).map(|x| (x % 251) as u8).collect(),
            });
            c
        }
        3 => Capture {
            items: vec![Item {
                files: vec!["/tmp/文件 1.pdf".into(), "/tmp/另一个.png".into()],
                ..Default::default()
            }],
            ..Default::default()
        },
        _ => unreachable!(),
    }
}

fn find(db: &Library, n: usize) -> Result<String> {
    let original = fixture(n);
    for row in db.index.all() {
        if db.clip(&row.id)? == original {
            return Ok(row.id.clone());
        }
    }
    bail!("missing or changed fixture {n}")
}

fn organise(db: &mut Library) -> Result<()> {
    let mut list = List::new("收藏", 1, None)?;
    list.add([find(db, 3)?, find(db, 0)?, find(db, 1)?])?;
    db.save_list(list)?;
    db.save_list(List::new(
        "Rich",
        2,
        Some(Filter {
            any: false,
            conditions: vec![Clause::new(Field::Text, Match::Prefix, "release")],
        }),
    )?)
}

fn check(db: &Library, edited: Option<usize>) -> Result<String> {
    let records = db.changes_since(0, 100)?;
    ensure!(records.len() == 6 && db.index.lists.len() == 2);
    let mut records: Vec<_> = records.into_iter().map(|(_, change)| change).collect();
    records.sort_by(|a, b| a.id.cmp(&b.id));
    let list = &db.index.lists[0];
    let rich = find(db, 0)?;
    let files = find(db, 3)?;
    find(db, 2)?;
    let hits = db.index.search(Some(&db.index.lists[1].id), "", 0)?;
    ensure!(hits.len() == 1 && hits[0].id == rich);
    if let Some(winner) = edited {
        ensure!(list.members == [files, rich] && db.index.all().len() == 3);
        ensure!(
            hits[0].title == format!("并发修改 {winner}"),
            "wrong conflict winner"
        );
        ensure!(
            records
                .iter()
                .filter(|r| matches!(r.content, Content::Deleted))
                .count()
                == 1
        );
    } else {
        ensure!(list.members == [files, rich, find(db, 1)?] && db.index.all().len() == 4);
    }
    // Compare the complete versioned records without printing any payload.
    Ok(Capture::text(serde_json::to_string(&records)?).fingerprint())
}

fn exchange_until_idle(
    db: &mut Library,
    me: &Identity,
    listener: &TcpListener,
    code: &str,
    dialer: bool,
    replay: bool,
) -> Result<usize> {
    let peer = Peer::parse(code)?;
    let nat = IpAddr::V4(Ipv4Addr::new(10, 0, 2, 2));
    ensure!(
        peer.address.ip().is_loopback()
            || (cfg!(target_os = "android") && peer.address.ip() == nat)
    );
    if replay {
        reset_peer(db, &peer)?;
    }
    let mut channel = if dialer {
        Channel::connect(TcpStream::connect(peer.address)?, me, &peer)?
    } else {
        Channel::accept(listener.accept()?.0, me, &[peer])?
    };
    let mut total = 0;
    for _ in 0..48 {
        let sent = exchange(&mut channel, db, dialer)?;
        if sent == 0 {
            return Ok(total);
        }
        total += sent;
    }
    bail!("replication did not settle")
}

fn announce(message: impl std::fmt::Display) -> Result<()> {
    println!("{message}");
    std::io::stdout().flush()?;
    Ok(())
}

pub(super) fn run(slot: usize) -> Result<()> {
    ensure!(slot < 4);
    let root = tempdir()?;
    let mut db = Library::open(root.path())?;
    let mut identity = Identity::load(&db)?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    announce(format!(
        "tap2v1@{}#{}",
        listener.local_addr()?,
        B64.encode(identity.public)
    ))?;
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let (op, arg) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
        match op {
            "seed" => {
                let time = 1_750_000_000_000 + slot as i64;
                let id = db.capture(fixture(slot), time)?.context("capture")?;
                ensure!(db.capture(fixture(slot), time + 1)? == Some(id));
                let mut hidden = Capture::text("excluded");
                hidden.items.push(Item {
                    formats: vec![Representation {
                        uti: "org.nspasteboard.ConcealedType".into(),
                        data: vec![1],
                    }],
                    ..Default::default()
                });
                ensure!(db.capture(hidden, time + 2)?.is_none());
                ensure!(db.index.all().len() == 1);
            }
            "check-private" => {
                let key = format!("tap2v-cloud:{}", "A".repeat(43));
                let mut secondary = Capture::text("unmarked");
                for bytes in [
                    [vec![0xff; 45_000], key.as_bytes().to_vec()].concat(),
                    key.encode_utf16().flat_map(u16::to_be_bytes).collect(),
                ] {
                    secondary.items.push(Item {
                        formats: vec![Representation {
                            uti: "app.tap2v.qa.opaque".into(),
                            data: bytes,
                        }],
                        ..Default::default()
                    });
                    ensure!(db.capture(secondary.clone(), 1)?.is_none());
                    secondary.items.pop();
                }
                let mut list = List::new("ordinary", 0, None)?;
                list.name = key;
                ensure!(db.save_list(list).is_err());
                ensure!(db.index.all().len() == 1 && db.changes_since(0, 100)?.len() == 1);
            }
            "lists" => organise(&mut db)?,
            "edit" => {
                let version: usize = arg.parse()?;
                ensure!((4..10).contains(&version));
                db.edit(
                    &find(&db, 0)?,
                    Some(format!("并发修改 {version}")),
                    None,
                    None,
                )?;
            }
            "offline" => {
                let id = find(&db, 0)?;
                db.edit(&id, Some(format!("并发修改 {slot}")), None, None)?;
                if slot == 2 {
                    let target = find(&db, 1)?;
                    drop(db.remove(&[target])?);
                    let id = db.index.lists[0].id.clone();
                    ensure!(db.index.search(Some(&id), "", 0)?.len() == 2);
                    ensure!(db.repair_members()? == 1);
                }
                if slot == 1 {
                    let original = find(&db, 3)?;
                    ensure!(db.capture(fixture(3), 1_750_000_000_050)? == Some(original));
                }
                let (_, edited) = db
                    .changes_since(0, 100)?
                    .into_iter()
                    .find(|(_, c)| c.id == id)
                    .context("missing local edit")?;
                announce(serde_json::to_string(&edited.version)?)?;
                continue;
            }
            "reopen" => {
                drop(db);
                db = Library::open(root.path())?;
                let reloaded = Identity::load(&db)?;
                ensure!(reloaded.public == identity.public);
                identity = reloaded;
            }
            "sync" | "replay" | "accept" | "accept-replay" => {
                let sent = exchange_until_idle(
                    &mut db,
                    &identity,
                    &listener,
                    arg,
                    matches!(op, "sync" | "replay"),
                    matches!(op, "replay" | "accept-replay"),
                )?;
                announce(sent)?;
                continue;
            }
            "original" | "updated" => {
                let expected = (op == "updated").then(|| arg.parse()).transpose()?;
                announce(check(&db, expected)?)?;
                continue;
            }
            "quit" => return Ok(()),
            _ => bail!("unknown interop step"),
        }
        announce("ok")?;
    }
    bail!("driver ended early")
}
