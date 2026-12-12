//! Inventory (36 stacks, first 9 = hotbar) and crafting recipes.

use std::borrow::Cow;

use kbx_voxel::Block;
use kbx_voxel::block::*;

pub const SLOTS: usize = 36;
pub const HOTBAR_SLOTS: usize = 9;
pub const MAX_STACK: u16 = 64;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Stack {
    pub block: Block,
    pub count: u16,
}

impl Stack {
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

#[derive(Clone)]
pub struct Recipe {
    pub inputs: Cow<'static, [(Block, u16)]>,
    pub output: (Block, u16),
}

/// Kebitx's own recipe book (no crafting grid: ingredients and counts).
pub const RECIPES: &[Recipe] = &[
    Recipe {
        inputs: Cow::Borrowed(&[(LOG, 1)]),
        output: (PLANKS, 4),
    },
    Recipe {
        inputs: Cow::Borrowed(&[(BIRCH_LOG, 1)]),
        output: (PLANKS, 4),
    },
    Recipe {
        inputs: Cow::Borrowed(&[(PINE_LOG, 1)]),
        output: (PLANKS, 4),
    },
    Recipe {
        inputs: Cow::Borrowed(&[(MOSSY, 1)]),
        output: (COBBLE, 1),
    },
    Recipe {
        inputs: Cow::Borrowed(&[(COBBLE, 1)]),
        output: (STONE, 1),
    },
    Recipe {
        inputs: Cow::Borrowed(&[(SAND, 2)]),
        output: (GLASS, 1),
    },
    Recipe {
        inputs: Cow::Borrowed(&[(DIRT, 2), (SAND, 2)]),
        output: (BRICK, 2),
    },
    Recipe {
        inputs: Cow::Borrowed(&[(GLASS, 1), (LOG, 1)]),
        output: (LAMP, 1),
    },
    Recipe {
        inputs: Cow::Borrowed(&[(PLANKS, 3)]),
        output: (LOG, 1),
    },
];

#[derive(Clone)]
pub struct Inventory {
    pub slots: [Stack; SLOTS],
    /// Selected hotbar slot, 0..9.
    pub selected: usize,
    /// Creative: infinite blocks from a fixed palette, nothing is consumed.
    pub creative: bool,
}

impl Default for Inventory {
    fn default() -> Self {
        Inventory {
            slots: [Stack::default(); SLOTS],
            selected: 0,
            creative: false,
        }
    }
}

impl Inventory {
    /// Adds blocks, filling existing stacks first. Returns what did not fit.
    pub fn add(&mut self, block: Block, mut n: u16) -> u16 {
        for pass in 0..2 {
            for s in self.slots.iter_mut() {
                if n == 0 {
                    return 0;
                }
                let fits = if pass == 0 {
                    s.count > 0 && s.block == block
                } else {
                    s.is_empty()
                };
                if fits {
                    s.block = block;
                    let take = (MAX_STACK - s.count).min(n);
                    s.count += take;
                    n -= take;
                }
            }
        }
        n
    }

    pub fn count(&self, block: Block) -> u32 {
        self.slots
            .iter()
            .filter(|s| s.block == block)
            .map(|s| s.count as u32)
            .sum()
    }

    /// Removes `n` blocks (from any slots, last first). False if not enough.
    pub fn take(&mut self, block: Block, mut n: u16) -> bool {
        if self.count(block) < n as u32 {
            return false;
        }
        for s in self.slots.iter_mut().rev() {
            if s.block == block && s.count > 0 {
                let t = s.count.min(n);
                s.count -= t;
                n -= t;
                if n == 0 {
                    break;
                }
            }
        }
        true
    }

    /// The block the player would place now, if any.
    pub fn held(&self) -> Option<Block> {
        if self.creative {
            Some(HOTBAR[self.selected])
        } else {
            let s = self.slots[self.selected];
            (!s.is_empty()).then_some(s.block)
        }
    }

    /// Consumes one held block (no-op in creative).
    pub fn consume_held(&mut self) {
        if !self.creative {
            let s = &mut self.slots[self.selected];
            s.count = s.count.saturating_sub(1);
        }
    }

    pub fn can_craft(&self, r: &Recipe) -> bool {
        r.inputs.iter().all(|&(b, n)| self.count(b) >= n as u32)
    }

    /// Crafts once. Fails (changing nothing) if ingredients or room are missing.
    pub fn craft(&mut self, r: &Recipe) -> bool {
        if !self.can_craft(r) {
            return false;
        }
        let backup = self.slots;
        for &(b, n) in r.inputs.iter() {
            self.take(b, n);
        }
        if self.add(r.output.0, r.output.1) > 0 {
            self.slots = backup; // no room for the result
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_stacks_and_overflows() {
        let mut inv = Inventory::default();
        assert_eq!(inv.add(DIRT, 100), 0);
        assert_eq!(
            inv.slots[0],
            Stack {
                block: DIRT,
                count: 64
            }
        );
        assert_eq!(
            inv.slots[1],
            Stack {
                block: DIRT,
                count: 36
            }
        );
        assert_eq!(inv.add(DIRT, 64 * 40), 64 * 40 - (64 * 36 - 100));
        assert_eq!(inv.count(DIRT), 64 * 36);
    }

    #[test]
    fn crafting_consumes_inputs() {
        let mut inv = Inventory::default();
        inv.add(LOG, 2);
        assert!(inv.craft(&RECIPES[0]));
        assert_eq!(inv.count(LOG), 1);
        assert_eq!(inv.count(PLANKS), 4);
        let lamp = RECIPES.iter().find(|r| r.output.0 == LAMP).unwrap();
        assert!(!inv.craft(lamp), "crafted without glass");
        assert_eq!(inv.count(LOG), 1, "failed craft consumed something");
    }

    #[test]
    fn held_and_consume() {
        let mut inv = Inventory::default();
        assert_eq!(inv.held(), None);
        inv.add(BRICK, 1);
        assert_eq!(inv.held(), Some(BRICK));
        inv.consume_held();
        assert_eq!(inv.held(), None);
        inv.creative = true;
        assert_eq!(inv.held(), Some(HOTBAR[0]));
    }
}
