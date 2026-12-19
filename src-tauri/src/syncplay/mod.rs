//! Native Syncplay 1.7-compatible server, plus the YarmiplayTV extensions.

pub mod admission;
pub mod devices;
pub mod discovery;
pub mod events;
pub mod ext;
pub mod images;
pub mod libraries;
pub mod managed;
pub mod mux;
pub mod protocol;
pub mod room;
pub mod server;
#[cfg(test)]
mod stress;
pub mod voice;

pub use crate::config::SyncplayAccess;
pub use room::{RoomInfo, SyncplayOptions};
pub use server::{AuthorizeFn, Extensions, PlexInviteFn, SyncplayServer};

impl From<&crate::config::SyncplaySettings> for SyncplayOptions {
    fn from(s: &crate::config::SyncplaySettings) -> Self {
        let password = if s.access.uses_password() {
            s.password.clone()
        } else {
            String::new()
        };
        Self {
            access: s.access,
            password,
            auto_approve_password: s.auto_approve_password,
            motd: s.motd.clone(),
            isolate_rooms: s.isolate_rooms,
            disable_chat: s.disable_chat,
            disable_ready: s.disable_ready,
            max_chat_message_length: s.max_chat_message_length as usize,
            max_username_length: s.max_username_length as usize,
            vanilla_mode: s.vanilla_mode,
            file_relay: s.relay_effective(),
            managed_rooms: s.managed_rooms,
            // Filled in from the device store by the caller.
            room_salt: String::new(),
            web_origins: s
                .web_origins
                .iter()
                .filter_map(|o| crate::config::normalize_origin(o))
                .collect(),
        }
    }
}
