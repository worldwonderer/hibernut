//! hibernut — compress, back up and archive AI coding sessions.
//!
//! One core (this library) with several front ends that all talk to it:
//! the CLI, the local web UI (`hibernut web`), the MCP server (`hibernut mcp`),
//! the TUI and the desktop tray app.

#![allow(clippy::type_complexity)]

pub mod agents;
pub mod archive;
pub mod backend;
pub mod cli;
pub mod config;
pub mod crypto;
pub mod engine;
mod han;
pub mod i18n;
pub mod index;
pub mod lock;
pub mod mcp;
pub mod memory;
#[cfg(feature = "remote")]
pub mod net;
mod picture;
mod prompt;
pub mod redact;
mod repoint;
pub mod scheduler;
pub mod store;
mod swap;
pub mod transcript;
pub mod update;
pub mod usage;
pub mod util;
pub mod web;

#[cfg(feature = "tui")]
pub mod tui;

pub use engine::Engine;
