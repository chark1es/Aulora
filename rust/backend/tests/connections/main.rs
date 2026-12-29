//! Connected accounts, GitHub and Google Calendar, through the real routes and
//! jobs. The services are played by [`net`].
mod app;
#[path = "../bucket/mod.rs"]
mod bucket;
mod calendar;
mod calendar_more;
mod calendar_others;
mod chat;
mod github;
mod google;
mod grants;
mod held;
mod meetings;
mod net;
mod notices;
mod octo;
mod repeats;
#[path = "../support/mod.rs"]
mod support;
mod world;
