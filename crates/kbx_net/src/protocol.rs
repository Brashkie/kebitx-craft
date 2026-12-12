//! Kebitx Craft network protocol: own binary format over TCP.
//!
//! Every frame: `u32 length` (little-endian, of what follows) + `u8 type` +
//! payload. Integers and floats are little-endian; strings are `u16 length`
//! + UTF-8; byte blobs are `u32 length` + bytes. Decoding never panics: any
//! malformed or oversized input is rejected (`None`), so a broken or hostile
//! peer cannot crash the other side.

/// Bumped on any incompatible change; client and server must match.
pub const PROTOCOL: u16 = 10;
/// Default server port.
pub const DEFAULT_PORT: u16 = 25599;
/// Largest frame accepted (a compressed column is ~1-3 KB; generous margin).
pub const MAX_FRAME: usize = 1 << 20;
pub const MAX_NAME: usize = 16;
/// How a player looks: skin, hair, jacket, scarf and trousers, each an index
/// into its palette (the game clamps them).
pub type Look = [u8; 5];
/// Longest chat line, in characters.
pub const MAX_CHAT: usize = 120;

#[derive(Clone, Debug, PartialEq)]
pub enum ClientMsg {
    /// First message: who I am and how far I see (in chunks).
    Hello {
        protocol: u16,
        name: String,
        view: u8,
        look: Look,
    },
    /// Player position (feet) and look, sent ~20 times per second.
    State {
        pos: [f32; 3],
        yaw: f32,
        pitch: f32,
    },
    /// Request to set a block (break = AIR).
    Edit {
        pos: [i32; 3],
        block: u8,
    },
    Bye,
    /// A chat line typed by the player.
    Chat(String),
    /// The player hit creature `mob` along `dir` (the server checks reach).
    Hit {
        mob: u32,
        dir: [f32; 3],
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ServerMsg {
    Welcome {
        id: u32,
        seed: u32,
        time: f32,
        spawn: [f32; 3],
    },
    Reject {
        reason: String,
    },
    /// A column that differs from what the seed generates (`.kbxc` bytes).
    Column {
        cx: i32,
        cz: i32,
        data: Vec<u8>,
    },
    /// Authoritative block changes.
    Blocks(Vec<([i32; 3], u8)>),
    Join {
        id: u32,
        name: String,
        look: Look,
    },
    Leave {
        id: u32,
    },
    /// Positions of every player: (id, feet, yaw, pitch).
    Players(Vec<(u32, [f32; 3], f32, f32)>),
    /// Time of day, and whether it rains.
    Time(f32, bool),
    /// A chat line; `from` is a player id, or 0 for the server itself.
    Chat {
        from: u32,
        text: String,
    },
    /// Creatures near this player: (id, kind, feet, yaw, flags); flag 1 = it
    /// called since the last update. Ids not listed are gone.
    Mobs(Vec<(u32, u8, [f32; 3], f32, u8)>),
    /// Blocks that just began to fall, to be shown: the changes themselves
    /// come in `Blocks`.
    Falls(Vec<([i32; 3], u8)>),
    /// What the server's add-ons bring, sent once after `Welcome`.
    Content {
        blocks: Vec<NetBlock>,
        recipes: Vec<NetRecipe>,
        creatures: Vec<(u8, Species)>,
        textures: Vec<(u8, Box<[[u32; 256]; 3]>)>,
    },
    /// Items a mod or add-on gave this player.
    Give {
        block: u8,
        count: u16,
    },
    /// A sound for this player only (the sounds of the mod API).
    Sound(u8),
}

use kbx_life::species::{Behaviour, Motion, Part, Species};

/// A block of an add-on: id, name, the block it sounds like, what it
/// drops, and its top, side and bottom textures (16x16 each).
#[derive(Clone, Debug, PartialEq)]
pub struct NetBlock {
    pub id: u8,
    pub name: String,
    pub sounds_like: u8,
    pub drops: Option<u8>,
    pub faces: Box<[[u32; 256]; 3]>,
}

/// Ingredients and result.
pub type NetRecipe = (Vec<(u8, u16)>, (u8, u16));

/// Most blocks and recipes one `Content` may carry.
pub const MAX_CONTENT: usize = 256;

// ---- encoding ---------------------------------------------------------------

#[derive(Default)]
struct W(Vec<u8>);

impl W {
    fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn i32(&mut self, v: i32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn f32(&mut self, v: f32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn str(&mut self, s: &str) -> &mut Self {
        let b = &s.as_bytes()[..s.len().min(u16::MAX as usize)];
        self.u16(b.len() as u16);
        self.0.extend_from_slice(b);
        self
    }
    fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.u32(b.len() as u32);
        self.0.extend_from_slice(b);
        self
    }
    fn vec3(&mut self, v: [f32; 3]) -> &mut Self {
        self.f32(v[0]).f32(v[1]).f32(v[2])
    }
    fn ivec3(&mut self, v: [i32; 3]) -> &mut Self {
        self.i32(v[0]).i32(v[1]).i32(v[2])
    }
}

struct R<'a>(&'a [u8]);

impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn look(&mut self) -> Option<Look> {
        Some([self.u8()?, self.u8()?, self.u8()?, self.u8()?, self.u8()?])
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn i32(&mut self) -> Option<i32> {
        Some(i32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn f32(&mut self) -> Option<f32> {
        let v = f32::from_le_bytes(self.take(4)?.try_into().ok()?);
        v.is_finite().then_some(v) // no NaN / inf from the wire
    }
    fn str(&mut self) -> Option<String> {
        let n = self.u16()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
    fn bytes(&mut self) -> Option<Vec<u8>> {
        let n = self.u32()? as usize;
        Some(self.take(n)?.to_vec())
    }
    fn vec3(&mut self) -> Option<[f32; 3]> {
        Some([self.f32()?, self.f32()?, self.f32()?])
    }
    fn ivec3(&mut self) -> Option<[i32; 3]> {
        Some([self.i32()?, self.i32()?, self.i32()?])
    }
    /// The whole payload must be consumed.
    fn end<T>(self, v: T) -> Option<T> {
        self.0.is_empty().then_some(v)
    }
}

/// Wraps a payload into a frame.
fn frame(kind: u8, payload: W) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.0.len() + 5);
    out.extend_from_slice(&(payload.0.len() as u32 + 1).to_le_bytes());
    out.push(kind);
    out.extend_from_slice(&payload.0);
    out
}

impl ClientMsg {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        let kind = match self {
            ClientMsg::Hello {
                protocol,
                name,
                view,
                look,
            } => {
                w.u16(*protocol).str(name).u8(*view);
                for &b in look {
                    w.u8(b);
                }
                1
            }
            ClientMsg::State { pos, yaw, pitch } => {
                w.vec3(*pos).f32(*yaw).f32(*pitch);
                2
            }
            ClientMsg::Edit { pos, block } => {
                w.ivec3(*pos).u8(*block);
                3
            }
            ClientMsg::Bye => 4,
            ClientMsg::Chat(text) => {
                w.str(text);
                5
            }
            ClientMsg::Hit { mob, dir } => {
                w.u32(*mob).vec3(*dir);
                6
            }
        };
        frame(kind, w)
    }

    pub fn decode(kind: u8, payload: &[u8]) -> Option<ClientMsg> {
        let mut r = R(payload);
        let m = match kind {
            1 => ClientMsg::Hello {
                protocol: r.u16()?,
                name: r.str()?,
                view: r.u8()?,
                look: r.look()?,
            },
            2 => ClientMsg::State {
                pos: r.vec3()?,
                yaw: r.f32()?,
                pitch: r.f32()?,
            },
            3 => ClientMsg::Edit {
                pos: r.ivec3()?,
                block: r.u8()?,
            },
            4 => ClientMsg::Bye,
            5 => ClientMsg::Chat(r.str()?),
            6 => ClientMsg::Hit {
                mob: r.u32()?,
                dir: r.vec3()?,
            },
            _ => return None,
        };
        r.end(m)
    }
}

impl ServerMsg {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        let kind = match self {
            ServerMsg::Welcome {
                id,
                seed,
                time,
                spawn,
            } => {
                w.u32(*id).u32(*seed).f32(*time).vec3(*spawn);
                1
            }
            ServerMsg::Reject { reason } => {
                w.str(reason);
                2
            }
            ServerMsg::Column { cx, cz, data } => {
                w.i32(*cx).i32(*cz).bytes(data);
                3
            }
            ServerMsg::Blocks(list) => {
                w.u32(list.len() as u32);
                for (p, b) in list {
                    w.ivec3(*p).u8(*b);
                }
                4
            }
            ServerMsg::Join { id, name, look } => {
                w.u32(*id).str(name);
                for &b in look {
                    w.u8(b);
                }
                5
            }
            ServerMsg::Leave { id } => {
                w.u32(*id);
                6
            }
            ServerMsg::Players(list) => {
                w.u32(list.len() as u32);
                for (id, p, yaw, pitch) in list {
                    w.u32(*id).vec3(*p).f32(*yaw).f32(*pitch);
                }
                7
            }
            ServerMsg::Time(t, rain) => {
                w.f32(*t).u8(*rain as u8);
                8
            }
            ServerMsg::Chat { from, text } => {
                w.u32(*from).str(text);
                9
            }
            ServerMsg::Mobs(list) => {
                w.u32(list.len() as u32);
                for (id, kind, p, yaw, flags) in list {
                    w.u32(*id).u8(*kind).vec3(*p).f32(*yaw).u8(*flags);
                }
                10
            }
            ServerMsg::Falls(list) => {
                w.u32(list.len() as u32);
                for (p, b) in list {
                    w.ivec3(*p).u8(*b);
                }
                11
            }
            ServerMsg::Content {
                blocks,
                recipes,
                creatures,
                textures,
            } => {
                w.u32(blocks.len() as u32);
                for b in blocks {
                    w.u8(b.id)
                        .str(&b.name)
                        .u8(b.sounds_like)
                        .u8(b.drops.is_some() as u8)
                        .u8(b.drops.unwrap_or(0));
                    b.faces.iter().flatten().for_each(|&t| {
                        w.u32(t);
                    });
                }
                w.u32(recipes.len() as u32);
                for (inputs, (block, count)) in recipes {
                    w.u8(inputs.len() as u8);
                    for &(b, n) in inputs {
                        w.u8(b).u16(n);
                    }
                    w.u8(*block).u16(*count);
                }
                w.u32(creatures.len() as u32);
                for (id, s) in creatures {
                    w.u8(*id)
                        .str(&s.name)
                        .u8(s.behaviour as u8)
                        .u8(s.night as u8 | (s.glows as u8) << 1)
                        .u8(s.voice);
                    for v in [
                        s.half_width,
                        s.height,
                        s.walk,
                        s.run,
                        s.jump,
                        s.knock,
                        s.flee,
                        s.call[0],
                        s.call[1],
                        s.stride,
                    ] {
                        w.f32(v);
                    }
                    w.u8(s.lives_on.len() as u8);
                    s.lives_on.iter().for_each(|&b| {
                        w.u8(b);
                    });
                    w.u8(s.parts.len() as u8);
                    for p in &s.parts {
                        w.vec3(p.at)
                            .vec3(p.size)
                            .u8(p.texture)
                            .u8(p.face.is_some() as u8)
                            .u8(p.face.unwrap_or(0))
                            .u8(p.motion as u8);
                    }
                }
                w.u32(textures.len() as u32);
                for (id, faces) in textures {
                    w.u8(*id);
                    faces.iter().flatten().for_each(|&t| {
                        w.u32(t);
                    });
                }
                12
            }
            ServerMsg::Give { block, count } => {
                w.u8(*block).u16(*count);
                13
            }
            ServerMsg::Sound(s) => {
                w.u8(*s);
                14
            }
        };
        frame(kind, w)
    }

    pub fn decode(kind: u8, payload: &[u8]) -> Option<ServerMsg> {
        let mut r = R(payload);
        let m = match kind {
            1 => ServerMsg::Welcome {
                id: r.u32()?,
                seed: r.u32()?,
                time: r.f32()?,
                spawn: r.vec3()?,
            },
            2 => ServerMsg::Reject { reason: r.str()? },
            3 => ServerMsg::Column {
                cx: r.i32()?,
                cz: r.i32()?,
                data: r.bytes()?,
            },
            4 | 11 => {
                let n = r.u32()? as usize;
                // Each entry is 13 bytes: refuse counts the payload cannot hold.
                if n > payload.len() / 13 {
                    return None;
                }
                let mut v = Vec::with_capacity(n);
                for _ in 0..n {
                    v.push((r.ivec3()?, r.u8()?));
                }
                if kind == 4 {
                    ServerMsg::Blocks(v)
                } else {
                    ServerMsg::Falls(v)
                }
            }
            5 => ServerMsg::Join {
                id: r.u32()?,
                name: r.str()?,
                look: r.look()?,
            },
            6 => ServerMsg::Leave { id: r.u32()? },
            7 => {
                let n = r.u32()? as usize;
                if n > payload.len() / 24 {
                    return None;
                }
                let mut v = Vec::with_capacity(n);
                for _ in 0..n {
                    v.push((r.u32()?, r.vec3()?, r.f32()?, r.f32()?));
                }
                ServerMsg::Players(v)
            }
            8 => ServerMsg::Time(r.f32()?, r.u8()? != 0),
            9 => ServerMsg::Chat {
                from: r.u32()?,
                text: r.str()?,
            },
            10 => {
                let n = r.u32()? as usize;
                // Each entry is 22 bytes: refuse counts the payload cannot hold.
                if n > payload.len() / 22 {
                    return None;
                }
                let mut v = Vec::with_capacity(n);
                for _ in 0..n {
                    v.push((r.u32()?, r.u8()?, r.vec3()?, r.f32()?, r.u8()?));
                }
                ServerMsg::Mobs(v)
            }
            12 => {
                let n = r.u32()? as usize;
                if n > MAX_CONTENT {
                    return None;
                }
                let mut blocks = Vec::with_capacity(n);
                for _ in 0..n {
                    let (id, name, sounds_like, has, drops) =
                        (r.u8()?, r.str()?, r.u8()?, r.u8()?, r.u8()?);
                    let mut faces = Box::new([[0u32; 256]; 3]);
                    for t in faces.iter_mut().flatten() {
                        *t = r.u32()?;
                    }
                    blocks.push(NetBlock {
                        id,
                        name,
                        sounds_like,
                        drops: (has != 0).then_some(drops),
                        faces,
                    });
                }
                let n = r.u32()? as usize;
                if n > MAX_CONTENT {
                    return None;
                }
                let mut recipes = Vec::with_capacity(n);
                for _ in 0..n {
                    let k = r.u8()?;
                    let inputs = (0..k)
                        .map(|_| Some((r.u8()?, r.u16()?)))
                        .collect::<Option<Vec<_>>>()?;
                    recipes.push((inputs, (r.u8()?, r.u16()?)));
                }
                let n = r.u32()? as usize;
                if n > MAX_CONTENT {
                    return None;
                }
                let mut creatures = Vec::with_capacity(n);
                for _ in 0..n {
                    let (id, name, behaviour, flags, voice) =
                        (r.u8()?, r.str()?, r.u8()?, r.u8()?, r.u8()?);
                    let mut v = [0f32; 10];
                    for x in &mut v {
                        *x = r.f32()?;
                    }
                    let lives_on = (0..r.u8()?).map(|_| r.u8()).collect::<Option<Vec<_>>>()?;
                    let parts = (0..r.u8()?)
                        .map(|_| {
                            let (at, size, texture, has, face) =
                                (r.vec3()?, r.vec3()?, r.u8()?, r.u8()?, r.u8()?);
                            Some(Part {
                                at,
                                size,
                                texture,
                                face: (has != 0).then_some(face),
                                motion: *Motion::ALL.get(r.u8()? as usize)?,
                            })
                        })
                        .collect::<Option<Vec<_>>>()?;
                    let [
                        half_width,
                        height,
                        walk,
                        run,
                        jump,
                        knock,
                        flee,
                        c0,
                        c1,
                        stride,
                    ] = v;
                    creatures.push((
                        id,
                        Species {
                            name,
                            behaviour: *Behaviour::ALL.get(behaviour as usize)?,
                            half_width,
                            height,
                            walk,
                            run,
                            jump,
                            knock,
                            flee,
                            call: [c0, c1],
                            stride,
                            lives_on,
                            night: flags & 1 != 0,
                            glows: flags & 2 != 0,
                            voice,
                            parts,
                        },
                    ));
                }
                let n = r.u32()? as usize;
                if n > MAX_CONTENT {
                    return None;
                }
                let mut textures = Vec::with_capacity(n);
                for _ in 0..n {
                    let id = r.u8()?;
                    let mut faces = Box::new([[0u32; 256]; 3]);
                    for t in faces.iter_mut().flatten() {
                        *t = r.u32()?;
                    }
                    textures.push((id, faces));
                }
                ServerMsg::Content {
                    blocks,
                    recipes,
                    creatures,
                    textures,
                }
            }
            13 => ServerMsg::Give {
                block: r.u8()?,
                count: r.u16()?,
            },
            14 => ServerMsg::Sound(r.u8()?),
            _ => return None,
        };
        r.end(m)
    }
}

/// Splits complete frames off the front of `buf`: (type, payload) pairs.
/// `Err` if the stream is corrupt (bad length): the connection must close.
pub fn split_frames(buf: &mut Vec<u8>) -> Result<Vec<(u8, Vec<u8>)>, ()> {
    let mut out = Vec::new();
    let mut at = 0;
    loop {
        let rest = &buf[at..];
        if rest.len() < 4 {
            break;
        }
        let len = u32::from_le_bytes(rest[..4].try_into().unwrap()) as usize;
        if len == 0 || len > MAX_FRAME {
            return Err(());
        }
        if rest.len() < 4 + len {
            break;
        }
        out.push((rest[4], rest[5..4 + len].to_vec()));
        at += 4 + len;
    }
    buf.drain(..at);
    Ok(out)
}

/// A player name: 1..=16 chars of letters, digits, `_` or `-`.
pub fn valid_name(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.chars().count())
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
}

/// Cleans a chat line: control characters removed, surrounding spaces
/// trimmed, cut to `MAX_CHAT` characters. `None` if nothing is left.
pub fn clean_chat(text: &str) -> Option<String> {
    let s: String = text.chars().filter(|c| !c.is_control()).collect();
    let s: String = s.trim().chars().take(MAX_CHAT).collect();
    let s = s.trim_end().to_string();
    (!s.is_empty()).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip_client(m: ClientMsg) {
        let mut buf = m.encode();
        let frames = split_frames(&mut buf).unwrap();
        assert_eq!(frames.len(), 1);
        assert!(buf.is_empty());
        assert_eq!(ClientMsg::decode(frames[0].0, &frames[0].1), Some(m));
    }

    fn roundtrip_server(m: ServerMsg) {
        let mut buf = m.encode();
        let frames = split_frames(&mut buf).unwrap();
        assert_eq!(ServerMsg::decode(frames[0].0, &frames[0].1), Some(m));
    }

    #[test]
    fn every_message_roundtrips() {
        roundtrip_client(ClientMsg::Hello {
            protocol: PROTOCOL,
            name: "Brashkie".into(),
            view: 8,
            look: [1, 2, 3, 4, 0],
        });
        roundtrip_client(ClientMsg::State {
            pos: [1.5, 70.0, -3.25],
            yaw: 1.0,
            pitch: -0.5,
        });
        roundtrip_client(ClientMsg::Edit {
            pos: [-100, 64, 7],
            block: 13,
        });
        roundtrip_client(ClientMsg::Bye);
        roundtrip_client(ClientMsg::Chat("¡Hola, señor!".into()));
        roundtrip_client(ClientMsg::Hit {
            mob: 7,
            dir: [0.0, -0.5, 0.8],
        });
        roundtrip_server(ServerMsg::Welcome {
            id: 3,
            seed: 1337,
            time: 0.25,
            spawn: [8.5, 70.0, 8.5],
        });
        roundtrip_server(ServerMsg::Reject {
            reason: "nombre en uso".into(),
        });
        roundtrip_server(ServerMsg::Column {
            cx: -2,
            cz: 5,
            data: vec![1, 2, 3, 250],
        });
        roundtrip_server(ServerMsg::Blocks(vec![([1, 2, 3], 4), ([-5, 100, 9], 0)]));
        roundtrip_server(ServerMsg::Join {
            id: 9,
            name: "Ana".into(),
            look: [5, 0, 7, 2, 3],
        });
        roundtrip_server(ServerMsg::Leave { id: 9 });
        roundtrip_server(ServerMsg::Players(vec![(1, [0.0, 1.0, 2.0], 0.5, 0.25)]));
        roundtrip_server(ServerMsg::Time(0.75, true));
        roundtrip_server(ServerMsg::Chat {
            from: 3,
            text: "buen día".into(),
        });
        let faces = Box::new(std::array::from_fn(|f| {
            std::array::from_fn(|i| (f * 256 + i) as u32 * 7919)
        }));
        roundtrip_server(ServerMsg::Content {
            blocks: vec![NetBlock {
                id: 64,
                name: "rubí".into(),
                sounds_like: 1,
                drops: None,
                faces,
            }],
            recipes: vec![(vec![(4, 2), (64, 1)], (65, 3))],
            creatures: vec![(4, {
                let mut s = kbx_life::species::get(1).unwrap().clone();
                s.parts.push(Part {
                    at: [0.1, 0.5, -0.2],
                    size: [0.3, 0.4, 0.5],
                    texture: 230,
                    face: Some(231),
                    motion: Motion::Tail,
                });
                s
            })],
            textures: vec![(230, Box::new([[7; 256]; 3]))],
        });
        roundtrip_server(ServerMsg::Give {
            block: 64,
            count: 9,
        });
        roundtrip_server(ServerMsg::Sound(3));
        roundtrip_server(ServerMsg::Falls(vec![([1, -2, 3], 4)]));
        roundtrip_server(ServerMsg::Mobs(vec![
            (1, 0, [1.5, 70.0, -3.5], 0.5, 1),
            (2, 3, [0.0, 64.0, 9.0], -2.0, 0),
        ]));
    }

    #[test]
    fn partial_and_multiple_frames() {
        let mut stream = ClientMsg::Bye.encode();
        stream.extend(
            ClientMsg::Edit {
                pos: [1, 2, 3],
                block: 5,
            }
            .encode(),
        );
        let tail = stream.split_off(stream.len() - 3);
        let mut buf = stream;
        let first = split_frames(&mut buf).unwrap();
        assert_eq!(first.len(), 1, "only the complete frame");
        buf.extend(tail);
        assert_eq!(split_frames(&mut buf).unwrap().len(), 1);
        assert!(buf.is_empty());
    }

    #[test]
    fn hostile_input_is_rejected_not_panicking() {
        // Absurd length.
        let mut buf = vec![0xFF, 0xFF, 0xFF, 0x7F, 1];
        assert!(split_frames(&mut buf).is_err());
        // Zero length.
        let mut buf = vec![0, 0, 0, 0];
        assert!(split_frames(&mut buf).is_err());
        // Truncated payloads, trailing garbage, unknown types, huge counts, NaN.
        assert_eq!(ClientMsg::decode(2, &[0; 7]), None);
        assert_eq!(ClientMsg::decode(4, &[1]), None);
        assert_eq!(ClientMsg::decode(99, &[]), None);
        assert_eq!(ServerMsg::decode(4, &u32::MAX.to_le_bytes()), None);
        let mut nan = Vec::new();
        for v in [f32::NAN, 0.0, 0.0, 0.0, 0.0] {
            nan.extend_from_slice(&v.to_le_bytes());
        }
        assert_eq!(ClientMsg::decode(2, &nan), None);
        // Invalid UTF-8 name.
        assert_eq!(ClientMsg::decode(1, &[1, 0, 2, 0, 0xFF, 0xFE, 8]), None);
    }

    #[test]
    fn names() {
        assert!(valid_name("Brashkie"));
        assert!(valid_name("ana_2-x"));
        assert!(!valid_name(""));
        assert!(!valid_name("a b"));
        assert!(!valid_name("abcdefghijklmnopq")); // 17
    }

    #[test]
    fn chat_is_cleaned() {
        assert_eq!(clean_chat("  hola  "), Some("hola".into()));
        assert_eq!(clean_chat("a\u{7}b\nc"), Some("abc".into()));
        assert_eq!(clean_chat(" \t\r\n "), None);
        let long = "x".repeat(500);
        assert_eq!(clean_chat(&long).unwrap().chars().count(), MAX_CHAT);
        assert_eq!(
            clean_chat(&"ñ".repeat(200)).unwrap().chars().count(),
            MAX_CHAT
        );
    }
}
