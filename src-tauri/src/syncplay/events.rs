//! Generic room event stream and control handle for automation, hooks, or
//! downstream builds. A stock server attaches no link, so nothing is recorded
//! and existing clients see no change.

use super::room::{ConnId, ServerState};
use parking_lot::Mutex;
use std::collections::HashSet;
use std::sync::{Arc, Weak};
use tokio::sync::mpsc::UnboundedSender;

/// Chat speaker used for server notices. Nobody can log in with this name.
pub const SERVER_SPEAKER: &str = "YarmiplayServerTV";

#[derive(Debug, Clone, PartialEq)]
pub enum RoomEvent {
    /// Login or room move.
    Joined {
        conn: ConnId,
        room: String,
        user: String,
        device: Option<String>,
    },
    Left {
        conn: ConnId,
    },
    Chat {
        conn: ConnId,
        room: String,
        user: String,
        message: String,
    },
    Playlist {
        conn: ConnId,
        room: String,
        user: String,
        files: Vec<String>,
    },
    PlaylistIndex {
        conn: ConnId,
        room: String,
        user: String,
        index: Option<usize>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub conn: ConnId,
    pub user: String,
    pub room: String,
    pub device: Option<String>,
    pub can_control: bool,
}

/// Attached by a downstream build that wants room events and a control handle.
#[derive(Clone)]
pub struct RoomEventLink {
    pub events: UnboundedSender<RoomEvent>,
    /// Called with a handle for each new server.
    pub attach: Arc<dyn Fn(RoomControl) + Send + Sync>,
}

/// Control a running server. Methods no-op once the server has stopped.
#[derive(Clone)]
pub struct RoomControl {
    state: Weak<Mutex<ServerState>>,
}

impl RoomControl {
    pub fn new(state: Weak<Mutex<ServerState>>) -> Self {
        Self { state }
    }

    fn with_state<T>(&self, f: impl FnOnce(&mut ServerState) -> T) -> Option<T> {
        let state = self.state.upgrade()?;
        let mut guard = state.lock();
        Some(f(&mut guard))
    }

    /// Post `text` as [`SERVER_SPEAKER`], one chat message per line.
    pub fn chat(&self, room: &str, text: &str) -> bool {
        self.with_state(|s| s.inject_chat(room, SERVER_SPEAKER, text))
            .unwrap_or(false)
    }

    pub fn set_playlist(&self, room: &str, files: Vec<String>, index: Option<usize>) -> bool {
        self.with_state(|s| s.control_set_playlist(room, files, index))
            .unwrap_or(false)
    }

    pub fn playlist(&self, room: &str) -> Option<(Vec<String>, Option<usize>)> {
        self.with_state(|s| s.room_playlist(room)).flatten()
    }

    pub fn playlist_names(&self) -> HashSet<(String, String)> {
        self.with_state(|s| s.all_playlist_names())
            .unwrap_or_default()
    }

    pub fn paused(&self, room: &str) -> Option<bool> {
        self.with_state(|s| s.room_paused(room)).flatten()
    }

    /// The files `room`'s members have loaded (a solo pick is not on the playlist).
    pub fn files(&self, room: &str) -> Vec<String> {
        self.with_state(|s| s.room_files(room))
            .unwrap_or_default()
    }

    pub fn member(&self, conn: ConnId) -> Option<Member> {
        self.with_state(|s| s.member(conn)).flatten()
    }

    pub fn members(&self, room: &str) -> Vec<Member> {
        self.with_state(|s| s.members_in(room)).unwrap_or_default()
    }

    pub fn all_members(&self) -> Vec<Member> {
        self.with_state(|s| s.all_members()).unwrap_or_default()
    }
}
