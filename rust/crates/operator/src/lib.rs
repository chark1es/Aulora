//! Installs, updates and looks after an Aulora server. `auloractl` runs on the
//! operator's machine and drives Docker Compose. The server shares the parts
//! that both need: the list of settings, the deployment's files and the signed
//! releases.
#![forbid(unsafe_code)]

pub mod check;
pub mod env_file;
pub mod files;
pub mod host;
pub mod import;
pub mod install;
pub mod key;
pub mod limits;
pub mod old_env;
pub mod program;
pub mod push;
pub mod push_relay;
pub mod release;
pub mod service;
pub mod settings;
pub mod transcriber;
pub mod update;
pub mod vault;
pub mod watch;
