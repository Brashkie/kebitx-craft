//! Entities: dropped items. They fall with physics, float in water, are
//! pulled towards a nearby player and picked up into the inventory.

use kbx_math::Vec3;
use kbx_render::texture::Slot;
use kbx_render::vivid::PointLight;
use kbx_render::{FreeQuad, Textures};
use kbx_voxel::block::is_water;
use kbx_voxel::{Block, World};

use crate::inventory::Inventory;
use crate::player::{GRAVITY, move_box};

const SIZE: f32 = 0.25;
const PICKUP_RADIUS: f32 = 1.4;
const MAGNET_RADIUS: f32 = 3.0;
const LIFETIME: f32 = 300.0;
const MAX_ENTITIES: usize = 512;

pub struct ItemEntity {
    pub pos: Vec3,
    pub vel: Vec3,
    pub block: Block,
    pub age: f32,
}

#[derive(Default)]
pub struct Entities {
    pub items: Vec<ItemEntity>,
}

impl Entities {
    /// Drops an item at the centre of a block cell with a little pop.
    pub fn drop_item(&mut self, block: Block, x: i32, y: i32, z: i32, seed: u32) {
        let r = |k: u32| {
            ((seed.wrapping_mul(2654435761).wrapping_add(k * 40503) >> 8) & 0xFF) as f32 / 255.0
                - 0.5
        };
        self.items.push(ItemEntity {
            pos: Vec3::new(x as f32 + 0.5, y as f32 + 0.3, z as f32 + 0.5),
            vel: Vec3::new(r(1) * 2.0, 4.0, r(2) * 2.0),
            block,
            age: 0.0,
        });
        if self.items.len() > MAX_ENTITIES {
            self.items.remove(0); // oldest first
        }
    }

    /// Physics, despawn and pickup. Returns how many items were picked up.
    pub fn update(
        &mut self,
        world: &World,
        player_centre: Vec3,
        inv: &mut Inventory,
        dt: f32,
    ) -> usize {
        let mut picked = 0;
        self.items.retain_mut(|it| {
            it.age += dt;
            if it.age > LIFETIME {
                return false;
            }
            let (x, y, z) = (
                it.pos.x.floor() as i32,
                it.pos.y.floor() as i32,
                it.pos.z.floor() as i32,
            );
            if !world.is_loaded(x, z) {
                return true; // frozen until its column is back
            }
            let to_player = player_centre - (it.pos + Vec3::new(0.0, SIZE * 0.5, 0.0));
            let dist = to_player.length();
            if it.age > 0.6 && dist < MAGNET_RADIUS {
                it.vel += to_player.normalize() * (25.0 * dt);
            }
            if is_water(world.get_block(x, y, z)) {
                it.vel = it.vel * (1.0 - (3.0 * dt).min(1.0));
                it.vel.y += 6.0 * dt; // buoyancy
            } else {
                it.vel.y -= GRAVITY * 0.6 * dt;
            }
            let grounded = move_box(world, &mut it.pos, &mut it.vel, SIZE * 0.5, SIZE, dt);
            if grounded {
                let k = (8.0 * dt).min(1.0);
                it.vel.x -= it.vel.x * k;
                it.vel.z -= it.vel.z * k;
            }
            if it.age > 0.6 && dist < PICKUP_RADIUS && inv.add(it.block, 1) == 0 {
                picked += 1;
                return false;
            }
            true
        });
        picked
    }

    /// The lamps that lie on the ground, for vivid mode.
    pub fn lights(&self, out: &mut Vec<PointLight>) {
        let lamps = self
            .items
            .iter()
            .filter(|it| it.block == kbx_voxel::block::LAMP);
        out.extend(lamps.map(|it| PointLight {
            pos: it.pos + Vec3::new(0.0, 0.3, 0.0),
            radius: 9.0,
            color: [1.2, 0.65, 0.27],
        }));
    }

    /// Spinning, bobbing little cubes as free quads.
    pub fn quads(&self, world: &World, out: &mut Vec<FreeQuad>) {
        for it in &self.items {
            let a = it.age * 1.8;
            let (s, c) = a.sin_cos();
            let bob = (it.age * 3.0).sin() * 0.05 + 0.08;
            let centre = it.pos + Vec3::new(0.0, SIZE * 0.5 + bob, 0.0);
            let rot = |v: Vec3| Vec3::new(v.x * c - v.z * s, v.y, v.x * s + v.z * c);
            let light = light_at(world, it.pos);
            let h = SIZE * 0.5;
            push_box(
                out,
                centre,
                [h, h, h],
                [
                    rot(Vec3::new(1.0, 0.0, 0.0)),
                    Vec3::UP,
                    rot(Vec3::new(0.0, 0.0, 1.0)),
                ],
                skin_of(it.block),
                light,
            );
        }
    }
}

/// The blocks that are falling, whole.
pub fn falling_quads(world: &World, out: &mut Vec<FreeQuad>) {
    for f in world.falling() {
        let centre = Vec3::new(f.x as f32 + 0.5, f.y + 0.5, f.z as f32 + 0.5);
        let axes = [Vec3::new(1.0, 0.0, 0.0), Vec3::UP, Vec3::new(0.0, 0.0, 1.0)];
        push_box(
            out,
            centre,
            [0.499; 3],
            axes,
            skin_of(f.block),
            light_at(world, centre),
        );
    }
}

/// Sky light of a point (0..=255): open to the sky or covered. The renderer
/// applies the time of day.
pub fn light_at(world: &World, p: Vec3) -> f32 {
    let (bx, by, bz) = (p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
    let covered = world.surface_y(bx, bz).is_some_and(|top| top > by);
    if covered { 70.0 } else { 255.0 }
}

/// The textures of a block on the faces of a box, as `push_box` takes them.
fn skin_of(b: Block) -> [u16; 6] {
    let t = |s| Textures::index(b, s) as u16;
    let side = t(Slot::Side);
    [side, side, side, side, t(Slot::Top), t(Slot::Bottom)]
}

/// Pushes an oriented box: `centre`, half extents along its own axes,
/// `axes` = (right, up, forward) with right x up = forward, and one texture
/// per face in the order +right, -right, +forward, -forward, +up, -up.
fn push_box(
    out: &mut Vec<FreeQuad>,
    centre: Vec3,
    half: [f32; 3],
    axes: [Vec3; 3],
    tex: [u16; 6],
    light: f32,
) {
    // (normal, tangent, bitangent) in box space, tangent x bitangent = normal.
    const FACES: [([f32; 3], [f32; 3], [f32; 3], u16); 6] = [
        ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0], 210),
        ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], 190),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 228),
        ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 172),
        ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0], 256),
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], 140),
    ];
    // Box space -> world, scaled by the half extent of that axis.
    let to_world = |v: [f32; 3]| {
        axes[0] * (v[0] * half[0]) + axes[1] * (v[1] * half[1]) + axes[2] * (v[2] * half[2])
    };
    for (k, (n, t, b, shade)) in FACES.into_iter().enumerate() {
        let (fc, tv, bv) = (centre + to_world(n), to_world(t), to_world(b));
        let p = |u: f32, v: f32| {
            let q = fc + tv * u + bv * v;
            [q.x, q.y, q.z]
        };
        out.push(FreeQuad {
            pos: [p(-1.0, -1.0), p(1.0, -1.0), p(1.0, 1.0), p(-1.0, 1.0)],
            uv: [[0.0, 16.0], [16.0, 16.0], [16.0, 0.0], [0.0, 0.0]],
            tex: tex[k],
            shade,
            light,
            glow: 0.0,
        });
    }
}

/// Places boxes in a creature's (or player's) own axes: x to its right, y up, z forward.
pub struct Body<'a> {
    pub out: &'a mut Vec<FreeQuad>,
    pub feet: Vec3,
    pub yaw: f32,
    pub light: f32,
}

impl Body<'_> {
    /// A box tilted by `pitch` (forward end up) and `roll` (right side up)
    /// around its centre; `face`, if any, replaces the front texture.
    pub fn part(
        &mut self,
        at: [f32; 3],
        half: [f32; 3],
        [pitch, roll]: [f32; 2],
        skin: Block,
        face: Option<Block>,
    ) {
        let fwd = Vec3::new(self.yaw.sin(), 0.0, self.yaw.cos());
        let right = Vec3::new(self.yaw.cos(), 0.0, -self.yaw.sin());
        let centre = self.feet + right * at[0] + Vec3::UP * at[1] + fwd * at[2];
        let (s, c) = pitch.sin_cos();
        let (u, f) = (Vec3::UP * c - fwd * s, fwd * c + Vec3::UP * s);
        let (s, c) = roll.sin_cos();
        let (r, u) = (right * c + u * s, u * c - right * s);
        let mut skin = skin_of(skin);
        if let Some(b) = face {
            skin[2] = Textures::index(b, Slot::Side) as u16;
        }
        push_box(self.out, centre, half, [r, u, f], skin, self.light);
    }

    /// A limb hanging from `pivot`, swung forward by `angle`.
    pub fn leg(&mut self, pivot: [f32; 3], half: [f32; 3], angle: f32, skin: Block) {
        let (s, c) = angle.sin_cos();
        let at = [pivot[0], pivot[1] - half[1] * c, pivot[2] + half[1] * s];
        self.part(at, half, [angle, 0.0], skin, None);
    }
}

/// A player avatar (head, body, arms, legs) standing at `feet`, facing
/// `yaw`. `walk` is the walking phase (radians) and `swing` 0..1 how much
/// the limbs move.
pub fn push_avatar(
    out: &mut Vec<FreeQuad>,
    feet: Vec3,
    yaw: f32,
    walk: f32,
    swing: f32,
    light: f32,
) {
    use kbx_voxel::block::{FACE, PANTS, SHIRT, SKIN};
    let mut b = Body {
        out,
        feet,
        yaw,
        light,
    };
    let a = walk.sin() * 0.7 * swing;
    let limb = [0.125, 0.375, 0.125];
    for (x, k) in [(-1.0, 1.0), (1.0, -1.0)] {
        b.leg([x * 0.125, 0.75, 0.0], limb, -a * k, PANTS);
        b.leg([x * 0.375, 1.5, 0.0], limb, a * k, SHIRT);
    }
    b.part(
        [0.0, 1.125, 0.0],
        [0.25, 0.375, 0.125],
        [0.0, 0.0],
        SHIRT,
        None,
    );
    b.part(
        [0.0, 1.75, 0.0],
        [0.25, 0.25, 0.25],
        [0.0, 0.0],
        SKIN,
        Some(FACE),
    ); // looks forward
}
