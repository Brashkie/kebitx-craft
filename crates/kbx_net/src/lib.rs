//! Kebitx Craft networking: own binary protocol over the OS's TCP sockets
//! (`std::net` only, no external crates), dedicated server and client.

pub mod client;
pub mod conn;
pub mod protocol;
pub mod server;

pub use client::Client;
pub use protocol::{ClientMsg, DEFAULT_PORT, PROTOCOL, ServerMsg};
pub use server::Server;
