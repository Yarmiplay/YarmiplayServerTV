//! Approve or deny waiting devices from room chat. Applies only when devices
//! wait for host approval. A matching command is answered by the server and
//! is not broadcast as chat.

use super::devices::{DeviceStore, OpenRequest};
use super::events::SERVER_SPEAKER;
use super::room::{AdmissionLook, AdmissionReply};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// `yes` / `no` act only when a request in the room was announced this recently.
pub const YES_NO_WINDOW: Duration = Duration::from_secs(3 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatCommand {
    Yes,
    No,
    Pending,
    Approve(String),
    Deny(String),
}

/// A chat message is a command only when the entire trimmed text matches.
pub fn parse_command(message: &str) -> Option<ChatCommand> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "yes" => Some(ChatCommand::Yes),
        "no" => Some(ChatCommand::No),
        "pending" => Some(ChatCommand::Pending),
        _ => {
            let (verb, rest) = trimmed.split_once(char::is_whitespace)?;
            let name = rest.trim();
            if name.is_empty() {
                return None;
            }
            match verb.to_ascii_lowercase().as_str() {
                "approve" => Some(ChatCommand::Approve(name.to_string())),
                "deny" => Some(ChatCommand::Deny(name.to_string())),
                _ => None,
            }
        }
    }
}

pub fn is_version_command(message: &str) -> bool {
    message.trim().eq_ignore_ascii_case("version")
}

pub fn version_reply() -> String {
    format!(
        "YarmiplayServerTV {}, Syncplay {}",
        env!("CARGO_PKG_VERSION"),
        super::protocol::SERVER_VERSION
    )
}

fn strip_controls(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string()
}

fn base_label(req: &OpenRequest) -> String {
    let user = strip_controls(&req.username);
    if !user.is_empty() {
        return user;
    }
    let device = strip_controls(&req.device_name);
    if !device.is_empty() {
        return device;
    }
    "Someone".into()
}

fn labels_for(reqs: &[OpenRequest]) -> Vec<(String, &OpenRequest)> {
    let bases: Vec<String> = reqs.iter().map(base_label).collect();
    reqs.iter()
        .enumerate()
        .map(|(i, req)| {
            let base = &bases[i];
            let dup_name = bases.iter().filter(|b| b.eq_ignore_ascii_case(base)).count() > 1;
            let label = if !dup_name {
                base.clone()
            } else {
                let dup_ip = reqs.iter().enumerate().any(|(j, other)| {
                    j != i
                        && bases[j].eq_ignore_ascii_case(base)
                        && other.ip == req.ip
                });
                if dup_ip {
                    format!("{base} ({}, {})", req.ip, req.fingerprint)
                } else {
                    format!("{base} ({})", req.ip)
                }
            };
            (label, req)
        })
        .collect()
}

fn for_room<'a>(reqs: &'a [OpenRequest], room: &str) -> Vec<&'a OpenRequest> {
    reqs.iter()
        .filter(|r| r.room.as_deref() == Some(room))
        .collect()
}

fn resolve_name<'a>(
    labeled: &'a [(String, &'a OpenRequest)],
    name: &str,
) -> Result<&'a OpenRequest, String> {
    let want = name.trim();
    let mut hits: Vec<&OpenRequest> = Vec::new();
    for (label, req) in labeled {
        let base = base_label(req);
        let candidates = [
            label.clone(),
            base.clone(),
            format!("{base} ({})", req.ip),
            format!("{base} {}", req.ip),
            format!("{base} ({}, {})", req.ip, req.fingerprint),
            req.ip.clone(),
        ];
        if candidates.iter().any(|c| c.eq_ignore_ascii_case(want)) {
            hits.push(*req);
        }
    }
    hits.sort_by(|a, b| a.fingerprint.cmp(&b.fingerprint));
    hits.dedup_by(|a, b| a.fingerprint == b.fingerprint);
    match hits.len() {
        0 => Err(String::new()),
        1 => Ok(hits[0]),
        _ => Err(format!(
            "More than one {want} is waiting. Use approve {want} ({}) or approve {want} ({}).",
            hits[0].ip, hits[1].ip
        )),
    }
}

fn recently_announced(req: &OpenRequest, now: Instant) -> bool {
    req.announced_at
        .is_some_and(|t| now.duration_since(t) <= YES_NO_WINDOW)
}

/// Handle a room-chat admission command. `None` means the message stays chat.
pub fn handle(
    store: &DeviceStore,
    look: &AdmissionLook,
    sender_approved: bool,
    max_chat: usize,
) -> Option<AdmissionReply> {
    if is_version_command(&look.message) {
        return Some(AdmissionReply {
            here: vec![version_reply()],
            all_rooms: Vec::new(),
        });
    }
    let cmd = parse_command(&look.message)?;
    if !sender_approved {
        return None;
    }
    let open = store.open_requests();
    let room_reqs: Vec<OpenRequest> = for_room(&open, &look.room)
        .into_iter()
        .cloned()
        .collect();
    let labeled = labels_for(&room_reqs);
    let sender = {
        let s = strip_controls(&look.username);
        if s.is_empty() {
            "Someone".into()
        } else {
            s
        }
    };

    let reply = |lines: Vec<String>| {
        Some(AdmissionReply {
            here: lines,
            all_rooms: Vec::new(),
        })
    };

    match cmd {
        ChatCommand::Pending => {
            if room_reqs.is_empty() {
                return None;
            }
            let names: Vec<String> = labeled.iter().map(|(l, _)| l.clone()).collect();
            if names.is_empty() {
                reply(vec!["Nobody is waiting.".into()])
            } else {
                reply(vec![format!("Waiting: {}.", names.join(", "))])
            }
        }
        ChatCommand::Yes | ChatCommand::No => {
            let now = Instant::now();
            if !room_reqs.iter().any(|r| recently_announced(r, now)) {
                return None;
            }
            if room_reqs.len() > 1 {
                return reply(vec![
                    "Several people are waiting. Use approve …".into(),
                ]);
            }
            let req = &room_reqs[0];
            let label = labeled
                .iter()
                .find(|(_, r)| r.fingerprint == req.fingerprint)
                .map(|(l, _)| l.clone())
                .unwrap_or_else(|| base_label(req));
            act(store, req, matches!(cmd, ChatCommand::Yes), &label, &sender)
        }
        ChatCommand::Approve(ref name) | ChatCommand::Deny(ref name) => {
            let approve = matches!(cmd, ChatCommand::Approve(_));
            match resolve_name(&labeled, name) {
                Ok(req) => {
                    let label = labeled
                        .iter()
                        .find(|(_, r)| r.fingerprint == req.fingerprint)
                        .map(|(l, _)| l.clone())
                        .unwrap_or_else(|| base_label(req));
                    act(store, req, approve, &label, &sender)
                }
                Err(msg) if msg.is_empty() => None,
                Err(msg) => reply(vec![msg]),
            }
        }
    }
    .map(|mut r| {
        for line in &mut r.here {
            *line = super::protocol::truncate(line, max_chat);
        }
        r
    })
}

fn act(
    store: &DeviceStore,
    req: &OpenRequest,
    approve: bool,
    label: &str,
    sender: &str,
) -> Option<AdmissionReply> {
    let result = if approve {
        store.approve(&req.fingerprint)
    } else {
        store.deny(&req.fingerprint)
    };
    let line = match result {
        Ok(()) if approve => format!("{label} approved by {sender}"),
        Ok(()) => format!("{label} denied by {sender}"),
        Err(e) => e,
    };
    Some(AdmissionReply {
        here: vec![line],
        all_rooms: Vec::new(),
    })
}

/// Join notice posted to the requested room when a waiting device appears.
pub fn join_notice(label: &str, max_chat: usize) -> Vec<String> {
    let first = format!("{label} wants to join.");
    let second = format!("Reply yes / no, or approve {label} / deny {label}.");
    let combined = format!("{first} {second}");
    if combined.len() <= max_chat {
        vec![combined]
    } else {
        vec![first, second]
    }
}

pub fn label_for(store: &DeviceStore, fingerprint: &str, room: &str) -> Option<String> {
    let open = store.open_requests();
    let room_reqs: Vec<OpenRequest> = for_room(&open, room).into_iter().cloned().collect();
    labels_for(&room_reqs)
        .into_iter()
        .find(|(_, r)| r.fingerprint == fingerprint)
        .map(|(l, _)| l)
}

/// Build the admission hook the Syncplay room state calls for each chat line.
pub fn hook(
    store: Arc<DeviceStore>,
    approved: Arc<dyn Fn(&str) -> bool + Send + Sync>,
) -> super::room::AdmissionHook {
    Arc::new(move |look: &AdmissionLook| {
        let sender_ok = look
            .device
            .as_deref()
            .is_some_and(|fp| approved(fp) || store.is_approved(fp));
        handle(&store, look, sender_ok, 150)
    })
}

pub fn speaker() -> &'static str {
    SERVER_SPEAKER
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syncplay::room::AdmissionLook;

    fn look(msg: &str, room: &str) -> AdmissionLook {
        AdmissionLook {
            message: msg.into(),
            username: "host".into(),
            device: Some("HOST".into()),
            room: room.into(),
        }
    }

    #[test]
    fn commands_must_be_the_whole_message() {
        assert_eq!(parse_command("yes"), Some(ChatCommand::Yes));
        assert_eq!(parse_command(" YES "), Some(ChatCommand::Yes));
        assert_eq!(parse_command("yes please"), None);
        assert_eq!(parse_command("approve"), None);
        assert_eq!(
            parse_command("approve Living Room"),
            Some(ChatCommand::Approve("Living Room".into()))
        );
        assert!(is_version_command("Version"));
        assert!(!is_version_command("version please"));
    }

    #[test]
    fn unapproved_sender_cannot_admit() {
        let store = DeviceStore::in_memory();
        store.request("A", "k", "Phone", "ana", "1.1.1.1").unwrap();
        store.set_pending_room("A", Some("movie".into()));
        store.mark_announced("A");
        let reply = handle(&store, &look("yes", "movie"), false, 150);
        assert!(reply.is_none());
        assert!(!store.is_approved("A"));
    }

    #[test]
    fn yes_approves_the_single_waiting_device_in_the_room() {
        let store = DeviceStore::in_memory();
        store.request("A", "k", "Phone", "ana", "1.1.1.1").unwrap();
        store.set_pending_room("A", Some("movie".into()));
        store.mark_announced("A");
        let reply = handle(&store, &look("yes", "movie"), true, 150).unwrap();
        assert!(reply.here[0].contains("approved by host"));
        assert!(store.is_approved("A"));
    }

    #[test]
    fn yes_in_another_room_does_nothing() {
        let store = DeviceStore::in_memory();
        store.request("A", "k", "Phone", "ana", "1.1.1.1").unwrap();
        store.set_pending_room("A", Some("movie".into()));
        store.mark_announced("A");
        assert!(handle(&store, &look("yes", "other"), true, 150).is_none());
        assert!(!store.is_approved("A"));
    }

    #[test]
    fn several_waiting_need_approve_name() {
        let store = DeviceStore::in_memory();
        store.request("A", "k", "Phone", "ana", "1.1.1.1").unwrap();
        store.request("B", "k", "TV", "bo", "2.2.2.2").unwrap();
        store.set_pending_room("A", Some("movie".into()));
        store.set_pending_room("B", Some("movie".into()));
        store.mark_announced("A");
        store.mark_announced("B");
        let reply = handle(&store, &look("yes", "movie"), true, 150).unwrap();
        assert!(reply.here[0].contains("Several people are waiting"));
        assert!(!store.is_approved("A") && !store.is_approved("B"));
        let reply = handle(&store, &look("approve ana", "movie"), true, 150).unwrap();
        assert!(reply.here[0].contains("ana approved"));
        assert!(store.is_approved("A"));
    }

    #[test]
    fn duplicate_names_are_disambiguated_by_ip() {
        let store = DeviceStore::in_memory();
        store.request("A", "k", "Phone", "ana", "1.1.1.1").unwrap();
        store.request("B", "k", "Phone", "ana", "2.2.2.2").unwrap();
        store.set_pending_room("A", Some("movie".into()));
        store.set_pending_room("B", Some("movie".into()));
        let pending = handle(&store, &look("pending", "movie"), true, 150).unwrap();
        assert!(pending.here[0].contains("ana (1.1.1.1)"));
        assert!(pending.here[0].contains("ana (2.2.2.2)"));
        let reply = handle(&store, &look("approve ana", "movie"), true, 150).unwrap();
        assert!(reply.here[0].contains("More than one ana is waiting"));
        handle(&store, &look("approve ana (1.1.1.1)", "movie"), true, 150).unwrap();
        assert!(store.is_approved("A"));
        assert!(!store.is_approved("B"));
    }

    #[test]
    fn version_is_answered_for_any_member() {
        let store = DeviceStore::in_memory();
        let reply = handle(&store, &look("version", "movie"), false, 150).unwrap();
        assert!(reply.here[0].starts_with("YarmiplayServerTV "));
        assert!(reply.here[0].contains("Syncplay "));
    }

    #[test]
    fn deny_and_pending_and_no_match() {
        let store = DeviceStore::in_memory();
        store.request("A", "k", "Phone", "ana", "1.1.1.1").unwrap();
        store.set_pending_room("A", Some("movie".into()));
        store.mark_announced("A");
        assert!(handle(&store, &look("approve nobody", "movie"), true, 150).is_none());
        let reply = handle(&store, &look("deny ana", "movie"), true, 150).unwrap();
        assert!(reply.here[0].contains("denied by host"));
        assert!(!store.is_approved("A"));
        assert!(handle(&store, &look("pending", "movie"), true, 150).is_none());
    }

    #[test]
    fn long_names_in_any_alphabet_are_cut_between_letters() {
        let store = DeviceStore::in_memory();
        let name = "a".to_string() + &"\u{05d0}".repeat(200);
        store.request("A", "k", "Phone", &name, "1.1.1.1").unwrap();
        store.set_pending_room("A", Some("movie".into()));
        let reply = handle(&store, &look("pending", "movie"), true, 150).unwrap();
        assert_eq!(reply.here[0].chars().count(), 150);
        assert!(reply.here[0].starts_with("Waiting: a\u{05d0}"));
    }
}
