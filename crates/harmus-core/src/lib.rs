//! harmus-core — the Harmus agent core.
//!
//! The coding-agent engine, extracted from the upstream
//! coding-agent package and rebuilt in Rust for Harmus: the agent loop,
//! built-in tools, session persistence, markdown context loading
//! (`harmus.md` and friends), `.harmusignore`, and the model provider
//! layer (local + API).
//!
//! Harmus is a Fumaly project.

pub mod agent;
pub mod answer;
pub mod artifacts;
pub mod checkpoint;
pub mod compact;
pub mod config;
pub mod context;
pub mod delivery;
pub mod diagnostics;
pub mod evidence;
pub mod failure;
pub mod git;
pub mod ignore;
pub mod index;
pub mod integration;
pub mod mcp;
pub mod memory;
pub mod mode;
pub mod orchestrator;
pub mod patch;
pub mod plan;
pub mod process;
pub mod providers;
pub mod repair;
pub mod repo;
pub mod report;
pub mod review;
pub mod routing;
pub mod rpc;
pub mod security;
pub mod session;
pub mod skills;
pub mod strategy;
pub mod subagent;
pub mod symbols;
pub mod system;
pub mod testrunner;
pub mod tools;
pub mod trace;
pub mod types;
pub mod update;
pub mod util;
pub mod verify;
pub mod workflow;
pub mod workspace;

/// Product version, from the repository `VERSION` file (see `build.rs`).
pub const VERSION: &str = env!("HARMUS_VERSION");
/// Product display name.
pub const PRODUCT: &str = "Harmus";
/// Vendor.
pub const VENDOR: &str = "Harmus";
/// Agent directory name (project and global).
pub const AGENT_DIR: &str = ".harmus";
