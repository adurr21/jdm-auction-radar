//! jdm-auction-radar: a local Discord bot that watches Japanese vehicle listing
//! sites and alerts a server when a matching car is newly listed.
//!
//! The crate is split into small modules so each part can be tested on its own.
//!
//! * [`domain`] — listing, search query and watch types plus text parsing
//! * [`config`] — the `config.toml` file
//! * [`sources`] — site adapters (URL building, page parsing) and the HTTP client

pub mod config;
pub mod domain;
pub mod sources;
pub mod store;
