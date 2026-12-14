//! Kebitx Graphics Engine — software (CPU-only) renderer.
//!
//! No GPU API of any kind: triangles are transformed, clipped and rasterized
//! on the CPU across all cores, into a framebuffer the platform layer blits.
// Vivid and the AVX2 rasterizer are x86-64 only: elsewhere parts of them are
// never reached.
#![cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]

#[cfg(target_arch = "x86_64")]
mod band;
mod cull;
pub mod raster;
mod shadow;
pub mod span;
pub mod texture;
pub mod vivid;

pub use raster::{Camera, Clouds, DrawItem, FreeQuad, RenderStats, Renderer, lerp_rgb};
pub use span::LightColors;
pub use texture::Textures;
