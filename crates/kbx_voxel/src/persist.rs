//! World persistence: own column file format and own compression.
//!
//! Only columns the player modified are written; everything else is
//! regenerated deterministically from the seed.
//!
//! Column file (`c.<cx>.<cz>.kbxc`, little-endian):
//! ```text
//! magic    "KBXC"        4 bytes
//! version  u16           format version (1)
//! cx, cz   i32, i32      column coordinates
//! raw_len  u32           uncompressed size (must be COLUMN_VOLUME)
//! crc      u32           CRC-32 of the uncompressed blocks
//! data_len u32           compressed size
//! data     [u8]          RLE stream (see `compress`)
//! ```

use std::io;
use std::path::{Path, PathBuf};

use crate::chunk::{COLUMN_VOLUME, Column};

const MAGIC: &[u8; 4] = b"KBXC";
const VERSION: u16 = 1;
const HEADER: usize = 4 + 2 + 4 + 4 + 4 + 4 + 4;

/// CRC-32 (IEEE 802.3, reflected), table computed at compile time.
pub fn crc32(data: &[u8]) -> u32 {
    // x86-64 assembly (PCLMULQDQ folding) where the CPU has it; the byte
    // table below finishes the tail and is the fallback.
    if kbx_native::crc::available() {
        kbx_native::crc::crc32(data, crc32_update)
    } else {
        !crc32_update(!0, data)
    }
}

/// Raw CRC-32 register update (no inversions), one byte per table step.
pub fn crc32_update(state: u32, data: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut t = [0u32; 256];
        let mut i = 0;
        while i < 256 {
            let mut c = i as u32;
            let mut k = 0;
            while k < 8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
                k += 1;
            }
            t[i] = c;
            i += 1;
        }
        t
    };
    data.iter().fold(state, |c, &b| {
        TABLE[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8)
    })
}

/// Run-length encoding with LEB128 varint lengths: `[value][run - 1]...`.
/// Block data is mostly long horizontal runs (air, stone, water layers), so
/// this simple scheme already compresses columns by an order of magnitude.
pub fn compress(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 8);
    let mut i = 0;
    while i < data.len() {
        let v = data[i];
        let run = run_length(&data[i..]);
        out.push(v);
        let mut n = run - 1;
        loop {
            let byte = (n & 0x7F) as u8;
            n >>= 7;
            if n == 0 {
                out.push(byte);
                break;
            }
            out.push(byte | 0x80);
        }
        i += run;
    }
    out
}

/// Length of the run of `d[0]` at the start of `d` (>= 1): eight bytes per
/// step (XOR against the repeated byte, first difference by trailing zeros).
fn run_length(d: &[u8]) -> usize {
    let v = d[0];
    let pat = u64::from_ne_bytes([v; 8]);
    let mut n = 1;
    while let Some(chunk) = d.get(n..n + 8) {
        let x = u64::from_le_bytes(chunk.try_into().unwrap()) ^ pat;
        if x != 0 {
            return n + (x.trailing_zeros() / 8) as usize;
        }
        n += 8;
    }
    while n < d.len() && d[n] == v {
        n += 1;
    }
    n
}

/// Inverse of `compress`. Returns `None` on malformed input or if the output
/// would not be exactly `expected` bytes.
pub fn decompress(data: &[u8], expected: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(expected);
    let mut i = 0;
    while i < data.len() {
        let v = data[i];
        i += 1;
        let (mut n, mut shift) = (0usize, 0u32);
        loop {
            let byte = *data.get(i)?;
            i += 1;
            n |= ((byte & 0x7F) as usize).checked_shl(shift)?;
            if byte & 0x80 == 0 {
                break;
            }
            shift += 7;
            if shift > 28 {
                return None;
            }
        }
        let run = n + 1;
        if out.len() + run > expected {
            return None;
        }
        out.resize(out.len() + run, v);
    }
    (out.len() == expected).then_some(out)
}

pub fn column_path(dir: &Path, cx: i32, cz: i32) -> PathBuf {
    dir.join(format!("c.{cx}.{cz}.kbxc"))
}

/// Encodes a column's blocks into the `.kbxc` format.
pub fn encode_column(cx: i32, cz: i32, blocks: &[u8]) -> Vec<u8> {
    let data = compress(blocks);
    let mut out = Vec::with_capacity(HEADER + data.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&cx.to_le_bytes());
    out.extend_from_slice(&cz.to_le_bytes());
    out.extend_from_slice(&(blocks.len() as u32).to_le_bytes());
    out.extend_from_slice(&crc32(blocks).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&data);
    out
}

/// Decodes a `.kbxc` file; checks magic, version, coordinates, size and CRC.
pub fn decode_column(bytes: &[u8], cx: i32, cz: i32) -> Option<Column> {
    if bytes.len() < HEADER || &bytes[0..4] != MAGIC {
        return None;
    }
    let u32_at = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    let (fx, fz) = (u32_at(6) as i32, u32_at(10) as i32);
    let (raw_len, crc, data_len) = (u32_at(14) as usize, u32_at(18), u32_at(22) as usize);
    if version != VERSION
        || fx != cx
        || fz != cz
        || raw_len != COLUMN_VOLUME
        || bytes.len() != HEADER + data_len
    {
        return None;
    }
    let blocks = decompress(&bytes[HEADER..], raw_len)?;
    if crc32(&blocks) != crc {
        return None;
    }
    let mut col = Column::new(cx, cz);
    col.blocks = blocks.into_boxed_slice();
    Some(col)
}

/// Writes atomically: to a temporary file first, then renamed over the
/// target, so a crash mid-write never leaves a truncated column.
pub fn save_column(dir: &Path, cx: i32, cz: i32, blocks: &[u8]) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let path = column_path(dir, cx, cz);
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, encode_column(cx, cz, blocks))?;
    std::fs::rename(&tmp, &path)
}

/// `Ok(None)` if the column was never saved. A corrupt file is an error.
pub fn load_column(dir: &Path, cx: i32, cz: i32) -> io::Result<Option<Column>> {
    match std::fs::read(column_path(dir, cx, cz)) {
        Ok(bytes) => decode_column(&bytes, cx, cz).map(Some).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("corrupt column {cx},{cz}"),
            )
        }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worldgen::WorldGen;

    #[test]
    fn chunked_run_search_matches_byte_by_byte() {
        let naive = |d: &[u8]| {
            let mut out = Vec::new();
            let mut i = 0;
            while i < d.len() {
                let mut run = 1;
                while i + run < d.len() && d[i + run] == d[i] {
                    run += 1;
                }
                out.push(d[i]);
                let mut n = run - 1;
                while n >= 0x80 {
                    out.push((n | 0x80) as u8);
                    n >>= 7;
                }
                out.push(n as u8);
                i += run;
            }
            out
        };
        let mut inputs: Vec<Vec<u8>> = vec![
            vec![],
            vec![3],
            vec![1; 7],
            vec![1; 8],
            vec![1; 9],
            vec![2; 40_000],
        ];
        let mut rng = kbx_math::Rng::new(12345);
        for _ in 0..300 {
            let mut v = Vec::new();
            while v.len() < 500 {
                let x = rng.next();
                v.extend(std::iter::repeat_n(
                    (x % 3) as u8,
                    1 + (x >> 8) as usize % 20,
                ));
            }
            inputs.push(v);
        }
        for d in &inputs {
            assert_eq!(compress(d), naive(d));
            assert_eq!(decompress(&compress(d), d.len()).as_deref(), Some(&d[..]));
        }
    }

    #[test]
    fn crc_known_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        // The assembly path agrees with the byte table at every length
        // around its 64-byte / 16-byte boundaries.
        let data: Vec<u8> = (0..5000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        for n in [
            0, 1, 15, 16, 63, 64, 65, 79, 80, 127, 128, 129, 1000, 4097, 5000,
        ] {
            assert_eq!(crc32(&data[..n]), !crc32_update(!0, &data[..n]), "n = {n}");
        }
    }

    #[test]
    fn rle_roundtrip_edge_cases() {
        for data in [
            vec![],
            vec![7],
            vec![1, 2, 3],
            vec![9; 200_000],
            (0..=255u8).cycle().take(5000).collect(),
        ] {
            let c = compress(&data);
            assert_eq!(decompress(&c, data.len()).as_deref(), Some(&data[..]));
        }
        assert!(decompress(&[5, 0x80], 10).is_none()); // truncated varint
        assert!(decompress(&compress(&[1; 10]), 9).is_none()); // wrong size
    }

    #[test]
    fn generated_columns_compress_well_and_roundtrip() {
        let g = WorldGen::new(1337);
        let mut total = 0;
        for (cx, cz) in [(0, 0), (5, -3), (-20, 14), (40, 40)] {
            let col = g.generate(cx, cz);
            let bytes = encode_column(cx, cz, &col.blocks);
            total += bytes.len();
            let back = decode_column(&bytes, cx, cz).expect("decode");
            assert_eq!(back.blocks, col.blocks);
            assert!(
                decode_column(&bytes, cx + 1, cz).is_none(),
                "wrong coordinates accepted"
            );
            let mut bad = bytes.clone();
            let last = bad.len() - 2;
            bad[last] ^= 0x01;
            assert!(
                decode_column(&bad, cx, cz).is_none(),
                "corruption not detected"
            );
        }
        let avg = total / 4;
        // 32 KiB raw; expect at least 8x smaller.
        assert!(
            avg < COLUMN_VOLUME / 8,
            "average compressed column: {avg} bytes"
        );
        println!(
            "average compressed column: {avg} bytes ({:.1}x)",
            COLUMN_VOLUME as f32 / avg as f32
        );
    }
}
