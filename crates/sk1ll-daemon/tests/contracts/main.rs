//! The daemon's contracts with what is outside it, through its public API:
//! how it reads local API requests, its files on disk (records, snapshots, the
//! Machine lock) and the service files it installs.

mod api;
mod config;
mod machine_lock;
mod service;
mod state;
