//! Meetings, guests and transcripts through their commands, queries, streams, jobs
//! and routes. LiveKit, the transcriber and the summary service are played by
//! fakes.
mod door;
mod guests;
mod hall;
mod ingest;
mod library;
mod live;
mod plan;
mod reminders;
mod sessions;
mod summaries;
#[path = "../support/mod.rs"]
mod support;

// The workspace and the LiveKit of the tests for calls. Not every part of them is
// needed here.
#[allow(dead_code)]
#[path = "../calls/livekit.rs"]
mod livekit;
#[path = "../calls/signal.rs"]
mod signal;
#[allow(dead_code)]
#[path = "../calls/world.rs"]
mod world;
