//! Game client side of the protocol.

use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use crate::conn::Conn;
use crate::protocol::{ClientMsg, DEFAULT_PORT, PROTOCOL, ServerMsg};

pub struct Client {
    conn: Conn,
    /// Messages that arrived together with the Welcome, not yet returned.
    pending: Vec<ServerMsg>,
    pub id: u32,
    pub seed: u32,
    pub time: f32,
    pub spawn: [f32; 3],
}

impl Client {
    /// Connects and completes the handshake (blocks up to `timeout`).
    /// `addr`: `host:port`, or just `host` for the default port.
    pub fn connect(
        addr: &str,
        name: &str,
        view: u8,
        look: crate::protocol::Look,
        timeout: Duration,
    ) -> Result<Client, String> {
        let full = if addr.contains(':') {
            addr.to_string()
        } else {
            format!("{addr}:{DEFAULT_PORT}")
        };
        let target = full
            .to_socket_addrs()
            .map_err(|e| format!("cannot resolve {full}: {e}"))?
            .next()
            .ok_or_else(|| format!("cannot resolve {full}"))?;
        let stream = TcpStream::connect_timeout(&target, timeout)
            .map_err(|e| format!("cannot connect to {full}: {e}"))?;
        let mut conn = Conn::new(stream).map_err(|e| e.to_string())?;
        conn.send(
            &ClientMsg::Hello {
                protocol: PROTOCOL,
                name: name.to_string(),
                view,
                look,
            }
            .encode(),
        );
        conn.flush();

        let start = Instant::now();
        let mut early = Vec::new();
        let mut welcome = None;
        while welcome.is_none() {
            if conn.is_closed() {
                return Err("the server closed the connection".into());
            }
            if start.elapsed() > timeout {
                return Err("the server did not answer in time".into());
            }
            for (kind, payload) in conn.receive() {
                match ServerMsg::decode(kind, &payload) {
                    Some(ServerMsg::Reject { reason }) => {
                        return Err(format!("rejected: {reason}"));
                    }
                    Some(ServerMsg::Welcome {
                        id,
                        seed,
                        time,
                        spawn,
                    }) if welcome.is_none() => welcome = Some((id, seed, time, spawn)),
                    Some(m) if welcome.is_some() => early.push(m),
                    _ => return Err("unexpected data from the server".into()),
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let (id, seed, time, spawn) = welcome.unwrap();
        Ok(Client {
            conn,
            pending: early,
            id,
            seed,
            time,
            spawn,
        })
    }

    /// Messages received since the last call (never blocks).
    pub fn poll(&mut self) -> Vec<ServerMsg> {
        let mut out = std::mem::take(&mut self.pending);
        for (kind, payload) in self.conn.receive() {
            match ServerMsg::decode(kind, &payload) {
                Some(m) => out.push(m),
                None => {
                    self.conn.close(); // corrupt stream
                    break;
                }
            }
        }
        out
    }

    pub fn send(&mut self, msg: &ClientMsg) {
        self.conn.send(&msg.encode());
    }

    pub fn flush(&mut self) {
        self.conn.flush();
    }

    pub fn is_closed(&self) -> bool {
        self.conn.is_closed()
    }

    pub fn disconnect(&mut self) {
        self.send(&ClientMsg::Bye);
        self.conn.close();
    }
}
