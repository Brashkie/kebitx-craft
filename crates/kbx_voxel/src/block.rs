//! Block registry. A block is one byte: it keeps chunks at 1 byte per voxel.

pub type Block = u8;

pub const AIR: Block = 0;
pub const STONE: Block = 1;
pub const DIRT: Block = 2;
pub const GRASS: Block = 3;
pub const SAND: Block = 4;
/// Water source (level 8). Flowing water is `FLOW_1..=FLOW_7`.
pub const WATER: Block = 5;
pub const LOG: Block = 6;
pub const LEAVES: Block = 7;
pub const PLANKS: Block = 8;
pub const BEDROCK: Block = 9;
pub const COBBLE: Block = 10;
pub const SNOW: Block = 11;
pub const GLASS: Block = 12;
pub const BRICK: Block = 13;
pub const LAMP: Block = 14;
pub const CACTUS: Block = 15;
/// Flowing water, level 1 (weakest) .. 7 (strongest / falling).
pub const FLOW_1: Block = 16;
pub const FLOW_7: Block = 22;

/// Texture-only ids for player avatars (never placed in the world).
pub const SKIN: Block = 23;
pub const FACE: Block = 24;
pub const SHIRT: Block = 25;
pub const PANTS: Block = 26;
/// Texture-only ids for the mossling creature.
pub const MOSS_FUR: Block = 27;
pub const MOSS_FACE: Block = 28;

/// Texture-only ids for the other creatures.
pub const HOPPER_FUR: Block = 29;
pub const HOPPER_FACE: Block = 30;
pub const HORN_WOOL: Block = 31;
pub const HORN_FACE: Block = 32;
pub const HORN: Block = 33;
pub const GLIMMER: Block = 34;
pub const GLIMMER_WING: Block = 35;

/// Blocks of the world that came later: other trees, and rocks.
pub const BIRCH_LEAVES: Block = 36;
pub const AUTUMN_LEAVES: Block = 37;
pub const NEEDLES: Block = 38;
/// Needles with snow on them.
pub const FROST_NEEDLES: Block = 39;
pub const BIRCH_LOG: Block = 40;
pub const PINE_LOG: Block = 41;
/// Rock with moss.
pub const MOSSY: Block = 42;
pub const OTHER_LEAVES: std::ops::Range<Block> = BIRCH_LEAVES..FROST_NEEDLES + 1;
pub const LATER: std::ops::Range<Block> = BIRCH_LEAVES..MOSSY + 1;

/// Texture-only ids for the creatures that came later.
pub const STAG_FUR: Block = 43;
pub const STAG_FACE: Block = 44;
pub const PEBBLE: Block = 45;
pub const PEBBLE_FACE: Block = 46;
pub const FEATHER: Block = 47;
pub const LARK_FACE: Block = 48;
pub const SCALES: Block = 49;
pub const FIN_FACE: Block = 50;
pub const SHELL: Block = 51;
pub const TURTLE_SKIN: Block = 52;
pub const TURTLE_FACE: Block = 53;
pub const FOX_FUR: Block = 54;
pub const FOX_FACE: Block = 55;
pub const OWL_FEATHER: Block = 56;
pub const OWL_FACE: Block = 57;
pub const HARE_FUR: Block = 58;
pub const HARE_FACE: Block = 59;
pub const BEETLE_SHELL: Block = 60;
pub const BEETLE_FACE: Block = 61;
pub const BEETLE_LEG: Block = 62;
pub const BLOCK_COUNT: usize = 63;
const _: () = assert!(BLOCK_COUNT <= CUSTOM_SOLID.start as usize);

/// Whether this is a block of the game (not an add-on's, nor only a texture).
#[inline]
pub const fn is_own(b: Block) -> bool {
    b <= CACTUS || is_water(b) || within(b, LATER)
}

#[inline]
pub const fn is_leaves(b: Block) -> bool {
    b == LEAVES || within(b, OTHER_LEAVES)
}

#[inline]
pub const fn is_log(b: Block) -> bool {
    b == LOG || b == BIRCH_LOG || b == PINE_LOG
}

/// Ids for the blocks of add-ons (see `custom`): the range says how a block
/// behaves.
pub const CUSTOM_SOLID: std::ops::Range<Block> = 64..128;
/// 8 ids for each light level 1, 3, ... 15.
pub const CUSTOM_GLOWING: std::ops::Range<Block> = 128..192;
pub const CUSTOM_CLEAR: std::ops::Range<Block> = 192..208;
pub const CUSTOM_LOOSE: std::ops::Range<Block> = 208..224;
/// Texture-only ids for the bodies of add-ons' creatures.
pub const CREATURE_TEXTURES: std::ops::Range<Block> = 224..255;

const fn within(b: Block, r: std::ops::Range<Block>) -> bool {
    b >= r.start && b < r.end
}

/// Glass and the like: light and sight go through.
#[inline]
pub const fn is_clear(b: Block) -> bool {
    b == GLASS || within(b, CUSTOM_CLEAR)
}

/// Blocks that fall without support.
#[inline]
pub const fn falls(b: Block) -> bool {
    b == SAND || within(b, CUSTOM_LOOSE)
}

/// Creative-mode palette for keys 1..9.
pub const HOTBAR: [Block; 9] = [STONE, DIRT, PLANKS, LOG, COBBLE, BRICK, GLASS, SAND, LAMP];

/// Still or flowing water.
#[inline]
pub const fn is_water(b: Block) -> bool {
    b == WATER || (b >= FLOW_1 && b <= FLOW_7)
}

/// Water level: 8 for a source, 1..=7 for flowing water, 0 otherwise.
#[inline]
pub const fn water_level(b: Block) -> u8 {
    if b == WATER {
        8
    } else if b >= FLOW_1 && b <= FLOW_7 {
        b - FLOW_1 + 1
    } else {
        0
    }
}

/// Height of the surface of water with nothing on top, in eighths.
#[inline]
pub const fn water_height(b: Block) -> u8 {
    let l = water_level(b);
    if l == 8 { 7 } else { l }
}

/// Flowing-water block for a level 1..=7.
#[inline]
pub const fn flow_block(level: u8) -> Block {
    FLOW_1 + level - 1
}

/// How much light a block absorbs (15 = fully opaque).
#[inline]
pub const fn opacity(b: Block) -> u8 {
    match b {
        AIR => 0,
        _ if is_clear(b) => 0,
        _ if is_leaves(b) => 1,
        _ if is_water(b) => 2,
        _ => 15,
    }
}

/// Light level a block emits (0..=15).
#[inline]
pub const fn emission(b: Block) -> u8 {
    match b {
        LAMP => 15,
        _ if within(b, CUSTOM_GLOWING) => (b - CUSTOM_GLOWING.start) / 8 * 2 + 1,
        _ => 0,
    }
}

/// Blocks that darken corners next to them (ambient occlusion).
#[inline]
pub const fn occludes(b: Block) -> bool {
    opacity(b) >= 15
}

/// Blocks with collision.
#[inline]
pub fn is_solid(b: Block) -> bool {
    b != AIR && !is_water(b)
}

/// Blocks a ray (block picking) can hit.
#[inline]
pub fn is_targetable(b: Block) -> bool {
    b != AIR && !is_water(b)
}

/// Whether the face of `b` that touches `neighbor` must be drawn.
#[inline]
pub const fn face_visible(b: Block, neighbor: Block) -> bool {
    match neighbor {
        AIR => true,
        _ if is_water(neighbor) => !is_water(b),
        // Cut-out blocks: what is behind them stays visible.
        _ if is_clear(neighbor) => !is_clear(b),
        _ if is_leaves(neighbor) => !is_leaves(b),
        _ => false,
    }
}

/// What breaking a block gives (`None` = nothing).
pub fn drop_of(b: Block) -> Option<Block> {
    match b {
        STONE => Some(COBBLE),
        GRASS => Some(DIRT),
        GLASS | BEDROCK | AIR => None,
        _ if is_leaves(b) => None,
        _ if is_water(b) => None,
        _ if b >= CUSTOM_SOLID.start => crate::custom::get(b).and_then(|c| c.drops),
        _ => Some(b),
    }
}

pub fn name(b: Block) -> &'static str {
    match b {
        AIR => "air",
        STONE => "stone",
        DIRT => "dirt",
        GRASS => "grass",
        SAND => "sand",
        LOG => "log",
        LEAVES => "leaves",
        PLANKS => "planks",
        BEDROCK => "bedrock",
        COBBLE => "cobblestone",
        SNOW => "snow",
        GLASS => "glass",
        BRICK => "brick",
        LAMP => "lamp",
        CACTUS => "cactus",
        BIRCH_LEAVES => "birch_leaves",
        AUTUMN_LEAVES => "autumn_leaves",
        NEEDLES => "needles",
        FROST_NEEDLES => "frost_needles",
        BIRCH_LOG => "birch_log",
        PINE_LOG => "pine_log",
        MOSSY => "mossy_stone",
        _ if is_water(b) => "water",
        _ => crate::custom::get(b).map_or("unknown", |c| &c.name),
    }
}

/// The block with this name, the game's own or an add-on's.
pub fn named(n: &str) -> Option<Block> {
    (0..=CACTUS)
        .chain(LATER)
        .find(|&b| name(b) == n)
        .or_else(|| crate::custom::find(n))
}
