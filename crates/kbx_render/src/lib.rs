//! Kebitx Graphics Engine — software (CPU-only) renderer.
//!
//! No GPU API of any kind: triangles are transformed, clipped and rasterized
//! on the CPU across all cores, into a framebuffer the platform layer blits.

pub mod raster;
#[cfg(target_arch = "x86_64")]
mod band;
mod cull;
#[cfg(target_arch = "x86_64")]
mod shadow;
pub mod post;
pub mod span;
pub mod texture;
pub mod vivid;

pub use raster::{Camera, Clouds, DrawItem, FreeQuad, RenderStats, Renderer, lerp_rgb};
pub use span::LightColors;
pub use texture::Textures;
