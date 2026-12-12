//! The part of the PulseAudio native protocol Kebitx needs (version 13), as
//! pure functions over bytes: no socket here, so it is unit-tested on every
//! system. PipeWire speaks the same protocol. Everything is big-endian.
//!
//! The stream is a sequence of packets: a 20-byte descriptor (length,
//! channel, offset, flags) and a payload. Channel `CONTROL` carries
//! commands, as lists of tagged values; any other channel carries samples.

pub const VERSION: u32 = 13;
pub const CONTROL: u32 = u32::MAX;
pub const HEADER: usize = 20;
/// "No value", "let the server choose", and the tag of unsolicited commands.
const NONE: u32 = u32::MAX;

const CMD_ERROR: u32 = 0;
const CMD_REPLY: u32 = 2;
const CMD_CREATE_PLAYBACK: u32 = 3;
const CMD_AUTH: u32 = 8;
const CMD_SET_CLIENT_NAME: u32 = 9;
const CMD_REQUEST: u32 = 61;
const CMD_STREAM_KILLED: u32 = 64;

/// Builds one command packet.
struct Tags(Vec<u8>);

impl Tags {
    fn command(cmd: u32, tag: u32) -> Tags {
        Tags(vec![0; HEADER]).u32(cmd).u32(tag)
    }
    fn u32(mut self, v: u32) -> Tags {
        self.0.push(b'L');
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn bool(mut self, v: bool) -> Tags {
        self.0.push(if v { b'1' } else { b'0' });
        self
    }
    /// A string; `None` is the protocol's null string.
    fn string(mut self, s: Option<&str>) -> Tags {
        match s {
            Some(s) => {
                self.0.push(b't');
                self.0.extend_from_slice(s.as_bytes());
                self.0.push(0);
            }
            None => self.0.push(b'N'),
        }
        self
    }
    fn arbitrary(mut self, b: &[u8]) -> Tags {
        self.0.push(b'x');
        self.0.extend_from_slice(&(b.len() as u32).to_be_bytes());
        self.0.extend_from_slice(b);
        self
    }
    fn raw(mut self, b: &[u8]) -> Tags {
        self.0.extend_from_slice(b);
        self
    }
    /// A property list: text values carry their final zero.
    fn proplist(mut self, props: &[(&str, &str)]) -> Tags {
        self.0.push(b'P');
        for (k, v) in props {
            let value = [v.as_bytes(), &[0]].concat();
            self = self
                .string(Some(k))
                .u32(value.len() as u32)
                .arbitrary(&value);
        }
        self.string(None)
    }
    fn done(mut self) -> Vec<u8> {
        let n = self.0.len() - HEADER;
        self.0[..HEADER].copy_from_slice(&header(n, CONTROL));
        self.0
    }
}

/// Descriptor of a packet of `len` bytes on `channel`.
pub fn header(len: usize, channel: u32) -> [u8; HEADER] {
    let mut h = [0u8; HEADER];
    h[0..4].copy_from_slice(&(len as u32).to_be_bytes());
    h[4..8].copy_from_slice(&channel.to_be_bytes());
    h
}

/// Authorisation with the 256-byte cookie of `~/.config/pulse/cookie`.
pub fn auth(tag: u32, cookie: &[u8; 256]) -> Vec<u8> {
    Tags::command(CMD_AUTH, tag)
        .u32(VERSION)
        .arbitrary(cookie)
        .done()
}

pub fn set_client_name(tag: u32, name: &str) -> Vec<u8> {
    Tags::command(CMD_SET_CLIENT_NAME, tag)
        .proplist(&[("application.name", name), ("media.role", "game")])
        .done()
}

/// A stereo 16-bit stream on the default output, keeping about `latency`
/// bytes queued.
pub fn create_playback(tag: u32, rate: u32, latency: u32, name: &str) -> Vec<u8> {
    const S16LE: u8 = 3;
    const FULL: [u8; 4] = 0x10000u32.to_be_bytes();
    let mut t = Tags::command(CMD_CREATE_PLAYBACK, tag)
        .raw(&[b'a', S16LE, 2])
        .raw(&rate.to_be_bytes())
        .raw(&[b'm', 2, 1, 2]) // channel map: front left, front right
        .u32(NONE) // output, by index ...
        .string(None) // ... or by name
        .u32(NONE) // longest buffer
        .bool(false) // not paused
        .u32(latency)
        .u32(0) // start at once, without filling the buffer first
        .u32(NONE) // smallest request
        .u32(0) // not synchronised with other streams
        .raw(&[b'v', 2])
        .raw(&FULL)
        .raw(&FULL);
    // no_remap, no_remix, fix_format, fix_rate, fix_channels, no_move, variable_rate
    for _ in 0..7 {
        t = t.bool(false);
    }
    // not muted; the server may adjust its own latency to ours
    t.bool(false)
        .bool(true)
        .proplist(&[("media.name", name)])
        .done()
}

/// Reads tagged values.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn u32(&mut self) -> Option<u32> {
        let (head, rest) = self.0.split_at_checked(5)?;
        (head[0] == b'L').then_some(())?;
        self.0 = rest;
        Some(u32::from_be_bytes(head[1..5].try_into().ok()?))
    }
}

#[derive(Debug, PartialEq)]
pub enum Message {
    /// Answer to our command `tag`, with its leading numbers (up to three).
    Reply {
        tag: u32,
        values: [u32; 3],
    },
    Error {
        tag: u32,
        code: u32,
    },
    /// The stream `channel` wants `bytes` more.
    Request {
        channel: u32,
        bytes: u32,
    },
    Killed,
    Other,
}

/// Total size of the packet at the start of `b`, once its descriptor has
/// arrived. `Err` if the length is absurd: the connection is unusable.
pub fn packet_len(b: &[u8]) -> Result<Option<usize>, ()> {
    let Some(h) = b.get(..4) else { return Ok(None) };
    let n = u32::from_be_bytes(h.try_into().unwrap()) as usize;
    if n > 1 << 20 {
        Err(())
    } else {
        Ok((b.len() >= HEADER).then_some(HEADER + n))
    }
}

/// Decodes a whole packet.
pub fn parse(packet: &[u8]) -> Message {
    let control = packet.get(4..8) == Some(&CONTROL.to_be_bytes());
    let mut r = Reader(packet.get(HEADER..).unwrap_or(&[]));
    let (true, Some(cmd), Some(tag)) = (control, r.u32(), r.u32()) else {
        return Message::Other;
    };
    match cmd {
        CMD_REPLY => Message::Reply {
            tag,
            values: std::array::from_fn(|_| r.u32().unwrap_or(0)),
        },
        CMD_ERROR => Message::Error {
            tag,
            code: r.u32().unwrap_or(0),
        },
        CMD_REQUEST => match (r.u32(), r.u32()) {
            (Some(channel), Some(bytes)) => Message::Request { channel, bytes },
            _ => Message::Other,
        },
        CMD_STREAM_KILLED => Message::Killed,
        _ => Message::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_have_the_documented_layout() {
        let p = auth(7, &[0xAB; 256]);
        assert_eq!(packet_len(&p), Ok(Some(p.len())));
        assert_eq!(p[4..8], [0xFF; 4], "control channel");
        assert_eq!(p[20..25], [b'L', 0, 0, 0, 8]);
        assert_eq!(p[25..30], [b'L', 0, 0, 0, 7]);
        assert_eq!(p[30..35], [b'L', 0, 0, 0, 13]);
        assert_eq!(p[35..40], [b'x', 0, 0, 1, 0]);
        assert_eq!(p.len(), 40 + 256);

        let p = set_client_name(1, "Kx");
        let want = b"Ptapplication.name\0L\0\0\0\x03x\0\0\0\x03Kx\0tmedia.role\0L\0\0\0\x05x\0\0\0\x05game\0N";
        assert_eq!(&p[30..], want);

        let p = create_playback(2, 44_100, 5000, "sound");
        assert_eq!(p[30..37], [b'a', 3, 2, 0, 0, 0xAC, 0x44]);
        assert_eq!(p[37..41], [b'm', 2, 1, 2]);
        assert_eq!(p[41..47], [b'L', 255, 255, 255, 255, b'N']);
        let text = p
            .windows(9)
            .position(|w| w == b"000000001")
            .expect("nine flags");
        assert_eq!(p[text - 10..text], [b'v', 2, 0, 1, 0, 0, 0, 1, 0, 0]);
        assert_eq!(p[text + 9], b'P');
    }

    #[test]
    fn messages_are_decoded_and_garbage_ignored() {
        let cmd = |cmd, tag, v: &[u32]| {
            v.iter()
                .fold(Tags::command(cmd, tag), |t, &v| t.u32(v))
                .done()
        };
        assert_eq!(
            parse(&cmd(2, 5, &[1, 9, 4096, 7])),
            Message::Reply {
                tag: 5,
                values: [1, 9, 4096]
            }
        );
        assert_eq!(
            parse(&cmd(2, 5, &[])),
            Message::Reply {
                tag: 5,
                values: [0; 3]
            }
        );
        assert_eq!(parse(&cmd(0, 3, &[1])), Message::Error { tag: 3, code: 1 });
        let request = cmd(61, NONE, &[1, 2048]);
        assert_eq!(
            parse(&request),
            Message::Request {
                channel: 1,
                bytes: 2048
            }
        );
        assert_eq!(parse(&cmd(64, NONE, &[1])), Message::Killed);
        assert_eq!(parse(&cmd(999, 0, &[])), Message::Other);
        for n in 0..request.len() {
            assert_eq!(parse(&request[..n]), Message::Other, "truncated at {n}");
        }
        assert_eq!(packet_len(&request[..19]), Ok(None));
        assert_eq!(packet_len(&[0xFF; 20]), Err(()));
        let mut data = header(4, 0).to_vec();
        data.extend([1, 2, 3, 4]);
        assert_eq!(parse(&data), Message::Other, "samples are not commands");
    }
}
