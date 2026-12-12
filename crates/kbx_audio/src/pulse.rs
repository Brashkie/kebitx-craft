//! Linux audio output: the PulseAudio native protocol spoken directly over
//! the server's Unix socket (PipeWire offers the same one). No libpulse.
//! Without a server, `alsa` plays.

use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use crate::pulseproto::{self as proto, Message};

/// An open stereo 16-bit output refilled in blocks of `len` frames.
pub struct Device {
    sock: UnixStream,
    channel: u32,
    /// Bytes the server has asked for and not received yet.
    wanted: usize,
    inbox: Vec<u8>,
    block: Vec<i16>,
    packet: Vec<u8>,
    broken: bool,
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// Where the server may be listening, best guess first.
fn sockets() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(s) = var("PULSE_SERVER") {
        // `unix:/path` or a plain path; network servers are not supported.
        let p = s.rsplit_once('}').map_or(s.as_str(), |(_, p)| p);
        let p = p.strip_prefix("unix:").unwrap_or(p);
        if p.starts_with('/') {
            v.push(p.into());
        }
    }
    if let Some(d) = var("PULSE_RUNTIME_PATH") {
        v.push(PathBuf::from(d).join("native"));
    }
    if let Some(d) = var("XDG_RUNTIME_DIR") {
        v.push(PathBuf::from(d).join("pulse/native"));
    }
    v
}

/// The shared secret; zeros when there is none (PipeWire does not need it).
fn cookie() -> [u8; 256] {
    let home = var("HOME").map(PathBuf::from);
    let config = var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|h| h.join(".config")));
    let files = [
        var("PULSE_COOKIE").map(PathBuf::from),
        config.map(|c| c.join("pulse/cookie")),
        home.map(|h| h.join(".pulse-cookie")),
    ];
    files
        .into_iter()
        .flatten()
        .find_map(|p| std::fs::read(p).ok()?.try_into().ok())
        .unwrap_or([0; 256])
}

impl Device {
    pub fn open(rate: u32, count: usize, len: usize) -> Option<Device> {
        let sock = sockets().iter().find_map(|p| UnixStream::connect(p).ok())?;
        // A server that does not answer must not hang the game.
        sock.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
        sock.set_write_timeout(Some(Duration::from_secs(2))).ok()?;
        let mut d = Device {
            sock,
            channel: 0,
            wanted: 0,
            inbox: Vec::new(),
            block: vec![0; len * 2],
            packet: Vec::new(),
            broken: false,
        };
        let latency = (count * len * 4) as u32;
        d.call(&proto::auth(0, &cookie()), 0)?;
        d.call(&proto::set_client_name(1, "Kebitx Craft"), 1)?;
        let [channel, _, wanted] =
            d.call(&proto::create_playback(2, rate, latency, "Game sound"), 2)?;
        (d.channel, d.wanted) = (channel, wanted as usize);
        d.sock.set_nonblocking(true).ok()?;
        Some(d)
    }

    /// Sends a command and waits for its reply (set-up only).
    fn call(&mut self, request: &[u8], tag: u32) -> Option<[u32; 3]> {
        self.sock.write_all(request).ok()?;
        loop {
            while let Some(n) = proto::packet_len(&self.inbox)
                .ok()?
                .filter(|&n| self.inbox.len() >= n)
            {
                let packet: Vec<u8> = self.inbox.drain(..n).collect();
                match proto::parse(&packet) {
                    Message::Reply { tag: t, values } if t == tag => return Some(values),
                    Message::Error { code, .. } => {
                        eprintln!("warning: the sound server refused (error {code})");
                        return None;
                    }
                    _ => {}
                }
            }
            let mut buf = [0u8; 4096];
            match self.sock.read(&mut buf) {
                Ok(n) if n > 0 => self.inbox.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                _ => return None,
            }
        }
    }

    /// Reads what the server asked for since the last call.
    fn receive(&mut self) -> Result<(), ()> {
        let mut buf = [0u8; 4096];
        loop {
            match self.sock.read(&mut buf) {
                Ok(n) if n > 0 => self.inbox.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                _ => return Err(()),
            }
        }
        while let Some(n) = proto::packet_len(&self.inbox)?.filter(|&n| self.inbox.len() >= n) {
            match proto::parse(&self.inbox[..n]) {
                Message::Request { channel, bytes } if channel == self.channel => {
                    self.wanted += bytes as usize
                }
                Message::Killed => return Err(()),
                _ => {}
            }
            self.inbox.drain(..n);
        }
        Ok(())
    }

    /// Sends as many blocks as the server asked for, filled by `fill`.
    /// Returns how many. If the server goes away the game goes on, silent.
    pub fn pump(&mut self, mut fill: impl FnMut(&mut [i16])) -> usize {
        if self.broken || self.receive().is_err() {
            self.broken = true;
            return 0;
        }
        let bytes = self.block.len() * 2;
        let mut n = 0;
        while self.wanted >= bytes {
            fill(&mut self.block);
            self.packet.clear();
            self.packet
                .extend_from_slice(&proto::header(bytes, self.channel));
            self.packet
                .extend(self.block.iter().flat_map(|s| s.to_le_bytes()));
            // Blocking (with a time limit): a packet must go out whole.
            let sent = self
                .sock
                .set_nonblocking(false)
                .and_then(|_| self.sock.write_all(&self.packet))
                .and_then(|_| self.sock.set_nonblocking(true));
            if sent.is_err() {
                self.broken = true;
                break;
            }
            self.wanted -= bytes;
            n += 1;
        }
        n
    }
}
