//! Optional two-device measurement. Only the standalone example links this code.
//! Both sides create fresh stores, explicitly pair, then exchange timing arrays
//! on the authenticated connection after checking the received records on disk.
use super::{ITERATIONS, summary};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::net::{IpAddr, Ipv4Addr, TcpStream};
use tap2v_core::SyncTransport;

pub fn interface(options: &[String]) -> Result<Option<Ipv4Addr>> {
    let mut address = None;
    for option in options {
        if matches!(option.as_str(), "--reopen" | "--service") {
            continue;
        }
        let ip: Ipv4Addr = option
            .strip_prefix("--lan=")
            .context("unknown option")?
            .parse()?;
        ensure!(address.is_none(), "select one network interface");
        ensure!(
            ip.is_private() || ip == Ipv4Addr::LOCALHOST,
            "use a private LAN address or 127.0.0.1"
        );
        address = Some(ip);
    }
    ensure!(
        address.is_none() || !options.iter().any(|s| s == "--service"),
        "LAN receipt timing requires direct exchange"
    );
    Ok(address)
}

pub fn check_pair(local: Ipv4Addr, remote: IpAddr) -> Result<()> {
    let IpAddr::V4(ip) = remote else {
        anyhow::bail!("IPv4 peer required")
    };
    if local == Ipv4Addr::LOCALHOST {
        ensure!(ip == local, "loopback requires two local endpoints");
    } else {
        ensure!(
            ip.is_private() && ip != local,
            "choose a different private LAN endpoint"
        );
    }
    Ok(())
}

pub fn check_route(stream: &TcpStream, local: Ipv4Addr, remote: IpAddr) -> Result<()> {
    ensure!(
        stream.local_addr()?.ip() == local && stream.peer_addr()?.ip() == remote,
        "connection does not match the paired interfaces"
    );
    Ok(())
}

fn swap(channel: &mut impl SyncTransport, dialer: bool, data: &[u8]) -> Result<Vec<u8>> {
    if dialer {
        channel.send(data)?;
        channel.receive()
    } else {
        let received = channel.receive()?;
        channel.send(data)?;
        Ok(received)
    }
}

pub fn agree(
    channel: &mut impl SyncTransport,
    dialer: bool,
    count: usize,
    reopen: bool,
) -> Result<()> {
    let setup = format!("tap2v-perf-v1/{count}/{reopen}/{ITERATIONS}");
    ensure!(
        swap(channel, dialer, setup.as_bytes())? == setup.as_bytes(),
        "different benchmark settings on the two devices"
    );
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Times {
    ack: Vec<f64>,
    cursor: Vec<f64>,
}

impl Times {
    fn report(self, name: &str, count: usize) -> Result<Value> {
        ensure!(
            self.ack.len() == ITERATIONS
                && self.cursor.len() == ITERATIONS
                && self
                    .ack
                    .iter()
                    .zip(&self.cursor)
                    .all(|(a, c)| a.is_finite() && c.is_finite() && *a > 0. && a <= c),
            "incomplete or inconsistent receipt times"
        );
        Ok(json!({"ack":summary(name,count,&self.ack),"cursor":summary(name,count,&self.cursor)}))
    }
}

pub fn finish(
    channel: &mut impl SyncTransport,
    dialer: bool,
    local: Ipv4Addr,
    count: usize,
    reopen: bool,
    ack: Vec<f64>,
    cursor: Vec<f64>,
) -> Result<()> {
    let ours = Times { ack, cursor };
    let theirs: Times =
        serde_json::from_slice(&swap(channel, dialer, &serde_json::to_vec(&ours)?)?)?;
    let (host, guest) = if dialer {
        (theirs, ours)
    } else {
        (ours, theirs)
    };
    let result = json!({
        "format":"tap2v-lan-v1",
        "route":if local.is_loopback(){"loopback"}else{"private-ipv4"},
        "reopen":reopen,
        "history":count,
        "bytes":1024,
        "directions":[host.report("主机 → 客机",count)?,guest.report("客机 → 主机",count)?]
    });
    println!("{}", serde_json::to_string(&result)?);
    Ok(())
}
