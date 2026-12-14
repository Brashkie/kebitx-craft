//! A public server against clients that do not play by the rules: raw
//! sockets speaking the real protocol, with the server ticked by hand.

use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use kbx_net::protocol::{PROTOCOL, ServerMsg, split_frames};
use kbx_net::{ClientMsg, Server};
use kbx_voxel::World;
use kbx_voxel::block::AIR;

struct Raw {
    s: TcpStream,
    inbox: Vec<u8>,
    closed: bool,
}

impl Raw {
    fn open(server: &mut Server) -> Raw {
        let s = TcpStream::connect(server.local_addr().unwrap()).unwrap();
        s.set_nonblocking(true).unwrap();
        let r = Raw {
            s,
            inbox: Vec::new(),
            closed: false,
        };
        tick(server, 2);
        r
    }
    fn join(server: &mut Server, name: &str) -> Raw {
        let mut r = Raw::open(server);
        r.send(&ClientMsg::Hello {
            protocol: PROTOCOL,
            name: name.into(),
            view: 4,
            look: [0; 5],
        });
        tick(server, 2);
        assert!(
            r.read()
                .iter()
                .any(|m| matches!(m, ServerMsg::Welcome { .. })),
            "{name} joins"
        );
        r
    }
    fn send(&mut self, m: &ClientMsg) {
        self.s.set_nonblocking(false).unwrap();
        let _ = self.s.write_all(&m.encode());
        self.s.set_nonblocking(true).unwrap();
    }
    /// Everything that arrived (and whether the server hung up).
    fn read(&mut self) -> Vec<ServerMsg> {
        std::thread::sleep(Duration::from_millis(20));
        let mut buf = [0u8; 65536];
        loop {
            match self.s.read(&mut buf) {
                Ok(0) => {
                    self.closed = true;
                    break;
                }
                Ok(n) => self.inbox.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => {
                    self.closed = true;
                    break;
                }
            }
        }
        let frames = split_frames(&mut self.inbox).unwrap();
        frames
            .into_iter()
            .filter_map(|(k, p)| ServerMsg::decode(k, &p))
            .collect()
    }
    fn rejected(&mut self) -> Option<String> {
        self.read().into_iter().find_map(|m| match m {
            ServerMsg::Reject { reason } => Some(reason),
            _ => None,
        })
    }
}

fn tick(server: &mut Server, n: usize) {
    for _ in 0..n {
        std::thread::sleep(Duration::from_millis(5));
        server.tick(0.05);
    }
}

fn server() -> Server {
    Server::bind("127.0.0.1:0", World::new(7, 2, None), 0.3).expect("bind")
}

fn pos_of(server: &Server, name: &str) -> Option<[f32; 3]> {
    (server.players().into_iter()).find_map(|(_, n, p)| (n == name).then_some(p))
}

#[test]
fn a_position_that_is_not_a_number_disconnects() {
    let mut s = server();
    let mut eve = Raw::join(&mut s, "Eve");
    // With NaN the distance to any block is NaN, and "farther than the
    // reach" would be false: every loaded block would be in reach.
    eve.send(&ClientMsg::State {
        pos: [f32::NAN, 70.0, 0.0],
        yaw: 0.0,
        pitch: 0.0,
    });
    tick(&mut s, 3);
    assert!(pos_of(&s, "Eve").is_none());
    eve.read();
    assert!(eve.closed);
}

#[test]
fn a_teleport_is_followed_at_flying_speed() {
    let mut s = server();
    let spawn = s.spawn;
    let mut eve = Raw::join(&mut s, "Eve");
    eve.send(&ClientMsg::State {
        pos: [spawn[0] + 100_000.0, spawn[1], spawn[2]],
        yaw: 0.0,
        pitch: 0.0,
    });
    tick(&mut s, 1);
    let p = pos_of(&s, "Eve").unwrap();
    let moved = p[0] - spawn[0];
    assert!(moved > 0.0 && moved < 60.0, "moved {moved}");
    // A fair walk is taken as it is.
    let mut bob = Raw::join(&mut s, "Bob");
    tick(&mut s, 10);
    bob.send(&ClientMsg::State {
        pos: [spawn[0] + 3.0, spawn[1], spawn[2] - 2.0],
        yaw: 1.0,
        pitch: 0.0,
    });
    tick(&mut s, 1);
    assert_eq!(
        pos_of(&s, "Bob").unwrap(),
        [spawn[0] + 3.0, spawn[1], spawn[2] - 2.0]
    );
}

#[test]
fn edits_have_a_budget_per_second() {
    let mut s = server();
    let spawn = s.spawn;
    let mut eve = Raw::join(&mut s, "Eve");
    s.events.clear();
    // 300 breaks of the ground right under the player's feet, at once.
    let (x, y, z) = (spawn[0] as i32, spawn[1] as i32 - 1, spawn[2] as i32);
    for k in 0..300 {
        eve.send(&ClientMsg::Edit {
            pos: [x + k % 3 - 1, y - k / 9 % 3, z + k / 3 % 3 - 1],
            block: AIR,
        });
    }
    tick(&mut s, 2);
    let broken = s.events.len();
    assert!(broken > 0 && broken <= 42, "{broken} edits went through");
    assert!(
        pos_of(&s, "Eve").is_some(),
        "over the budget is refused, not punished"
    );
}

#[test]
fn connections_are_capped_per_address_and_must_say_hello() {
    let mut s = server();
    let mut quiet: Vec<Raw> = (0..4).map(|_| Raw::open(&mut s)).collect();
    let mut fifth = Raw::open(&mut s);
    assert_eq!(
        fifth.rejected().as_deref(),
        Some("too many connections from your address")
    );
    // Those that never say hello are dropped after 10 seconds.
    for _ in 0..11 {
        s.tick(1.0);
    }
    for q in &mut quiet {
        q.read();
        assert!(q.closed);
    }
    // And then there is room again.
    Raw::join(&mut s, "Ana");
}

#[test]
fn a_full_server_and_a_banned_address_are_refused() {
    let mut s = server();
    s.max_players = 1;
    let _ana = Raw::join(&mut s, "Ana");
    let mut bob = Raw::open(&mut s);
    bob.send(&ClientMsg::Hello {
        protocol: PROTOCOL,
        name: "Bob".into(),
        view: 4,
        look: [0; 5],
    });
    tick(&mut s, 2);
    assert_eq!(bob.rejected().as_deref(), Some("the server is full"));

    s.max_players = 8;
    let ip = s.ban("Ana").expect("Ana is here");
    assert!(ip.is_loopback() && s.banned.contains(&ip));
    tick(&mut s, 2);
    assert!(s.players().is_empty());
    let mut again = Raw::open(&mut s);
    assert_eq!(
        again.rejected().as_deref(),
        Some("you are banned from this server")
    );
    assert!(s.kick("Nobody", "test") == false);
}
