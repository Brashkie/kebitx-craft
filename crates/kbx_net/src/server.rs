//! Authoritative dedicated server.
//!
//! - Owns the world (headless: no meshes), loads it around every player,
//!   simulates water, persists it.
//! - Validates every edit (reach, allowed block, target) and broadcasts the
//!   authoritative result; a rejected edit is answered with a correction so
//!   the client's optimistic change is undone.
//! - Holds up on a public address: a cap on players and on connections per
//!   address, a deadline to say hello, a budget of bytes read and of edits
//!   and hits per second, no position that is not a number or that moves
//!   faster than flying, and bans by address (see `Server::ban`).
//! - Terrain is deterministic from the seed, so only columns that differ
//!   from it ("custom": edited or loaded from a save) are sent, compressed
//!   with the `.kbxc` format. Clients generate everything else themselves.

use std::collections::HashSet;
use std::io::{self, ErrorKind};
use std::net::IpAddr;
use std::net::{SocketAddr, TcpListener, ToSocketAddrs};

use kbx_voxel::block::{self, AIR, BEDROCK, Block};
use kbx_voxel::{CHUNK_W, World};

use crate::conn::Conn;
use kbx_life::weather::Weather;

use crate::protocol::{ClientMsg, PROTOCOL, ServerMsg, clean_chat, valid_name};
use kbx_life::fauna::{self, Herd};
use kbx_math::Vec3;

/// Max distance from a player's eyes to an edited block's centre.
const REACH: f32 = 8.0;
const EYE: f32 = 1.62;
const FLUID_TICK: f32 = 0.2;
const PLAYERS_TICK: f32 = 0.1;
const TIME_TICK: f32 = 5.0;
/// Column payloads sent to one peer per tick (spreads join bursts).
const COLUMNS_PER_TICK: usize = 48;
/// Chat flood control: a burst of this many lines, then one per second.
const CHAT_BURST: f32 = 5.0;
/// Creatures further than this from a player are not sent to them.
const MOB_RANGE: f32 = 96.0;
/// Max distance from a player's eyes to a creature they hit.
const HIT_REACH: f32 = 6.0;
/// Seconds a new connection has to say hello.
const HELLO_DEADLINE: f32 = 10.0;
/// Connections at once from one address (players and those still greeting).
const PER_ADDRESS: usize = 4;
/// Connections still greeting, beyond the players.
const GREETING: usize = 8;
/// Edits (break or place) per second, and the burst allowed.
const EDITS_PER_SECOND: f32 = 20.0;
const EDIT_BURST: f32 = 40.0;
/// Hits per second, and the burst allowed.
const HITS_PER_SECOND: f32 = 10.0;
const HIT_BURST: f32 = 20.0;
/// Fastest a player moves along the ground, blocks per second (flying and
/// sprinting is ~31), and the slack of one update.
const MAX_SPEED: f32 = 40.0;
const MOVE_SLACK: f32 = 4.0;

struct Peer {
    id: u32,
    conn: Conn,
    /// Set after a valid Hello.
    name: Option<String>,
    look: crate::protocol::Look,
    view: i32,
    pos: [f32; 3],
    yaw: f32,
    pitch: f32,
    /// Custom columns this peer has been sent and still holds.
    sent: HashSet<(i32, i32)>,
    /// Chat lines this peer may still send right now (refills 1/s).
    chat_tokens: f32,
    /// Edits and hits it may still make right now.
    edit_tokens: f32,
    hit_tokens: f32,
    /// Server clock when it connected, and when its position last came.
    since: f32,
    moved: f32,
    ip: Option<IpAddr>,
}

impl Peer {
    fn chunk(&self) -> (i32, i32) {
        let c = |v: f32| (v.floor() as i32).div_euclid(CHUNK_W as i32);
        (c(self.pos[0]), c(self.pos[2]))
    }
    fn send(&mut self, m: &ServerMsg) {
        self.conn.send(&m.encode());
    }
}

pub struct Server {
    listener: TcpListener,
    pub world: World,
    peers: Vec<Peer>,
    next_id: u32,
    /// Time of day, 0..1.
    pub time: f32,
    pub weather: Weather,
    /// Real seconds per in-game day.
    pub day_seconds: f32,
    pub spawn: [f32; 3],
    fluid_timer: f32,
    players_timer: f32,
    time_timer: f32,
    /// Human-readable events (joins, leaves, rejections) for the console.
    pub log: Vec<String>,
    /// The creatures, simulated here for everyone.
    pub herd: Herd,
    /// What players did since the last time they were taken.
    pub events: Vec<Event>,
    /// Sent to every player after `Welcome` (the add-ons' blocks and recipes).
    pub content: Option<ServerMsg>,
    /// Creatures that called since the last `Mobs` update.
    calls: HashSet<u32>,
    /// Players allowed at once.
    pub max_players: usize,
    /// Farthest view (chunks) the world is kept loaded for around a player.
    pub max_view: i32,
    /// Addresses that may not connect.
    pub banned: HashSet<IpAddr>,
    /// Seconds since the server started.
    clock: f32,
}

/// Blocks a client may place (never water, bedrock or ids nobody knows).
pub fn placeable(b: Block) -> bool {
    kbx_voxel::custom::is_item(b)
}

/// What players did that mods and add-ons may want to answer (see
/// `Server::events`).
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Broken {
        player: u32,
        pos: [i32; 3],
        block: Block,
    },
    Placed {
        player: u32,
        pos: [i32; 3],
        block: Block,
    },
    /// A chat line starting with `/`.
    Command { player: u32, line: String },
}

impl Server {
    /// Binds the listener and loads the spawn area (blocking, once).
    pub fn bind(addr: impl ToSocketAddrs, mut world: World, time: f32) -> io::Result<Server> {
        let listener = TcpListener::bind(addr)?;
        listener.set_nonblocking(true)?;
        world.headless = true;
        world.record_changes = true;
        world.loading = true;
        for _ in 0..30_000 {
            if world.stream_around(&[(0, 0)], 3).pending == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        world.loading = false;
        let spawn_y = world.surface_y(8, 8).unwrap_or(80) + 1;
        let world_seed = world.generator.seed;
        world.take_changes();
        Ok(Server {
            listener,
            world,
            peers: Vec::new(),
            next_id: 1,
            time: time.rem_euclid(1.0),
            weather: Weather::new(world_seed),
            day_seconds: 600.0,
            spawn: [8.5, spawn_y as f32, 8.5],
            fluid_timer: 0.0,
            players_timer: 0.0,
            time_timer: 0.0,
            log: Vec::new(),
            herd: Herd::new(world_seed ^ 0x00C0_FFEE),
            calls: HashSet::new(),
            events: Vec::new(),
            content: None,
            max_players: 32,
            max_view: 16,
            banned: HashSet::new(),
            clock: 0.0,
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// (id, name, position) of every player in the game.
    pub fn players(&self) -> Vec<(u32, String, [f32; 3])> {
        self.peers
            .iter()
            .filter_map(|p| Some((p.id, p.name.clone()?, p.pos)))
            .collect()
    }

    /// One server step. Call ~20 times per second with the elapsed time.
    pub fn tick(&mut self, dt: f32) {
        self.time = (self.time + dt / self.day_seconds).rem_euclid(1.0);
        self.weather.update(dt);
        self.clock += dt;
        self.accept();
        let clock = self.clock;
        for p in &mut self.peers {
            p.chat_tokens = (p.chat_tokens + dt).min(CHAT_BURST);
            p.edit_tokens = (p.edit_tokens + dt * EDITS_PER_SECOND).min(EDIT_BURST);
            p.hit_tokens = (p.hit_tokens + dt * HITS_PER_SECOND).min(HIT_BURST);
            if p.name.is_none() && clock - p.since > HELLO_DEADLINE && !p.conn.is_closed() {
                self.log
                    .push(format!("player #{}: no hello in time, disconnected", p.id));
                p.conn.close();
            }
        }
        self.read_all();
        self.drop_closed();

        // Keep the world loaded around every player (or the spawn).
        let mut centres: Vec<(i32, i32)> = self
            .peers
            .iter()
            .filter(|p| p.name.is_some())
            .map(Peer::chunk)
            .collect();
        if centres.is_empty() {
            centres.push((0, 0));
        }
        let radius =
            (self.peers.iter().map(|p| p.view).max().unwrap_or(3)).clamp(3, self.max_view.max(3));
        self.world.stream_around(&centres, radius);

        self.fluid_timer += dt;
        while self.fluid_timer >= FLUID_TICK {
            self.fluid_timer -= FLUID_TICK;
            self.world.tick_fluids(4096);
        }
        self.world.tick_physics(dt);
        self.world.tick_growth(&centres, dt);
        let falls = self.world.take_falls();
        if !falls.is_empty() {
            self.broadcast(&ServerMsg::Falls(falls));
        }

        // Authoritative changes (edits + water) to everyone in the game.
        let changes = self.world.take_changes();
        for chunk in changes.chunks(4096) {
            let msg = ServerMsg::Blocks(chunk.to_vec()).encode();
            for p in self.peers.iter_mut().filter(|p| p.name.is_some()) {
                p.conn.send(&msg);
            }
        }

        self.send_columns();

        // Creatures live around the players in the game.
        let players: Vec<Vec3> = self
            .peers
            .iter()
            .filter(|p| p.name.is_some())
            .map(|p| Vec3::new(p.pos[0], p.pos[1], p.pos[2]))
            .collect();
        let daylight = fauna::daylight(self.time);
        self.calls
            .extend(self.herd.update(&self.world, &players, daylight, dt));

        self.players_timer += dt;
        if self.players_timer >= PLAYERS_TICK {
            self.players_timer = 0.0;
            let list: Vec<_> = self
                .peers
                .iter()
                .filter(|p| p.name.is_some())
                .map(|p| (p.id, p.pos, p.yaw, p.pitch))
                .collect();
            let msg = ServerMsg::Players(list).encode();
            for p in self.peers.iter_mut().filter(|p| p.name.is_some()) {
                p.conn.send(&msg);
            }
            // Creatures near each player.
            let calls = std::mem::take(&mut self.calls);
            for p in self.peers.iter_mut().filter(|p| p.name.is_some()) {
                let near: Vec<_> = self
                    .herd
                    .mobs
                    .iter()
                    .filter(|m| (m.pos.x - p.pos[0]).hypot(m.pos.z - p.pos[2]) < MOB_RANGE)
                    .map(|m| {
                        (
                            m.id,
                            m.kind.0,
                            [m.pos.x, m.pos.y, m.pos.z],
                            m.yaw,
                            calls.contains(&m.id) as u8,
                        )
                    })
                    .collect();
                p.send(&ServerMsg::Mobs(near));
            }
        }
        self.time_timer += dt;
        if self.time_timer >= TIME_TICK {
            self.time_timer = 0.0;
            let msg = ServerMsg::Time(self.time, self.weather.raining()).encode();
            for p in self.peers.iter_mut().filter(|p| p.name.is_some()) {
                p.conn.send(&msg);
            }
        }

        for p in &mut self.peers {
            p.conn.flush();
        }
    }

    /// Where a player is and looks: feet, eyes and the unit vector of the look.
    pub fn view_of(&self, player: u32) -> Option<(Vec3, Vec3, Vec3)> {
        let p = self
            .peers
            .iter()
            .find(|p| p.id == player && p.name.is_some())?;
        let feet = Vec3::new(p.pos[0], p.pos[1], p.pos[2]);
        let dir = Vec3::new(
            p.pitch.cos() * p.yaw.sin(),
            p.pitch.sin(),
            p.pitch.cos() * p.yaw.cos(),
        );
        Some((feet, feet + Vec3::new(0.0, EYE, 0.0), dir))
    }

    /// Sends one player a message.
    pub fn send_to(&mut self, player: u32, m: &ServerMsg) {
        if let Some(p) = self
            .peers
            .iter_mut()
            .find(|p| p.id == player && p.name.is_some())
        {
            p.send(m);
        }
    }

    /// A chat line from the server itself (console) to every player.
    pub fn say(&mut self, text: &str) {
        if let Some(text) = clean_chat(text) {
            self.log.push(format!("[server] {text}"));
            self.broadcast(&ServerMsg::Chat { from: 0, text });
        }
    }

    fn broadcast(&mut self, m: &ServerMsg) {
        let msg = m.encode();
        for p in self.peers.iter_mut().filter(|p| p.name.is_some()) {
            p.conn.send(&msg);
        }
    }

    /// Disconnects everyone (the caller saves the world).
    pub fn shutdown(&mut self) {
        for p in &mut self.peers {
            p.send(&ServerMsg::Reject {
                reason: "server closed".into(),
            });
            p.conn.close();
        }
        self.peers.clear();
    }

    fn accept(&mut self) {
        loop {
            match self.listener.accept() {
                Ok((stream, addr)) => match Conn::new(stream) {
                    Ok(mut conn) => {
                        let ip = addr.ip();
                        let from_here = self.peers.iter().filter(|p| p.ip == Some(ip)).count();
                        let reason = if self.banned.contains(&ip) {
                            Some("you are banned from this server")
                        } else if from_here >= PER_ADDRESS {
                            Some("too many connections from your address")
                        } else if self.peers.len() >= self.max_players + GREETING {
                            Some("the server is full")
                        } else {
                            None
                        };
                        if let Some(reason) = reason {
                            self.log.push(format!("refused {ip}: {reason}"));
                            conn.send(
                                &ServerMsg::Reject {
                                    reason: reason.into(),
                                }
                                .encode(),
                            );
                            conn.close();
                            continue;
                        }
                        let id = self.next_id;
                        self.next_id += 1;
                        self.peers.push(Peer {
                            id,
                            conn,
                            name: None,
                            look: [0; 5],
                            view: 8,
                            pos: self.spawn,
                            yaw: 0.0,
                            pitch: 0.0,
                            sent: HashSet::new(),
                            chat_tokens: CHAT_BURST,
                            edit_tokens: EDIT_BURST,
                            hit_tokens: HIT_BURST,
                            since: self.clock,
                            moved: self.clock,
                            ip: Some(ip),
                        });
                    }
                    Err(_) => continue,
                },
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    }

    /// Disconnects a player. Returns whether there was one of that name.
    pub fn kick(&mut self, name: &str, reason: &str) -> bool {
        let Some(p) = (self.peers.iter_mut()).find(|p| p.name.as_deref() == Some(name)) else {
            return false;
        };
        p.send(&ServerMsg::Reject {
            reason: reason.into(),
        });
        p.conn.close();
        self.log.push(format!("{name} was kicked: {reason}"));
        true
    }

    /// Bans the address of a player and disconnects everyone from it.
    /// Returns the address, if there was a player of that name.
    pub fn ban(&mut self, name: &str) -> Option<IpAddr> {
        let ip = (self.peers.iter())
            .find(|p| p.name.as_deref() == Some(name))?
            .ip?;
        self.banned.insert(ip);
        for p in self.peers.iter_mut().filter(|p| p.ip == Some(ip)) {
            p.send(&ServerMsg::Reject {
                reason: "you are banned from this server".into(),
            });
            p.conn.close();
        }
        self.log.push(format!("{name} was banned ({ip})"));
        Some(ip)
    }

    fn read_all(&mut self) {
        for i in 0..self.peers.len() {
            let frames = self.peers[i].conn.receive();
            for (kind, payload) in frames {
                match ClientMsg::decode(kind, &payload) {
                    Some(msg) => self.handle(i, msg),
                    None => {
                        let p = &mut self.peers[i];
                        self.log
                            .push(format!("player #{}: malformed message, disconnected", p.id));
                        p.conn.close();
                    }
                }
                if self.peers[i].conn.is_closed() {
                    break;
                }
            }
        }
    }

    fn handle(&mut self, i: usize, msg: ClientMsg) {
        let joined = self.peers[i].name.is_some();
        match msg {
            ClientMsg::Hello {
                protocol,
                name,
                view,
                look,
            } if !joined => {
                let reject = if protocol != PROTOCOL {
                    Some(format!(
                        "protocol {protocol} not supported (server: {PROTOCOL})"
                    ))
                } else if self.peers.iter().filter(|p| p.name.is_some()).count() >= self.max_players
                {
                    Some("the server is full".to_string())
                } else if !valid_name(&name) {
                    Some("invalid name (1-16 letters, digits, _ or -)".to_string())
                } else if self
                    .peers
                    .iter()
                    .any(|p| p.name.as_deref() == Some(name.as_str()))
                {
                    Some(format!("the name {name} is already in use"))
                } else {
                    None
                };
                if let Some(reason) = reject {
                    self.log.push(format!("rejected {name}: {reason}"));
                    let p = &mut self.peers[i];
                    p.send(&ServerMsg::Reject { reason });
                    p.conn.close();
                    return;
                }
                let (id, seed, time, spawn) = (
                    self.peers[i].id,
                    self.world.generator.seed,
                    self.time,
                    self.spawn,
                );
                // Tell the newcomer about everyone already here, and them about it.
                let others: Vec<(u32, String, crate::protocol::Look)> = self
                    .peers
                    .iter()
                    .filter_map(|p| Some((p.id, p.name.clone()?, p.look)))
                    .collect();
                let p = &mut self.peers[i];
                p.name = Some(name.clone());
                p.look = look;
                p.view = view.clamp(2, 32) as i32;
                p.send(&ServerMsg::Welcome {
                    id,
                    seed,
                    time,
                    spawn,
                });
                if let Some(c) = &self.content {
                    p.send(c);
                }
                for (oid, oname, olook) in others {
                    p.send(&ServerMsg::Join {
                        id: oid,
                        name: oname,
                        look: olook,
                    });
                }
                let join = ServerMsg::Join {
                    id,
                    name: name.clone(),
                    look,
                }
                .encode();
                for (j, o) in self.peers.iter_mut().enumerate() {
                    if j != i && o.name.is_some() {
                        o.conn.send(&join);
                    }
                }
                self.log.push(format!("{name} joined (#{id})"));
            }
            ClientMsg::State { pos, yaw, pitch } if joined => {
                if !pos.iter().chain([&yaw, &pitch]).all(|v| v.is_finite()) {
                    return self.violation(i, "a position that is not a number");
                }
                let clock = self.clock;
                let p = &mut self.peers[i];
                // Never faster than flying: the server follows at that speed
                // (it decides what is loaded, and the reach of edits).
                let (dx, dz) = (pos[0] - p.pos[0], pos[2] - p.pos[2]);
                let (far, most) = (dx.hypot(dz), MAX_SPEED * (clock - p.moved) + MOVE_SLACK);
                let k = if far > most { most / far } else { 1.0 };
                p.pos = [
                    p.pos[0] + dx * k,
                    pos[1].clamp(-64.0, 512.0),
                    p.pos[2] + dz * k,
                ];
                p.moved = clock;
                p.yaw = yaw.rem_euclid(std::f32::consts::TAU);
                p.pitch = pitch.clamp(-1.6, 1.6);
            }
            ClientMsg::Edit { pos, block } if joined => {
                let before = self.world.get_block(pos[0], pos[1], pos[2]);
                let fast = self.peers[i].edit_tokens < 1.0;
                self.peers[i].edit_tokens = (self.peers[i].edit_tokens - 1.0).max(0.0);
                if !fast
                    && self.edit_allowed(i, pos, block)
                    && self.world.set_block(pos[0], pos[1], pos[2], block)
                {
                    let player = self.peers[i].id;
                    self.events.push(if block == AIR {
                        Event::Broken {
                            player,
                            pos,
                            block: before,
                        }
                    } else {
                        Event::Placed { player, pos, block }
                    });
                } else {
                    // Undo the client's optimistic change.
                    let actual = self.world.get_block(pos[0], pos[1], pos[2]);
                    self.peers[i].send(&ServerMsg::Blocks(vec![(pos, actual)]));
                }
            }
            ClientMsg::Chat(text) if joined => {
                let p = &mut self.peers[i];
                // Over the flood limit: dropped silently.
                if p.chat_tokens < 1.0 {
                    return;
                }
                p.chat_tokens -= 1.0;
                if let Some(text) = clean_chat(&text) {
                    if text.starts_with('/') {
                        self.events.push(Event::Command {
                            player: p.id,
                            line: text,
                        });
                        return;
                    }
                    let (from, name) = (p.id, p.name.clone().unwrap_or_default());
                    self.log.push(format!("<{name}> {text}"));
                    self.broadcast(&ServerMsg::Chat { from, text });
                }
            }
            ClientMsg::Hit { mob, dir } if joined => {
                if !dir.iter().all(|v| v.is_finite()) {
                    return self.violation(i, "a direction that is not a number");
                }
                if self.peers[i].hit_tokens < 1.0 {
                    return;
                }
                self.peers[i].hit_tokens -= 1.0;
                // Accepted only within reach of the hitter's eyes.
                let p = &self.peers[i];
                let eye = Vec3::new(p.pos[0], p.pos[1] + EYE, p.pos[2]);
                let close = self.herd.get(mob).is_some_and(|m| {
                    (m.pos + Vec3::new(0.0, m.kind.species().height * 0.5, 0.0) - eye).length()
                        <= HIT_REACH
                });
                let d = Vec3::new(dir[0], dir[1], dir[2]);
                if close && d.length() > 0.01 {
                    self.herd.knock(mob, d.normalize(), eye);
                    self.calls.insert(mob);
                }
            }
            ClientMsg::Bye => self.peers[i].conn.close(),
            // Hello twice, or anything before Hello.
            _ => self.violation(i, "a message out of order"),
        }
    }

    fn violation(&mut self, i: usize, what: &str) {
        let p = &mut self.peers[i];
        self.log.push(format!(
            "player #{}: protocol violation ({what}), disconnected",
            p.id
        ));
        p.conn.close();
    }

    fn edit_allowed(&self, i: usize, pos: [i32; 3], b: Block) -> bool {
        let p = &self.peers[i];
        let centre = [
            pos[0] as f32 + 0.5,
            pos[1] as f32 + 0.5,
            pos[2] as f32 + 0.5,
        ];
        let eye = [p.pos[0], p.pos[1] + EYE, p.pos[2]];
        let d2: f32 = (0..3).map(|k| (centre[k] - eye[k]).powi(2)).sum();
        if d2 > (REACH + 1.0) * (REACH + 1.0) || !self.world.is_loaded(pos[0], pos[2]) {
            return false;
        }
        let current = self.world.get_block(pos[0], pos[1], pos[2]);
        if b == AIR {
            block::is_targetable(current) && current != BEDROCK // break
        } else {
            placeable(b) && (current == AIR || block::is_water(current)) // place
        }
    }

    fn drop_closed(&mut self) {
        let mut left = Vec::new();
        self.peers.retain(|p| {
            if p.conn.is_closed() {
                if let Some(name) = &p.name {
                    left.push((p.id, name.clone()));
                }
                false
            } else {
                true
            }
        });
        for (id, name) in left {
            self.log.push(format!("{name} left"));
            let msg = ServerMsg::Leave { id }.encode();
            for p in self.peers.iter_mut().filter(|p| p.name.is_some()) {
                p.conn.send(&msg);
            }
        }
    }

    /// Sends each player the custom columns inside its loading range.
    fn send_columns(&mut self) {
        let world = &self.world;
        for p in self.peers.iter_mut().filter(|p| p.name.is_some()) {
            let (pcx, pcz) = p.chunk();
            let d2 = |x: i32, z: i32| (x - pcx) * (x - pcx) + (z - pcz) * (z - pcz);
            // The client loads view+2 and unloads beyond view+4. Forget what
            // was sent once it is beyond view+3, so a column the client may
            // have dropped is always sent again when it comes back.
            let (load, forget) = (p.view + 2, p.view + 3);
            p.sent.retain(|&(x, z)| d2(x, z) <= forget * forget);
            let mut todo: Vec<(i32, (i32, i32))> = world
                .columns
                .values()
                .filter(|c| {
                    c.custom && !p.sent.contains(&(c.cx, c.cz)) && d2(c.cx, c.cz) <= load * load
                })
                .map(|c| (d2(c.cx, c.cz), (c.cx, c.cz)))
                .collect();
            todo.sort_unstable();
            for (_, (cx, cz)) in todo.into_iter().take(COLUMNS_PER_TICK) {
                let data =
                    kbx_voxel::persist::encode_column(cx, cz, &world.columns[&(cx, cz)].blocks);
                p.send(&ServerMsg::Column { cx, cz, data });
                p.sent.insert((cx, cz));
            }
        }
    }
}
