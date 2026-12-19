//! Info: (20261219 - Luphia)
//! Vinculum client (CHAIN.md §4.5, C1.5): repositories, refs and objects on the Borg chain, and
//! `git-remote-borg`, so people use ordinary git and drones keep their genome there.
//!
//! - [`object`]: git objects in both id formats (SHA-1 ↔ SHA-256 translation);
//! - [`local`]: the local repository through `git`;
//! - [`chain`]: protocol calls and object blocks;
//! - [`remote`]: push and fetch, public (one block per object) and private (encrypted bundles);
//! - [`helper`]: the git remote helper protocol.

pub mod chain;
pub mod delivery;
pub mod escrow;
pub mod helper;
pub mod local;
pub mod object;
pub mod remote;
