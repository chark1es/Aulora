//! Connected accounts, GitHub and Google Calendar, through the real routes and
//! jobs. The services are played by [`net`].
mod app;
mod calendar;
mod github;
mod google;
mod grants;
mod meetings;
mod net;
mod octo;
#[path = "../support/mod.rs"]
mod support;
mod world;
