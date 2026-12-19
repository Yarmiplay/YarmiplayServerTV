//! In-memory log buffer for the Logs screen. Every line passes through a
//! redactor that blanks registered secrets, so a token can never reach the UI
//! or the log file even if some library prints a URL containing it.

use parking_lot::{Mutex, RwLock};
use serde::Serialize;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::Context;
use tracing_subscriber::Layer;

const MAX_LINES: usize = 2000;
const MAX_LOG_BYTES: u64 = 1024 * 1024;
const ROTATED: usize = 2;
const LOG_NAME: &str = "yarmiplayservertv.log";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    pub seq: u64,
    /// Unix milliseconds.
    pub time: i64,
    pub level: &'static str,
    pub target: String,
    pub message: String,
}

type Sink = Box<dyn Fn(&LogLine) + Send + Sync>;

struct Buffer {
    lines: VecDeque<LogLine>,
    seq: u64,
}

static BUFFER: Mutex<Buffer> = Mutex::new(Buffer {
    lines: VecDeque::new(),
    seq: 0,
});
static SECRETS: RwLock<Vec<String>> = RwLock::new(Vec::new());
static SINK: OnceLock<Sink> = OnceLock::new();
static FILE: Mutex<Option<LogFile>> = Mutex::new(None);

struct LogFile {
    dir: PathBuf,
    file: File,
    bytes: u64,
}

/// Blank this value wherever it appears in future log lines.
pub fn register_secret(value: &str) {
    let value = value.trim();
    if value.len() < 4 {
        return;
    }
    let mut secrets = SECRETS.write();
    if !secrets.iter().any(|s| s == value) {
        secrets.push(value.to_string());
    }
}

pub fn redact(text: &str) -> String {
    let secrets = SECRETS.read();
    let mut out = text.to_string();
    for s in secrets.iter() {
        if out.contains(s.as_str()) {
            out = out.replace(s.as_str(), "<redacted>");
        }
    }
    out
}

/// Called for every new line (used to push lines to the UI).
pub fn set_sink(sink: Sink) {
    let _ = SINK.set(sink);
}

pub fn snapshot() -> Vec<LogLine> {
    BUFFER.lock().lines.iter().cloned().collect()
}

pub fn clear() {
    BUFFER.lock().lines.clear();
}

pub struct BufferLayer;

#[derive(Default)]
struct Fields {
    message: String,
    extra: String,
}

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.message, "{value:?}");
        } else {
            let _ = write!(self.extra, " {}={value:?}", field.name());
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message.push_str(value);
        } else {
            let _ = write!(self.extra, " {}={value}", field.name());
        }
    }
}

impl<S: Subscriber> Layer<S> for BufferLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let target = meta.target();
        if !target.starts_with("yarmiplayservertv") && *meta.level() > Level::WARN {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let message = redact(&format!("{}{}", fields.message, fields.extra));
        let level = match *meta.level() {
            Level::ERROR => "error",
            Level::WARN => "warn",
            Level::INFO => "info",
            Level::DEBUG => "debug",
            Level::TRACE => "trace",
        };
        let short_target = target
            .strip_prefix("yarmiplayservertv_lib::")
            .unwrap_or(target)
            .to_string();
        let line = {
            let mut buf = BUFFER.lock();
            buf.seq += 1;
            let line = LogLine {
                seq: buf.seq,
                time: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0),
                level,
                target: short_target,
                message,
            };
            buf.lines.push_back(line.clone());
            while buf.lines.len() > MAX_LINES {
                buf.lines.pop_front();
            }
            line
        };
        write_file_line(&line);
        if let Some(sink) = SINK.get() {
            thread_local!(static IN_SINK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
            if !IN_SINK.with(|f| f.replace(true)) {
                sink(&line);
                IN_SINK.with(|f| f.set(false));
            }
        }
    }
}

/// A `MakeWriter` for the stderr/file fmt layer that redacts secrets.
pub struct RedactingWriter<W: std::io::Write>(pub W);

impl<W: std::io::Write> std::io::Write for RedactingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let text = String::from_utf8_lossy(buf);
        self.0.write_all(redact(&text).as_bytes())?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

pub fn init() {
    use tracing_subscriber::prelude::*;
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,yarmiplayservertv_lib=debug"));
    let fmt = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(|| RedactingWriter(std::io::stderr()));
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(fmt)
        .with(BufferLayer)
        .try_init();
}

/// Open `logs/yarmiplayservertv.log` under the data folder. Call after paths exist.
pub fn open_files(logs_dir: &Path) {
    if let Err(e) = std::fs::create_dir_all(logs_dir) {
        tracing::warn!(error = %e, "could not create the log folder");
        return;
    }
    match open_base(logs_dir) {
        Ok(file) => {
            let bytes = file.metadata().map(|m| m.len()).unwrap_or(0);
            *FILE.lock() = Some(LogFile {
                dir: logs_dir.to_path_buf(),
                file,
                bytes,
            });
        }
        Err(e) => tracing::warn!(error = %e, "could not open the log file"),
    }
}

fn open_base(dir: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(LOG_NAME))
}

fn rotated_path(dir: &Path, n: usize) -> PathBuf {
    dir.join(format!("{LOG_NAME}.{n}"))
}

fn placeholder_path(dir: &Path) -> PathBuf {
    dir.join(format!(".{LOG_NAME}.rotating"))
}

fn rotate(state: &mut LogFile) -> std::io::Result<()> {
    state.file.flush()?;
    let placeholder = placeholder_path(&state.dir);
    // Windows cannot rename an open file: swap in a placeholder handle first.
    let fresh_placeholder = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&placeholder)?;
    let old = std::mem::replace(&mut state.file, fresh_placeholder);
    drop(old);
    let oldest = rotated_path(&state.dir, ROTATED);
    let _ = std::fs::remove_file(&oldest);
    for n in (1..ROTATED).rev() {
        let from = rotated_path(&state.dir, n);
        let to = rotated_path(&state.dir, n + 1);
        let _ = std::fs::rename(&from, &to);
    }
    let base = state.dir.join(LOG_NAME);
    let _ = std::fs::rename(&base, rotated_path(&state.dir, 1));
    state.file = open_base(&state.dir)?;
    state.bytes = 0;
    let _ = std::fs::remove_file(&placeholder);
    Ok(())
}

fn write_file_line(line: &LogLine) {
    let Some(mut guard) = FILE.try_lock() else {
        return;
    };
    let Some(state) = guard.as_mut() else {
        return;
    };
    if state.bytes >= MAX_LOG_BYTES && rotate(state).is_err() {
        return;
    }
    let text = format!(
        "{} {} {} {}\n",
        line.time, line.level, line.target, line.message
    );
    if state.file.write_all(text.as_bytes()).is_ok() {
        state.bytes += text.len() as u64;
        let _ = state.file.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_registered_secrets() {
        register_secret("super-secret-token-123");
        assert_eq!(
            redact("GET /update?token=super-secret-token-123&x=1"),
            "GET /update?token=<redacted>&x=1"
        );
        register_secret("ab");
        assert_eq!(redact("ab"), "ab", "very short values are ignored");
    }

    #[test]
    fn log_file_rotates_at_one_mib_and_redacts() {
        let dir = tempfile::tempdir().unwrap();
        open_files(dir.path());
        register_secret("file-secret-token-xyz");
        let line = LogLine {
            seq: 1,
            time: 1,
            level: "info",
            target: "test".into(),
            message: redact("token=file-secret-token-xyz"),
        };
        write_file_line(&line);
        let base = dir.path().join(LOG_NAME);
        let text = std::fs::read_to_string(&base).unwrap();
        assert!(text.contains("<redacted>"));
        assert!(!text.contains("file-secret-token-xyz"));

        // Fill past 1 MiB so the next line rotates.
        {
            let mut guard = FILE.lock();
            let state = guard.as_mut().unwrap();
            let pad = vec![b'x'; MAX_LOG_BYTES as usize];
            state.file.write_all(&pad).unwrap();
            state.bytes = MAX_LOG_BYTES;
        }
        write_file_line(&LogLine {
            seq: 2,
            time: 2,
            level: "info",
            target: "test".into(),
            message: "after-rotate".into(),
        });
        assert!(dir.path().join(format!("{LOG_NAME}.1")).exists());
        let fresh = std::fs::read_to_string(&base).unwrap();
        assert!(fresh.contains("after-rotate"));
        *FILE.lock() = None;
    }
}
