//! jdm-auction-radar: a local Discord bot that watches Japanese vehicle listing
//! sites and alerts a server when a matching car is newly listed.
//!
//! The crate is split into small modules so each part can be tested on its
//! own:
//!
//! * [`domain`] — listing and price types plus the text parsing sites need
//! * [`catalog`] — the make/model catalogue behind the Discord dropdowns
//! * [`sources`] — site adapters (URL building, page parsing) and the HTTP client
//! * [`store`] — SQLite persistence
//! * [`matching`] — groups watches into site searches and applies their limits
//! * [`alert`] — turns a new listing into the Discord message a server receives
//! * [`scanner`] — the polling loop that ties everything together
//! * [`discord`] — slash commands, dropdowns and the gateway connection
//! * [`config`] — the `config.toml` file
//! * [`batch`] — adding many watches to a server outside Discord

pub mod alert;
pub mod batch;
pub mod catalog;
pub mod catalog_sync;
pub mod config;
pub mod discord;
pub mod domain;
pub mod matching;
pub mod scanner;
pub mod sources;
pub mod store;
