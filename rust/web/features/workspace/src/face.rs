//! Pictures of people and of the workspace, wherever a name stands.
use aulora_api::Id;
use aulora_web_ui::{Face, avatar};
use leptos::prelude::*;

/// Somebody's picture, to stand beside their name. `size` is in pixels.
pub fn face(user: &Id, size: u32) -> AnyView {
    avatar(Face::Person(user.to_string()), size)
}

/// The workspace's logo, or its generated icon.
pub fn emblem(size: u32) -> AnyView {
    avatar(Face::Workspace, size)
}
