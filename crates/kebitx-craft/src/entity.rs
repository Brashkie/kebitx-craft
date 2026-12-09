//! Entities: dropped items. They fall with physics, float in water, are
//! pulled towards a nearby player and picked up into the inventory.

use kbx_math::Vec3;
use kbx_render::texture::Slot;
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
        let r = |k: u32| ((seed.wrapping_mul(2654435761).wrapping_add(k * 40503) >> 8) & 0xFF) as f32 / 255.0 - 0.5;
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
    pub fn update(&mut self, world: &World, player_centre: Vec3, inv: &mut Inventory, dt: f32) -> usize {
        let mut picked = 0;
        self.items.retain_mut(|it| {
            it.age += dt;
            if it.age > LIFETIME {
                return false;
            }
            let (x, y, z) = (it.pos.x.floor() as i32, it.pos.y.floor() as i32, it.pos.z.floor() as i32);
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

    /// Spinning, bobbing little cubes as free quads.
    pub fn quads(&self, world: &World, daylight: f32, out: &mut Vec<FreeQuad>) {
        for it in &self.items {
            let a = it.age * 1.8;
            let (s, c) = a.sin_cos();
            let bob = (it.age * 3.0).sin() * 0.05 + 0.08;
            let centre = it.pos + Vec3::new(0.0, SIZE * 0.5 + bob, 0.0);
            let rot = |v: Vec3| Vec3::new(v.x * c - v.z * s, v.y, v.x * s + v.z * c);
            // Sky-exposed items are lit by the sun; covered ones are dim.
            let (bx, by, bz) = (it.pos.x.floor() as i32, it.pos.y.floor() as i32, it.pos.z.floor() as i32);
            let covered = world.surface_y(bx, bz).is_some_and(|top| top > by);
            let light = if covered { 70.0 } else { 255.0 * daylight.max(0.25) };
            // (normal, tangent, bitangent) with tangent x bitangent = normal.
            let faces = [
                (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 1.0, 0.0), Slot::Side, 210),
                (Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 1.0, 0.0), Slot::Side, 190),
                (Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Slot::Side, 228),
                (Vec3::new(0.0, 0.0, -1.0), Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Slot::Side, 172),
                (Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, -1.0), Slot::Top, 256),
                (Vec3::new(0.0, -1.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), Slot::Bottom, 140),
            ];
            let h = SIZE * 0.5;
            for (n, t, b, slot, shade) in faces {
                let (n, t, b) = (rot(n), rot(t), rot(b));
                let fc = centre + n * h;
                let p = |u: f32, v: f32| {
                    let q = fc + t * (u * h) + b * (v * h);
                    [q.x, q.y, q.z]
                };
                out.push(FreeQuad {
                    pos: [p(-1.0, -1.0), p(1.0, -1.0), p(1.0, 1.0), p(-1.0, 1.0)],
                    uv: [[0.0, 16.0], [16.0, 16.0], [16.0, 0.0], [0.0, 0.0]],
                    tex: Textures::index(it.block, slot) as u16,
                    shade,
                    light,
                });
            }
        }
    }
}
