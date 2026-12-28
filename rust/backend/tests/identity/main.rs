//! Accounts, sign-in, second factors, providers, setup and mail, through the
//! real routes. Other servers are played by [`net`].
mod account;
mod admin;
mod bans;
mod factor;
mod invite;
mod mail;
mod net;
mod provider;
mod roles;
mod session;
#[path = "../support/mod.rs"]
mod support;
mod world;
