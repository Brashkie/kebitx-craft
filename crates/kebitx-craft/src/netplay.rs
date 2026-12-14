//! Multiplayer glue for the game: the dedicated server loop and the
//! client-side view of other players.

use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use kbx_audio::Sound;
use kbx_life::fauna::{Kind, ray_box};
use kbx_life::weather::Weather;
use kbx_math::Vec3;
use kbx_net::protocol::{NetBlock, ServerMsg};
use kbx_net::{Client, ClientMsg, Server};
use kbx_render::FreeQuad;
use kbx_voxel::World;
use kbx_voxel::custom::Custom;
use kbx_voxel::persist::decode_column;

use crate::creature::push_creature;
use crate::entity::{Look, Pose, light_at, push_avatar};
use crate::inventory::{Inventory, Recipe};
use crate::mods::{Host, Mods, SOUNDS};
use crate::save::Level;

/// Server simulation rate.
const TPS: f32 = 20.0;
const STATE_RATE: f32 = 1.0 / 20.0;
const AUTOSAVE_SECONDS: f32 = 60.0;

/// Chat log colours.
pub const CHAT_TEXT: u32 = 0xF2F2F2;
pub const CHAT_EVENT: u32 = 0xF0D060;
pub const CHAT_SERVER: u32 = 0xFF9F5A;

pub struct ServerConfig {
    pub world: String,
    pub no_save: bool,
    pub seed: u32,
    pub port: u16,
    pub max_players: usize,
    pub max_view: i32,
    pub threads: usize,
    pub day_seconds: f32,
}

/// Runs a dedicated server until `stop` is typed on the console.
pub fn run_server(cfg: ServerConfig) {
    let save_dir = (!cfg.no_save).then(|| PathBuf::from("saves").join(&cfg.world));
    let level = save_dir.as_deref().and_then(Level::load);
    let seed = level.as_ref().map_or(cfg.seed, |l| l.seed);
    let time = level.as_ref().map_or(0.18, |l| l.time);
    let world = World::new(
        seed,
        cfg.threads,
        save_dir.as_ref().map(|d| d.join("columns")),
    );
    let mut server = match Server::bind(("0.0.0.0", cfg.port), world, time) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cannot start the server on port {}: {e}", cfg.port);
            std::process::exit(1);
        }
    };
    server.day_seconds = cfg.day_seconds;
    server.max_players = cfg.max_players;
    server.max_view = cfg.max_view;
    // Banned addresses, one per line; kept next to the world (or here).
    let bans_file = save_dir
        .as_ref()
        .map_or(PathBuf::from("bans.txt"), |d| d.join("bans.txt"));
    server.banned = load_bans(&bans_file);
    let save_bans = |server: &Server| {
        let mut list: Vec<String> = server.banned.iter().map(|ip| ip.to_string()).collect();
        list.sort();
        if let Err(e) = std::fs::write(&bans_file, list.join("\n") + "\n") {
            eprintln!("error: cannot save {}: {e}", bans_file.display());
        }
    };
    level.iter().for_each(|l| server.weather.resume(&l.weather));
    let mut mods = start_mods(&mut server, save_dir.as_deref(), Path::new("."));

    // Console commands arrive from a reader thread.
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send(line.trim().to_string()).is_err() {
                break;
            }
        }
    });

    let save = |server: &mut Server, mods: &Mods| {
        let Some(dir) = save_dir.as_deref() else {
            return;
        };
        let level = Level {
            seed,
            time: server.time,
            weather: server.weather.to_text(),
            pos: server.spawn,
            yaw: 0.0,
            pitch: 0.0,
            flying: false,
            inventory: Inventory::default(),
        };
        match server.world.save_all().and_then(|n| {
            level
                .save(dir)
                .and_then(|_| crate::save::save_variables(dir, &mods.variables()))
                .map(|_| n)
        }) {
            Ok(n) => println!("saved: {n} modified columns"),
            Err(e) => eprintln!("error: save failed: {e}"),
        }
    };

    let step = Duration::from_secs_f32(1.0 / TPS);
    let mut last = Instant::now();
    let mut autosave = 0.0f32;
    'run: loop {
        let now = Instant::now();
        let dt = (now - last).as_secs_f32().min(0.25);
        last = now;
        server.tick(dt);
        run_mods(&mut server, &mut mods, dt);
        for line in server.log.drain(..) {
            println!("{line}");
        }
        while let Ok(cmd) = rx.try_recv() {
            let (word, rest) = cmd.split_once(' ').unwrap_or((cmd.as_str(), ""));
            match word.to_lowercase().as_str() {
                "say" => server.say(rest),
                "kick" if !rest.is_empty() => {
                    let (name, why) = rest
                        .split_once(' ')
                        .unwrap_or((rest, "kicked by the server"));
                    if !server.kick(name, why) {
                        println!("no player called {name}");
                    }
                }
                "ban" if !rest.is_empty() => match server.ban(rest) {
                    Some(_) => save_bans(&server),
                    None => println!("no player called {rest}"),
                },
                "unban" => match rest.parse::<std::net::IpAddr>() {
                    Ok(ip) if server.banned.remove(&ip) => {
                        println!("{ip} may connect again");
                        save_bans(&server);
                    }
                    _ => println!("not a banned address: {rest} (see bans)"),
                },
                "bans" => {
                    println!("{} banned address(es)", server.banned.len());
                    for ip in &server.banned {
                        println!("  {ip}");
                    }
                }
                "stop" => break 'run,
                "weather" if matches!(rest, "rain" | "clear") => server.weather.set(rest == "rain"),
                "save" => save(&mut server, &mods),
                "list" => {
                    let players = server.players();
                    println!("{} player(s) online", players.len());
                    for (id, name, p) in players {
                        println!("  #{id} {name} at {:.0} {:.0} {:.0}", p[0], p[1], p[2]);
                    }
                }
                "" => {}
                other => println!(
                    "unknown command: {other} (list | say <text> | kick <name> [why] | ban <name> | unban <address> | bans | weather rain|clear | save | stop)"
                ),
            }
        }
        autosave += dt;
        if autosave >= AUTOSAVE_SECONDS {
            autosave = 0.0;
            save(&mut server, &mods);
        }
        if let Some(rest) = step.checked_sub(now.elapsed()) {
            std::thread::sleep(rest);
        }
    }
    println!("stopping...");
    run_mods(&mut server, &mut mods, 0.0);
    {
        let spawn = Vec3::from(server.spawn);
        let mut inv = Inventory::default();
        let Server {
            world,
            herd,
            time,
            weather,
            ..
        } = &mut server;
        mods.shutdown(&mut Host::new(
            world,
            &mut inv,
            herd,
            time,
            weather,
            spawn,
            spawn,
            Vec3::UP,
        ));
    }
    server.shutdown();
    save(&mut server, &mods);
}

/// The banned addresses in `file`, one per line (`#` starts a comment).
fn load_bans(file: &Path) -> HashSet<std::net::IpAddr> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    (text.lines())
        .filter_map(|l| l.split('#').next()?.trim().parse().ok())
        .collect()
}

/// Loads the mods and add-ons of `root` (its `mods` and `addons`) into a
/// server: they run there for everyone, and the players get the add-ons'
/// blocks and recipes on joining.
fn start_mods(server: &mut Server, save_dir: Option<&Path>, root: &Path) -> Mods {
    let mut palette = save_dir.map(crate::save::load_palette).unwrap_or_default();
    palette.register_missing();
    let saved = save_dir
        .map(crate::save::load_variables)
        .unwrap_or_default();
    let spawn = Vec3::from(server.spawn);
    let mut inv = Inventory::default();
    let Server {
        world,
        herd,
        time,
        weather,
        ..
    } = server;
    let mut h = Host::new(
        world,
        &mut inv,
        herd,
        time,
        weather,
        spawn,
        spawn + Vec3::new(0.0, 1.62, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    );
    let mut mods = Mods::load(
        &root.join("mods"),
        &root.join("addons"),
        &mut palette,
        &saved,
        &mut h,
    );
    h.lines.iter().for_each(|l| println!("{l}"));
    if let Some(dir) = save_dir {
        crate::save::save_palette(dir, &palette);
    }
    let recipes = mods.take_recipes();
    let blocks: Vec<NetBlock> = kbx_voxel::custom::all()
        .into_iter()
        .map(|(id, c)| NetBlock {
            id,
            name: c.name.clone(),
            sounds_like: c.sounds_like,
            drops: c.drops,
            faces: c.faces.clone(),
        })
        .collect();
    let creatures: Vec<(u8, kbx_life::species::Species)> = kbx_life::species::all()
        .iter()
        .enumerate()
        .skip(kbx_life::species::GAME)
        .map(|(i, s)| (i as u8, (*s).clone()))
        .collect();
    let textures = kbx_voxel::custom::textures()
        .into_iter()
        .map(|(id, f)| (id, Box::new(*f)))
        .collect::<Vec<_>>();
    if !blocks.is_empty() || !recipes.is_empty() || !creatures.is_empty() {
        println!(
            "content for players: {} blocks, {} recipes, {} creatures",
            blocks.len(),
            recipes.len(),
            creatures.len()
        );
        let recipes = recipes
            .into_iter()
            .map(|r| (r.inputs.to_vec(), r.output))
            .collect();
        server.content = Some(ServerMsg::Content {
            blocks,
            recipes,
            creatures,
            textures,
        });
    }
    mods
}

/// Gives the mods and add-ons what the players did, and the players what
/// the mods did. `every` rules and native `tick`s run each time as seen by
/// another of the players.
pub fn run_mods(server: &mut Server, mods: &mut Mods, dt: f32) {
    use kbx_net::server::Event;
    let mut todo: Vec<(Option<Event>, u32)> = server
        .events
        .drain(..)
        .map(|e| {
            let player = match &e {
                Event::Broken { player, .. }
                | Event::Placed { player, .. }
                | Event::Command { player, .. } => *player,
            };
            (Some(e), player)
        })
        .collect();
    let players: Vec<u32> = server.players().iter().map(|p| p.0).collect();
    if dt > 0.0 && !players.is_empty() {
        static TURN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let turn = TURN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        todo.push((None, players[turn % players.len()]));
    }
    for (event, player) in todo {
        let Some((pos, eye, dir)) = server.view_of(player) else {
            continue;
        };
        let mut inv = Inventory::default();
        let Server {
            world,
            herd,
            time,
            weather,
            ..
        } = &mut *server;
        let mut h = Host::new(world, &mut inv, herd, time, weather, pos, eye, dir);
        let mut everyone = false;
        match event {
            Some(Event::Broken { pos, block, .. }) => mods.block_broken(&mut h, pos, block),
            Some(Event::Placed { pos, block, .. }) => mods.block_placed(&mut h, pos, block),
            Some(Event::Command { line, .. }) => {
                if !mods.command(&mut h, &line) {
                    h.lines.push(format!("unknown command: {line}"));
                }
            }
            None => {
                mods.tick(&mut h, dt);
                everyone = true;
            }
        }
        let (lines, sounds) = (std::mem::take(&mut h.lines), std::mem::take(&mut h.sounds));
        for text in lines
            .into_iter()
            .filter_map(|l| kbx_net::protocol::clean_chat(&l))
        {
            let m = ServerMsg::Chat { from: 0, text };
            if everyone {
                players.iter().for_each(|&p| server.send_to(p, &m))
            } else {
                server.send_to(player, &m)
            }
        }
        for s in sounds {
            if let Some(i) = SOUNDS.iter().position(|&x| x == s) {
                server.send_to(player, &ServerMsg::Sound(i as u8));
            }
        }
        for st in inv.slots.iter().filter(|s| !s.is_empty()) {
            server.send_to(
                player,
                &ServerMsg::Give {
                    block: st.block,
                    count: st.count,
                },
            );
        }
    }
}

/// Another player as seen by this client, smoothed between updates.
struct Remote {
    name: String,
    target: Vec3,
    shown: Vec3,
    yaw_target: f32,
    yaw: f32,
    pitch: f32,
    walk: f32,
    swing: f32,
    look: Look,
}

/// A creature as seen by this client (simulated by the server), smoothed.
struct RemoteMob {
    kind: Kind,
    target: Vec3,
    shown: Vec3,
    yaw_target: f32,
    yaw: f32,
    walk: f32,
    swing: f32,
}

/// Turns `yaw` towards `target` by the fraction `k`, the short way round.
fn turn(yaw: &mut f32, target: f32, k: f32) {
    *yaw += kbx_math::angle_to(*yaw, target) * k;
}

/// The game's connection to a server.
pub struct Online {
    client: Client,
    name: String,
    mobs: HashMap<u32, RemoteMob>,
    /// Who called, and where, since the last `take_mob_calls`.
    mob_calls: Vec<(Kind, Vec3)>,
    /// What the server's add-ons brought: blocks (already registered) and
    /// recipes, items given and sounds to play; the game takes them.
    pub recipes: Vec<Recipe>,
    pub new_content: bool,
    pub gifts: Vec<(u8, u16)>,
    pub sounds: Vec<Sound>,
    remotes: HashMap<u32, Remote>,
    names: HashMap<u32, (String, Look)>,
    state_timer: f32,
    /// Seconds online, for what moves by itself on the avatars.
    clock: f32,
}

impl Online {
    pub fn connect(addr: &str, name: &str, view: i32, look: Look) -> Result<Online, String> {
        let client = Client::connect(
            addr,
            name,
            view.clamp(2, 32) as u8,
            look.to_bytes(),
            Duration::from_secs(8),
        )?;
        Ok(Online {
            client,
            name: name.to_string(),
            mobs: HashMap::new(),
            mob_calls: Vec::new(),
            recipes: Vec::new(),
            new_content: false,
            gifts: Vec::new(),
            sounds: Vec::new(),
            remotes: HashMap::new(),
            names: HashMap::new(),
            state_timer: 0.0,
            clock: 0.0,
        })
    }

    pub fn seed(&self) -> u32 {
        self.client.seed
    }
    pub fn time(&self) -> f32 {
        self.client.time
    }
    pub fn spawn(&self) -> [f32; 3] {
        self.client.spawn
    }
    pub fn players_online(&self) -> usize {
        self.names.len() + 1
    }
    pub fn is_closed(&self) -> bool {
        self.client.is_closed()
    }

    /// Applies everything the server sent. Returns lines for the chat log
    /// (text, colour): chat, joins and leaves.
    pub fn update(
        &mut self,
        world: &mut World,
        time_of_day: &mut f32,
        weather: &mut Weather,
        dt: f32,
    ) -> Vec<(String, u32)> {
        let mut notes = Vec::new();
        for msg in self.client.poll() {
            match msg {
                ServerMsg::Column { cx, cz, data } => {
                    if let Some(col) = decode_column(&data, cx, cz) {
                        world.apply_column(col);
                    }
                }
                ServerMsg::Falls(list) => list
                    .into_iter()
                    .filter(|f| kbx_voxel::block::falls(f.1))
                    .for_each(|(p, b)| world.show_fall(p, b)),
                ServerMsg::Content {
                    blocks,
                    recipes,
                    creatures,
                    textures,
                } => {
                    for (id, faces) in textures {
                        kbx_voxel::custom::register_texture(id, *faces);
                    }
                    for (id, s) in creatures {
                        kbx_life::species::register_at(id, s);
                    }
                    for b in blocks
                        .into_iter()
                        .filter(|b| b.name.len() <= kbx_voxel::custom::MAX_NAME)
                    {
                        let drops = b
                            .drops
                            .filter(|&d| kbx_voxel::block::is_own(d) || d == b.id);
                        kbx_voxel::custom::register(
                            b.id,
                            Custom {
                                name: b.name,
                                sounds_like: b.sounds_like.min(kbx_voxel::block::CACTUS),
                                drops,
                                faces: b.faces,
                            },
                        );
                    }
                    let known = |b: u8| kbx_voxel::custom::is_item(b);
                    self.recipes.extend(
                        recipes
                            .into_iter()
                            .filter(|(i, o)| {
                                known(o.0)
                                    && (1..=64).contains(&o.1)
                                    && (1..=3).contains(&i.len())
                                    && i.iter().all(|&(b, n)| known(b) && (1..=64).contains(&n))
                            })
                            .map(|(inputs, output)| Recipe {
                                inputs: inputs.into(),
                                output,
                            }),
                    );
                    self.new_content = true;
                }
                ServerMsg::Give { block, count } => self.gifts.push((block, count.min(64 * 36))),
                ServerMsg::Sound(s) => self.sounds.extend(SOUNDS.get(s as usize)),
                ServerMsg::Blocks(list) => {
                    for (p, b) in list {
                        world.set_block(p[0], p[1], p[2], b);
                    }
                }
                ServerMsg::Join { id, name, look } => {
                    notes.push((format!("{name} joined the game"), CHAT_EVENT));
                    self.names.insert(id, (name, Look::from_bytes(look)));
                }
                ServerMsg::Leave { id } => {
                    if let Some((name, _)) = self.names.remove(&id) {
                        notes.push((format!("{name} left the game"), CHAT_EVENT));
                    }
                    self.remotes.remove(&id);
                }
                ServerMsg::Players(list) => {
                    for (id, p, yaw, pitch) in list {
                        if id == self.client.id {
                            continue;
                        }
                        let Some((name, look)) = self.names.get(&id) else {
                            continue;
                        };
                        let target = Vec3::new(p[0], p[1], p[2]);
                        let r = self.remotes.entry(id).or_insert_with(|| Remote {
                            name: name.clone(),
                            target,
                            shown: target,
                            yaw_target: yaw,
                            yaw,
                            pitch,
                            walk: 0.0,
                            swing: 0.0,
                            look: *look,
                        });
                        r.target = target;
                        r.yaw_target = yaw;
                        r.pitch = pitch;
                    }
                }
                ServerMsg::Time(t, rain) => {
                    *time_of_day = t;
                    weather.follow(rain);
                }
                ServerMsg::Reject { reason } => notes.push((reason, CHAT_EVENT)),
                ServerMsg::Mobs(list) => {
                    let mut next = HashMap::with_capacity(list.len());
                    for (id, kind, p, yaw, flags) in list {
                        let Some(kind) = Kind::from_u8(kind) else {
                            continue;
                        };
                        let target = Vec3::new(p[0], p[1], p[2]);
                        let mut m = self.mobs.remove(&id).unwrap_or(RemoteMob {
                            kind,
                            target,
                            shown: target,
                            yaw_target: yaw,
                            yaw,
                            walk: 0.0,
                            swing: 0.0,
                        });
                        m.target = target;
                        m.yaw_target = yaw;
                        if flags & 1 != 0 {
                            self.mob_calls.push((kind, target));
                        }
                        next.insert(id, m);
                    }
                    self.mobs = next;
                }
                ServerMsg::Chat { from: 0, text } => {
                    notes.push((format!("[server] {text}"), CHAT_SERVER))
                }
                ServerMsg::Chat { from, text } => {
                    let name = if from == self.client.id {
                        self.name.as_str()
                    } else {
                        self.names.get(&from).map_or("?", |n| n.0.as_str())
                    };
                    notes.push((format!("<{name}> {text}"), CHAT_TEXT));
                }
                ServerMsg::Welcome { .. } => {}
            }
        }
        // Smooth motion between the server's 10 Hz updates; limbs swing with speed.
        let k = (dt * 12.0).min(1.0);
        self.clock += dt;
        for r in self.remotes.values_mut() {
            let before = r.shown;
            r.shown += (r.target - r.shown) * k;
            turn(&mut r.yaw, r.yaw_target, k);
            crate::player::animate(&mut r.walk, &mut r.swing, before, r.shown, dt);
        }
        for m in self.mobs.values_mut() {
            let before = m.shown;
            m.shown += (m.target - m.shown) * k;
            turn(&mut m.yaw, m.yaw_target, k);
            let moved = Vec3::new(m.shown.x - before.x, 0.0, m.shown.z - before.z).length();
            m.kind.animate(&mut m.walk, &mut m.swing, moved, dt);
        }
        notes
    }

    /// Sends this player's position at a fixed rate.
    pub fn send_state(&mut self, pos: Vec3, yaw: f32, pitch: f32, dt: f32) {
        self.state_timer += dt;
        if self.state_timer >= STATE_RATE {
            self.state_timer = 0.0;
            self.client.send(&ClientMsg::State {
                pos: [pos.x, pos.y, pos.z],
                yaw,
                pitch,
            });
        }
        self.client.flush();
    }

    /// Sends a chat line (the server echoes it back to everyone).
    pub fn chat(&mut self, text: &str) {
        self.client.send(&ClientMsg::Chat(text.to_string()));
    }

    /// Which creatures called since the last time, and where.
    pub fn take_mob_calls(&mut self) -> Vec<(Kind, Vec3)> {
        std::mem::take(&mut self.mob_calls)
    }

    /// Hits the nearest creature on the ray within `reach`, if any: the
    /// server applies the knock-back. Returns the kind that was hit.
    pub fn hit_mob(&mut self, origin: Vec3, dir: Vec3, reach: f32) -> Option<Kind> {
        let hit = self
            .mobs
            .iter()
            .filter_map(|(&id, m)| {
                let (lo, hi) = m.kind.bounds(m.shown);
                ray_box(origin, dir, lo, hi)
                    .filter(|&t| t <= reach)
                    .map(|t| (id, m.kind, t))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2));
        let (mob, kind, _) = hit?;
        self.client.send(&ClientMsg::Hit {
            mob,
            dir: [dir.x, dir.y, dir.z],
        });
        Some(kind)
    }

    /// Kind and place of every creature near.
    pub fn mobs(&self) -> impl Iterator<Item = (Kind, Vec3)> {
        self.mobs.values().map(|m| (m.kind, m.shown))
    }

    pub fn mob_quads(&self, world: &World, out: &mut Vec<FreeQuad>) {
        for (&id, m) in &self.mobs {
            push_creature(out, (m.kind, id), world, m.shown, m.yaw, m.walk, m.swing);
        }
    }

    /// Reports a local edit (already applied locally; the server confirms or corrects it).
    pub fn edit(&mut self, pos: [i32; 3], block: u8) {
        self.client.send(&ClientMsg::Edit { pos, block });
    }

    pub fn quads(&self, world: &World, out: &mut Vec<FreeQuad>) {
        for r in self.remotes.values() {
            let light = light_at(world, r.shown + Vec3::new(0.0, 1.6, 0.0));
            let pose = Pose {
                yaw: r.yaw,
                pitch: r.pitch,
                walk: r.walk,
                swing: r.swing,
                time: self.clock,
            };
            push_avatar(out, r.shown, pose, r.look, light);
        }
    }

    /// (point above the head, name) of every visible remote player.
    pub fn name_tags(&self) -> Vec<(Vec3, &str)> {
        self.remotes
            .values()
            .map(|r| (r.shown + Vec3::new(0.0, 2.25, 0.0), r.name.as_str()))
            .collect()
    }

    pub fn disconnect(&mut self) {
        self.client.disconnect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kbx_net::protocol::PROTOCOL;

    /// A server with the example add-ons: a player gets their blocks and
    /// recipes, places one, and uses a command of theirs.
    #[test]
    fn a_server_shares_its_add_ons() {
        let _blocks = crate::addon::blocks_lock();
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modding");
        let mut server = Server::bind("127.0.0.1:0", World::new(42, 2, None), 0.25).unwrap();
        let mut mods = start_mods(&mut server, None, &examples);
        assert!(mods.names().contains(&"gems"));
        let addr = server.local_addr().unwrap().to_string();
        let ruby = kbx_voxel::block::named("ruby").unwrap();
        let moonstone = kbx_voxel::block::named("moonstone").unwrap();
        let spawn = server.spawn;
        let target = [spawn[0] as i32 + 1, spawn[1] as i32 + 3, spawn[2] as i32];
        // The player, on its own thread: the server runs on this one.
        let player = std::thread::spawn(move || {
            let mut c = Client::connect(&addr, "Ana", 4, [0; 5], Duration::from_secs(10)).unwrap();
            let mut seen = (false, false, false);
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(10) && seen != (true, true, true) {
                for m in c.poll() {
                    match m {
                        ServerMsg::Content {
                            blocks,
                            recipes,
                            creatures,
                            textures,
                        } => {
                            assert!(
                                creatures
                                    .iter()
                                    .any(|c| c.1.name == "puffball" && c.1.parts.len() == 4)
                            );
                            assert!(textures.len() >= 5);
                            assert!(
                                blocks.iter().any(|b| b.id == ruby
                                    && b.name == "ruby"
                                    && b.faces[1][0] != 0)
                            );
                            assert!(recipes.iter().any(|r| r.1.0 == moonstone));
                            seen.0 = true;
                            // A ruby above the spawn, then a command.
                            c.send(&ClientMsg::Edit {
                                pos: target,
                                block: ruby,
                            });
                            c.send(&ClientMsg::Chat("/treasure".into()));
                        }
                        ServerMsg::Blocks(list) if list.contains(&(target, ruby)) => seen.1 = true,
                        ServerMsg::Chat { from: 0, text } if text.starts_with("stones: 0") => {
                            seen.2 = true
                        }
                        _ => {}
                    }
                }
                c.flush();
                std::thread::sleep(Duration::from_millis(5));
            }
            seen
        });
        while !player.is_finished() {
            server.tick(0.05);
            run_mods(&mut server, &mut mods, 0.05);
            std::thread::sleep(Duration::from_millis(5));
        }
        let seen = player.join().unwrap();
        assert!(PROTOCOL >= 6);
        assert_eq!(seen, (true, true, true), "content, the ruby, the command");
    }
}
