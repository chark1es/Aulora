//! The iPhone app. `aulora-screens` decides what is shown and what a tap means, without
//! UIKit. `app` runs it on the main thread and carries out what it wants, and `form`, `list`,
//! `paper`, `talk` and `look` draw what it describes on the stacks of `aulora-ui-uikit`. `face`
//! is a person or a workspace in a row. `files`, `pick`, `image`, `going` and `tile` are for
//! files in messages. `touches` finds the row that a finger meant, and `gate` keeps one from what has
//! just come by itself. `wall` draws a board, and `day` a calendar. `vault`, `keychain` and
//! `trust` are what iOS adds to the network's thread of `aulora-account`. `notices` shows what there
//! is to say while nobody looks at the app, and `push` is a process of its own for that.

#[cfg(target_os = "ios")]
pub mod app;
#[cfg(target_os = "ios")]
mod call;
#[cfg(target_os = "ios")]
#[cfg_attr(
    not(feature = "calls"),
    allow(dead_code, reason = "only calls open them")
)]
mod camera;
#[cfg(target_os = "ios")]
mod day;
#[cfg(target_os = "ios")]
mod disk;
#[cfg(target_os = "ios")]
mod emojis;
#[cfg(target_os = "ios")]
mod entry;
#[cfg(target_os = "ios")]
mod face;
#[cfg(target_os = "ios")]
mod files;
#[cfg(target_os = "ios")]
mod float;
#[cfg(target_os = "ios")]
mod form;
#[cfg(target_os = "ios")]
mod front;
#[cfg(target_os = "ios")]
mod gate;
#[cfg(target_os = "ios")]
mod going;
#[cfg(target_os = "ios")]
mod image;
#[cfg(target_os = "ios")]
pub mod keychain;
#[cfg(target_os = "ios")]
mod leaf;
#[cfg(target_os = "ios")]
mod list;
#[cfg(target_os = "ios")]
mod look;
#[cfg(target_os = "ios")]
mod message;
#[cfg(target_os = "ios")]
mod network;
#[cfg(target_os = "ios")]
mod notices;
#[cfg(target_os = "ios")]
mod paper;
#[cfg(target_os = "ios")]
mod pick;
#[cfg(target_os = "ios")]
mod picture;
#[cfg(target_os = "ios")]
mod play;
#[cfg(target_os = "ios")]
pub mod push;
#[cfg(target_os = "ios")]
mod ring;
#[cfg(target_os = "ios")]
mod scene;
#[cfg(target_os = "ios")]
mod screen;
#[cfg(target_os = "ios")]
mod shared;
#[cfg(target_os = "ios")]
mod sound;
#[cfg(target_os = "ios")]
mod talk;
#[cfg(target_os = "ios")]
mod tile;
#[cfg(target_os = "ios")]
mod touches;
#[cfg(all(target_os = "ios", feature = "trial"))]
pub mod trial;
#[cfg(target_os = "ios")]
pub mod trust;
pub mod vault;
#[cfg(target_os = "ios")]
mod visit;
#[cfg(target_os = "ios")]
mod wall;
