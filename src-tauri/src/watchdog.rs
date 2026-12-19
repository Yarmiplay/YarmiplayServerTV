//! Runtime stall watchdog. A heartbeat task on the Tokio runtime ticks every
//! second; a dedicated OS thread notices when those ticks stop and logs
//! connection counters. The watchdog never takes listener locks.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Duration;
use tracing::{error, info};

static BEAT: AtomicU64 = AtomicU64::new(0);
static STARTED: AtomicBool = AtomicBool::new(false);

static ACCEPTS: AtomicU64 = AtomicU64::new(0);
static HANDSHAKES: AtomicU64 = AtomicU64::new(0);
static LAST_ACCEPT_MS: AtomicU64 = AtomicU64::new(0);

pub static SNIFF: AtomicU64 = AtomicU64::new(0);
pub static HANDOFF: AtomicU64 = AtomicU64::new(0);
pub static SESSION: AtomicU64 = AtomicU64::new(0);
pub static PROXY: AtomicU64 = AtomicU64::new(0);

/// RAII counter: increments on enter, decrements on drop (including cancel).
pub struct InFlight {
    slot: &'static AtomicU64,
}

impl InFlight {
    pub fn enter(slot: &'static AtomicU64) -> Self {
        slot.fetch_add(1, Ordering::Relaxed);
        Self { slot }
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.slot.fetch_sub(1, Ordering::Relaxed);
    }
}

pub fn note_accept() {
    ACCEPTS.fetch_add(1, Ordering::Relaxed);
    LAST_ACCEPT_MS.store(now_ms(), Ordering::Relaxed);
}

pub fn note_handshake() {
    HANDSHAKES.fetch_add(1, Ordering::Relaxed);
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn thread_list() -> String {
    #[cfg(target_os = "linux")]
    {
        let mut rows = Vec::new();
        if let Ok(entries) = std::fs::read_dir("/proc/self/task") {
            for entry in entries.flatten() {
                let comm = std::fs::read_to_string(entry.path().join("comm"))
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let state = std::fs::read_to_string(entry.path().join("stat"))
                    .ok()
                    .and_then(|s| {
                        s.rsplit(')')
                            .next()
                            .and_then(|rest| rest.split_whitespace().next())
                            .map(str::to_string)
                    })
                    .unwrap_or_else(|| "?".into());
                rows.push(format!("{comm}={state}"));
            }
        }
        rows.sort();
        rows.join(",")
    }
    #[cfg(not(target_os = "linux"))]
    {
        "thread names are listed on Linux only".into()
    }
}

fn log_stall(stalled_secs: u64) {
    let last = LAST_ACCEPT_MS.load(Ordering::Relaxed);
    let last_accept_ms = if last == 0 {
        0
    } else {
        now_ms().saturating_sub(last)
    };
    error!(
        stalled_secs,
        accepts = ACCEPTS.load(Ordering::Relaxed),
        handshakes = HANDSHAKES.load(Ordering::Relaxed),
        last_accept_ms,
        sniffing = SNIFF.load(Ordering::Relaxed),
        http_handoff = HANDOFF.load(Ordering::Relaxed),
        syncplay_sessions = SESSION.load(Ordering::Relaxed),
        proxying = PROXY.load(Ordering::Relaxed),
        threads = %thread_list(),
        "async runtime heartbeat stalled"
    );
}

/// Start the heartbeat task and the OS watchdog thread. Safe to call twice.
pub fn start() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tick.tick().await;
            BEAT.fetch_add(1, Ordering::Relaxed);
        }
    });
    let _ = std::thread::Builder::new()
        .name("yarmiplay-watch".into())
        .spawn(|| {
            let mut last = BEAT.load(Ordering::Relaxed);
            let mut quiet = 0u32;
            let mut stalled = false;
            loop {
                std::thread::sleep(Duration::from_secs(2));
                let now = BEAT.load(Ordering::Relaxed);
                if now == last {
                    quiet = quiet.saturating_add(1);
                    if quiet >= 3 && (!stalled || quiet.is_multiple_of(15)) {
                        log_stall(u64::from(quiet) * 2);
                        stalled = true;
                    }
                } else {
                    if stalled {
                        info!("runtime heartbeat resumed");
                    }
                    quiet = 0;
                    stalled = false;
                    last = now;
                }
            }
        });
}

/// Test helper: current heartbeat count.
pub fn beat() -> u64 {
    BEAT.load(Ordering::Relaxed)
}

static _KEEP: OnceLock<()> = OnceLock::new();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_flight_decrements_on_drop() {
        assert_eq!(SNIFF.load(Ordering::Relaxed), 0);
        {
            let _g = InFlight::enter(&SNIFF);
            assert_eq!(SNIFF.load(Ordering::Relaxed), 1);
        }
        assert_eq!(SNIFF.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn accept_and_handshake_counters_move() {
        let before = ACCEPTS.load(Ordering::Relaxed);
        note_accept();
        note_handshake();
        assert_eq!(ACCEPTS.load(Ordering::Relaxed), before + 1);
        assert!(LAST_ACCEPT_MS.load(Ordering::Relaxed) > 0);
    }
}
