//! Non-blocking framed TCP connection: never stalls the game or the server
//! loop. Outgoing frames are buffered and flushed as the socket accepts them.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};

use crate::protocol::split_frames;

/// A peer that sends faster than this is dropped instead of buffering
/// without bound.
const MAX_OUTBOX: usize = 16 << 20;
/// Bytes taken from the socket per `receive`: what a peer sends beyond this
/// waits in the kernel, and TCP slows the peer down.
const READ_BUDGET: usize = 256 << 10;

pub struct Conn {
    stream: TcpStream,
    inbox: Vec<u8>,
    outbox: Vec<u8>,
    closed: bool,
    pub peer: Option<SocketAddr>,
}

impl Conn {
    pub fn new(stream: TcpStream) -> io::Result<Conn> {
        stream.set_nonblocking(true)?;
        stream.set_nodelay(true)?; // small messages: no Nagle delay
        let peer = stream.peer_addr().ok();
        Ok(Conn {
            stream,
            inbox: Vec::new(),
            outbox: Vec::new(),
            closed: false,
            peer,
        })
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Queues an encoded frame.
    pub fn send(&mut self, frame: &[u8]) {
        if self.closed {
            return;
        }
        if self.outbox.len() + frame.len() > MAX_OUTBOX {
            self.closed = true; // peer is not reading: give up on it
            return;
        }
        self.outbox.extend_from_slice(frame);
    }

    /// Writes as much of the queue as the socket takes right now.
    pub fn flush(&mut self) {
        while !self.closed && !self.outbox.is_empty() {
            match self.stream.write(&self.outbox) {
                Ok(0) => self.closed = true,
                Ok(n) => {
                    self.outbox.drain(..n);
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => self.closed = true,
            }
        }
    }

    /// Everything received so far, as complete (type, payload) frames.
    pub fn receive(&mut self) -> Vec<(u8, Vec<u8>)> {
        let mut buf = [0u8; 16 * 1024];
        let mut read = 0;
        while !self.closed && read < READ_BUDGET {
            match self.stream.read(&mut buf) {
                Ok(0) => self.closed = true, // orderly shutdown by the peer
                Ok(n) => {
                    self.inbox.extend_from_slice(&buf[..n]);
                    read += n;
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => self.closed = true,
            }
        }
        match split_frames(&mut self.inbox) {
            Ok(frames) => frames,
            Err(()) => {
                self.closed = true; // corrupt stream
                Vec::new()
            }
        }
    }

    pub fn close(&mut self) {
        self.flush();
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
        self.closed = true;
    }
}
