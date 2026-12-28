//! Opt-in, mutually authenticated local synchronisation. Only user-paired keys are accepted.
mod cloud;
mod coordination;
mod service;
pub use cloud::{Cloud, MissingCloudMarker, cloud_key, format_key, parse_cloud_key, reset_cloud};
pub use service::{Service, Status};

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use serde::{Deserialize, Serialize};
use snow::{Builder, TransportState};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream, UdpSocket},
    time::Duration,
};
use tap2v_core::{Change, Library, SyncTransport};

const NOISE: &str = "Noise_IK_25519_ChaChaPoly_SHA256";
const PROLOGUE: &[u8] = b"Tap2V/lan/v1";
pub const PORT: u16 = 49372;
const LIMIT: usize = 192 * 1024 * 1024;
const CHUNK: usize = 60 * 1024;

#[derive(Clone, Serialize, Deserialize)]
pub struct Identity {
    private: [u8; 32],
    pub public: [u8; 32],
}
impl Identity {
    pub fn create() -> Result<Self> {
        let keys = Builder::new(NOISE.parse()?).generate_keypair()?;
        Ok(Self {
            private: keys.private.as_slice().try_into()?,
            public: keys.public.as_slice().try_into()?,
        })
    }
    pub fn load(db: &Library) -> Result<Self> {
        if let Some(value) = db.get("lan_identity")? {
            return Ok(value);
        }
        let identity = Self::create()?;
        db.initialize("lan_identity", &identity)
    }
    pub fn code(&self, port: u16) -> String {
        let addr = UdpSocket::bind("0.0.0.0:0")
            .and_then(|s| {
                // Route selection only. No packet is transmitted.
                s.connect("192.0.2.1:9")?;
                s.local_addr()
            })
            .map(|a| a.ip().to_string())
            .unwrap_or_else(|_| "127.0.0.1".into());
        format!("tap2v1@{addr}:{port}#{}", B64.encode(self.public))
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Peer {
    pub address: SocketAddr,
    pub key: [u8; 32],
}
impl Peer {
    pub fn parse(s: &str) -> Result<Self> {
        let (address, key) = s
            .trim()
            .strip_prefix("tap2v1@")
            .context("invalid pairing code")?
            .split_once('#')
            .context("missing key")?;
        let address: SocketAddr = address.parse()?;
        ensure!(
            is_local(address) && address.port() != 0,
            "LAN address required"
        );
        let key = B64.decode(key)?.as_slice().try_into()?;
        ensure!(key != [0; 32], "empty peer key");
        Ok(Self { address, key })
    }
    pub fn label(&self) -> String {
        format!("{} · {}", self.address, &B64.encode(self.key)[..8])
    }
}
fn is_local(address: SocketAddr) -> bool {
    match address.ip() {
        std::net::IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        std::net::IpAddr::V6(ip) => {
            ip.is_unique_local() || ip.is_loopback() || ip.is_unicast_link_local()
        }
    }
}
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Settings {
    pub lan: bool,
    pub cloud: bool,
    pub peers: Vec<Peer>,
}
impl Settings {
    pub fn pair(&mut self, me: &Identity, peer: Peer) -> Result<()> {
        ensure!(me.public != peer.key, "cannot pair with this device");
        self.peers.retain(|p| p.key != peer.key);
        ensure!(self.peers.len() < 32, "peer limit reached");
        self.peers.push(peer);
        Ok(())
    }
}
pub struct Channel {
    io: TcpStream,
    noise: std::sync::Arc<std::sync::Mutex<TransportState>>,
    pub peer: [u8; 32],
    cipher: Vec<u8>,
    plain: Vec<u8>,
}
fn frame(stream: &mut TcpStream, data: &[u8]) -> Result<()> {
    let len = u16::try_from(data.len())?;
    let mut message = Vec::with_capacity(data.len() + 2);
    message.extend_from_slice(&len.to_be_bytes());
    message.extend_from_slice(data);
    stream.write_all(&message)?;
    Ok(())
}
fn read_frame<'a>(stream: &mut TcpStream, buf: &'a mut [u8]) -> Result<&'a [u8]> {
    let mut header = [0u8; 2];
    stream.read_exact(&mut header)?;
    let n = u16::from_be_bytes(header) as usize;
    ensure!(n > 0 && n <= buf.len(), "invalid frame length");
    stream.read_exact(&mut buf[..n])?;
    Ok(&buf[..n])
}
impl Channel {
    // One reader, one writer. Keep the library's transport state shared so
    // its per-direction message ordering is preserved. No I/O under this lock.
    fn reader(&self) -> Result<Self> {
        Ok(Self {
            io: self.io.try_clone()?,
            noise: self.noise.clone(),
            peer: self.peer,
            cipher: vec![0; 65535],
            plain: vec![0; 65535],
        })
    }
    pub fn connect(io: TcpStream, me: &Identity, peer: &Peer) -> Result<Self> {
        Self::open(io, me, Some(peer), &[])
    }
    pub fn accept(io: TcpStream, me: &Identity, peers: &[Peer]) -> Result<Self> {
        Self::open(io, me, None, peers)
    }
    fn open(mut io: TcpStream, me: &Identity, peer: Option<&Peer>, peers: &[Peer]) -> Result<Self> {
        ensure!(is_local(io.peer_addr()?), "not a LAN connection");
        // Accepted sockets inherit O_NONBLOCK on Darwin when our listener is
        // nonblocking. Handshake and framed transport use read_exact + timeouts.
        io.set_nonblocking(false)?;
        io.set_nodelay(true)?;
        io.set_read_timeout(Some(Duration::from_secs(4)))?;
        io.set_write_timeout(Some(Duration::from_secs(4)))?;
        let builder = Builder::new(NOISE.parse()?)
            .prologue(PROLOGUE)?
            .local_private_key(&me.private)?;
        let mut cipher = vec![0u8; 65535];
        let mut plain = vec![0u8; 65535];
        let mut handshake = if let Some(p) = peer {
            builder.remote_public_key(&p.key)?.build_initiator()?
        } else {
            builder.build_responder()?
        };
        let remote = if let Some(p) = peer {
            let n = handshake.write_message(&[], &mut cipher)?;
            frame(&mut io, &cipher[..n])?;
            handshake.read_message(read_frame(&mut io, &mut cipher)?, &mut plain)?;
            p.key
        } else {
            handshake.read_message(read_frame(&mut io, &mut cipher)?, &mut plain)?;
            let key: [u8; 32] = handshake
                .get_remote_static()
                .context("missing remote identity")?
                .try_into()?;
            ensure!(peers.iter().any(|p| p.key == key), "device is not paired");
            let n = handshake.write_message(&[], &mut cipher)?;
            frame(&mut io, &cipher[..n])?;
            key
        };
        let mut channel = Self {
            io,
            noise: std::sync::Arc::new(std::sync::Mutex::new(handshake.into_transport_mode()?)),
            peer: remote,
            cipher,
            plain,
        };
        // Don't advertise a connected session before both peers can process
        // transport frames. A responder can otherwise "connect" even if its
        // handshake response is lost or the dialer never finishes opening.
        const READY: &[u8] = b"ready/2";
        if peer.is_some() {
            channel.send(READY)?;
            ensure!(channel.receive()? == READY, "peer not ready");
        } else {
            ensure!(channel.receive()? == READY, "peer not ready");
            channel.send(READY)?;
        }
        Ok(channel)
    }
}
impl SyncTransport for Channel {
    fn send(&mut self, data: &[u8]) -> Result<()> {
        ensure!(data.len() <= LIMIT, "sync payload too large");
        for i in 0..data.len().div_ceil(CHUNK).max(1) {
            let start = i * CHUNK;
            let end = data.len().min(start + CHUNK);
            let n = end - start;
            self.plain[0] = u8::from(end == data.len());
            self.plain[1..n + 1].copy_from_slice(&data[start..end]);
            let written = self
                .noise
                .lock()
                .map_err(|_| anyhow::anyhow!("session closed"))?
                .write_message(&self.plain[..n + 1], &mut self.cipher)?;
            frame(&mut self.io, &self.cipher[..written])?;
        }
        Ok(())
    }
    fn receive(&mut self) -> Result<Vec<u8>> {
        let mut msg = Vec::new();
        loop {
            let frame = read_frame(&mut self.io, &mut self.cipher)?;
            let n = self
                .noise
                .lock()
                .map_err(|_| anyhow::anyhow!("session closed"))?
                .read_message(frame, &mut self.plain)?;
            ensure!(
                n >= 1 && self.plain[0] <= 1 && (self.plain[0] == 1 || n == CHUNK + 1),
                "invalid record frame"
            );
            ensure!(msg.len() + n - 1 <= LIMIT, "payload limit exceeded");
            msg.extend_from_slice(&self.plain[1..n]);
            if self.plain[0] == 1 {
                return Ok(msg);
            }
        }
    }
}

pub fn reset_peer(db: &Library, peer: &Peer) -> Result<()> {
    db.reset_cursor(&format!("lan:{}", B64.encode(peer.key)))
}

/// Acknowledge a sequence only after the receiving transaction has committed.
pub fn exchange(channel: &mut Channel, db: &mut Library, initiator: bool) -> Result<usize> {
    exchange_while(channel, db, initiator, || true)
}

fn exchange_while(
    channel: &mut Channel,
    db: &mut Library,
    initiator: bool,
    active: impl Fn() -> bool,
) -> Result<usize> {
    exchange_observed(channel, db, initiator, active, |_| {})
}

/// The observer only receives phase names. Never pass record content to diagnostics.
pub fn exchange_observed(
    channel: &mut Channel,
    db: &mut Library,
    initiator: bool,
    active: impl Fn() -> bool,
    mut phase: impl FnMut(&'static str),
) -> Result<usize> {
    let key = format!("lan:{}", B64.encode(channel.peer));
    let send = |ch: &mut Channel, db: &mut Library| -> Result<Option<i64>> {
        if let Some((seq, c)) = db.next_for_sync(&key)? {
            let payload = serde_json::to_vec(&c)?;
            ensure!(active(), "stopped");
            ch.send(&payload)?;
            Ok(Some(seq))
        } else {
            ch.send(&[])?;
            Ok(None)
        }
    };
    let receive = |ch: &mut Channel,
                   db: &mut Library,
                   observe: &mut dyn FnMut(&'static str)|
     -> Result<usize> {
        let data = ch.receive()?;
        observe("read");
        if data.is_empty() {
            return Ok(0);
        }
        let record: Change = serde_json::from_slice(&data)?;
        ensure!(active(), "stopped");
        db.merge_observed(Some(&key), &[record], observe)?;
        observe("merge");
        Ok(1)
    };
    let (sent, received) = if initiator {
        let sent = send(channel, db)?;
        phase("send");
        let received = receive(channel, db, &mut phase)?;
        if received > 0 {
            channel.send(b"ok")?;
        }
        (sent, received)
    } else {
        let received = receive(channel, db, &mut phase)?;
        let sent = send(channel, db)?;
        phase("send");
        if sent.is_some() {
            ensure!(channel.receive()? == b"ok", "missing acknowledgement");
        }
        (sent, received)
    };
    phase("response");
    if let Some(seq) = sent {
        db.acknowledge(&key, seq)?;
    }
    phase("cursor");
    Ok(usize::from(sent.is_some()) + received)
}
