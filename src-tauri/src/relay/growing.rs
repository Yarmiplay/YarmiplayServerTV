//! Growing / live files on the relay: serve media that is still being written
//! (active recordings or live transcodes). Bytes are flushed to disk before
//! the published length moves, and readers wait for new bytes.

use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use serde::Serialize;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

const TS: usize = 188;
const PTS_MOD: u64 = 1 << 33;

/// Metadata advertised on a growing relay file.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GrowingMedia {
    pub growing: bool,
    pub live: bool,
    pub content_type: String,
    pub length: u64,
}

/// One indexed segment: serializes as `[offset, length, durationSeconds]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub offset: u64,
    pub length: u64,
    pub duration_seconds: f64,
}

impl Serialize for Segment {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeTuple;
        let mut t = serializer.serialize_tuple(3)?;
        t.serialize_element(&self.offset)?;
        t.serialize_element(&self.length)?;
        let ms = (self.duration_seconds * 1000.0).round() / 1000.0;
        t.serialize_element(&ms)?;
        t.end()
    }
}

/// A local byte source the relay can serve without a remote seeder.
pub trait LocalSource: Send + Sync {
    fn read(&self, offset: u64, max: u64) -> BoxFuture<'static, Option<Vec<u8>>>;
    fn have_bytes(&self) -> u64;
    fn media(&self) -> Option<GrowingMedia> {
        None
    }
    fn segments(&self, from: usize) -> Option<(GrowingMedia, Vec<Segment>)> {
        let _ = from;
        None
    }
}

struct Index {
    segments: Vec<Segment>,
    open_offset: u64,
    open_pts: Option<u64>,
    last_pts: Option<u64>,
    pts_shift: u64,
    audio_only: bool,
    video_pid: Option<u16>,
    finished: bool,
}

struct State {
    file: File,
    length: u64,
    live: bool,
    content_type: String,
    index: Index,
}

/// A file that grows as a writer appends MPEG-TS packets.
pub struct GrowingFile {
    path: PathBuf,
    state: Mutex<State>,
    notify: Notify,
}

/// Appends whole MPEG-TS packets. Dropping the writer finishes the file.
pub struct GrowingWriter {
    inner: Arc<GrowingFile>,
    pending: Vec<u8>,
}

impl GrowingFile {
    pub fn create(
        path: impl AsRef<Path>,
        live: bool,
        content_type: impl Into<String>,
    ) -> Result<(Arc<Self>, GrowingWriter), String> {
        Self::create_inner(path.as_ref(), live, content_type.into(), false)
    }

    pub fn create_audio(
        path: impl AsRef<Path>,
        content_type: impl Into<String>,
    ) -> Result<(Arc<Self>, GrowingWriter), String> {
        Self::create_inner(path.as_ref(), false, content_type.into(), true)
    }

    fn create_inner(
        path: &Path,
        live: bool,
        content_type: String,
        audio_only: bool,
    ) -> Result<(Arc<Self>, GrowingWriter), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .read(true)
            .truncate(true)
            .open(path)
            .map_err(|e| e.to_string())?;
        let inner = Arc::new(Self {
            path: path.to_path_buf(),
            state: Mutex::new(State {
                file,
                length: 0,
                live,
                content_type,
                index: Index {
                    segments: Vec::new(),
                    open_offset: 0,
                    open_pts: None,
                    last_pts: None,
                    pts_shift: 0,
                    audio_only,
                    video_pid: None,
                    finished: false,
                },
            }),
            notify: Notify::new(),
        });
        let writer = GrowingWriter {
            inner: inner.clone(),
            pending: Vec::new(),
        };
        Ok((inner, writer))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn have_bytes(&self) -> u64 {
        self.state.lock().length
    }

    pub fn media(&self) -> GrowingMedia {
        let st = self.state.lock();
        GrowingMedia {
            growing: !st.index.finished,
            live: st.live,
            content_type: st.content_type.clone(),
            length: st.length,
        }
    }

    pub fn segment_count(&self) -> usize {
        self.state.lock().index.segments.len()
    }

    pub fn seconds(&self) -> f64 {
        self.state
            .lock()
            .index
            .segments
            .iter()
            .map(|s| s.duration_seconds)
            .sum()
    }

    pub fn segments_from(&self, from: usize) -> (GrowingMedia, Vec<Segment>) {
        let st = self.state.lock();
        let media = GrowingMedia {
            growing: !st.index.finished,
            live: st.live,
            content_type: st.content_type.clone(),
            length: st.length,
        };
        let segs = st.index.segments.get(from..).unwrap_or(&[]).to_vec();
        (media, segs)
    }

    pub async fn wait_for_segments(&self, n: usize, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if self.segment_count() >= n || !self.media().growing {
                return self.segment_count() >= n;
            }
            let notified = self.notify.notified();
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return self.segment_count() >= n;
            }
        }
    }

    pub async fn wait_for_bytes(&self, offset: u64, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if self.have_bytes() > offset || !self.media().growing {
                return self.have_bytes() > offset;
            }
            let notified = self.notify.notified();
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return self.have_bytes() > offset;
            }
        }
    }

    fn read_at(&self, offset: u64, max: u64) -> Option<Vec<u8>> {
        let mut st = self.state.lock();
        if offset >= st.length {
            return Some(Vec::new());
        }
        let n = max.min(st.length - offset) as usize;
        let mut buf = vec![0u8; n];
        st.file.seek(SeekFrom::Start(offset)).ok()?;
        st.file.read_exact(&mut buf).ok()?;
        Some(buf)
    }

    fn finish_open_segment(index: &mut Index, end: u64, end_pts: Option<u64>) {
        if end <= index.open_offset {
            return;
        }
        let duration = match (index.open_pts, end_pts.or(index.last_pts)) {
            (Some(a), Some(b)) if b >= a => (b - a) as f64 / 90_000.0,
            _ => 0.0,
        };
        index.segments.push(Segment {
            offset: index.open_offset,
            length: end - index.open_offset,
            duration_seconds: duration,
        });
        index.open_offset = end;
        index.open_pts = end_pts.or(index.last_pts);
    }
}

/// GrowingFile is registered as `Arc<GrowingFile>` which implements LocalSource
/// via a wrapper so `read` can clone the Arc.
pub struct GrowingSource(pub Arc<GrowingFile>);

impl LocalSource for GrowingSource {
    fn read(&self, offset: u64, max: u64) -> BoxFuture<'static, Option<Vec<u8>>> {
        let file = self.0.clone();
        Box::pin(async move {
            if offset >= file.have_bytes() && file.media().growing {
                file.wait_for_bytes(offset, Duration::from_secs(60)).await;
            }
            file.read_at(offset, max)
        })
    }
    fn have_bytes(&self) -> u64 {
        self.0.have_bytes()
    }
    fn media(&self) -> Option<GrowingMedia> {
        Some(self.0.media())
    }
    fn segments(&self, from: usize) -> Option<(GrowingMedia, Vec<Segment>)> {
        Some(self.0.segments_from(from))
    }
}

impl GrowingWriter {
    /// Append `data`. Incomplete trailing packets stay buffered until the next write.
    pub fn write(&mut self, data: &[u8]) -> Result<(), String> {
        self.pending.extend_from_slice(data);
        let whole = self.pending.len() / TS * TS;
        if whole == 0 {
            return Ok(());
        }
        let packets: Vec<u8> = self.pending.drain(..whole).collect();
        self.inner.append_packets(&packets)
    }

    /// Capture restarted: close the open segment and restamp later PTS values.
    pub fn discontinuity(&mut self) {
        let mut st = self.inner.state.lock();
        let end = st.length;
        let last_pts = st.index.last_pts;
        GrowingFile::finish_open_segment(&mut st.index, end, last_pts);
        st.index.pts_shift = last_pts.unwrap_or(0);
        st.index.last_pts = None;
        st.index.open_pts = None;
        drop(st);
        self.inner.notify.notify_waiters();
    }

    pub fn finish(&mut self, end_pts: Option<u64>) {
        let mut st = self.inner.state.lock();
        let end = st.length;
        let pts = end_pts.or(st.index.last_pts);
        GrowingFile::finish_open_segment(&mut st.index, end, pts);
        st.index.finished = true;
        let _ = st.file.flush();
        drop(st);
        self.inner.notify.notify_waiters();
    }
}

impl Drop for GrowingWriter {
    fn drop(&mut self) {
        if !self.inner.state.lock().index.finished {
            self.finish(None);
        }
    }
}

impl GrowingFile {
    fn append_packets(&self, packets: &[u8]) -> Result<(), String> {
        let mut st = self.state.lock();
        let start = st.length;
        st.file
            .seek(SeekFrom::Start(start))
            .map_err(|e| e.to_string())?;
        st.file.write_all(packets).map_err(|e| e.to_string())?;
        st.file.flush().map_err(|e| e.to_string())?;
        st.file.sync_all().map_err(|e| e.to_string())?;
        st.length += packets.len() as u64;
        let length = st.length;
        index_packets(&mut st.index, packets, start, length);
        drop(st);
        self.notify.notify_waiters();
        Ok(())
    }
}

fn pid_of(pkt: &[u8]) -> u16 {
    (((pkt[1] as u16) & 0x1f) << 8) | pkt[2] as u16
}

fn payload(pkt: &[u8]) -> Option<&[u8]> {
    let afc = (pkt[3] >> 4) & 0x3;
    if afc == 0 || afc == 2 {
        return None;
    }
    let mut i = 4;
    if afc == 3 {
        let len = pkt[4] as usize;
        i = 5 + len;
    }
    (i < pkt.len()).then_some(&pkt[i..])
}

fn random_access(pkt: &[u8]) -> bool {
    let afc = (pkt[3] >> 4) & 0x3;
    if afc == 2 || afc == 3 {
        pkt.get(5).is_some_and(|b| b & 0x40 != 0)
    } else {
        false
    }
}

fn pes_pts(payload: &[u8]) -> Option<u64> {
    if payload.len() < 14 || payload[0] != 0 || payload[1] != 0 || payload[2] != 1 {
        return None;
    }
    let flags = payload[7];
    if flags & 0x80 == 0 {
        return None;
    }
    let b = &payload[9..14];
    Some(
        (((b[0] as u64) >> 1) & 0x07) << 30
            | (b[1] as u64) << 22
            | ((b[2] as u64) >> 1) << 15
            | (b[3] as u64) << 7
            | ((b[4] as u64) >> 1),
    )
}

fn unwrap_pts(index: &mut Index, pts: u64) -> u64 {
    let mut pts = pts.wrapping_add(index.pts_shift) % PTS_MOD;
    if let Some(last) = index.last_pts {
        if pts + (PTS_MOD / 2) < last {
            // wrap
            pts += PTS_MOD;
        }
    }
    pts
}

fn index_packets(index: &mut Index, packets: &[u8], start: u64, end: u64) {
    for (i, pkt) in packets.chunks_exact(TS).enumerate() {
        if pkt[0] != 0x47 {
            continue;
        }
        let offset = start + (i * TS) as u64;
        let pid = pid_of(pkt);
        if index.video_pid.is_none() && !index.audio_only {
            // PAT is PID 0; first non-PAT/PMT payload PID is treated as video
            // until a later build inspects PMT. Keyframes still use RAI.
            if pid != 0 && pid != 0x1fff {
                index.video_pid = Some(pid);
            }
        }
        let pusi = pkt[1] & 0x40 != 0;
        if pusi {
            if let Some(pl) = payload(pkt) {
                if let Some(pts) = pes_pts(pl) {
                    let pts = unwrap_pts(index, pts);
                    index.last_pts = Some(pts);
                    if index.open_pts.is_none() {
                        index.open_pts = Some(pts);
                    }
                }
            }
        }
        let key = if index.audio_only {
            pusi
        } else {
            random_access(pkt) || (pusi && index.video_pid == Some(pid) && random_access(pkt))
        };
        if key && offset > index.open_offset {
            GrowingFile::finish_open_segment(index, offset, index.last_pts);
        }
    }
    let _ = end;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(pid: u16, pusi: bool, rai: bool, pts: Option<u64>) -> [u8; TS] {
        let mut p = [0xffu8; TS];
        p[0] = 0x47;
        p[1] = ((pid >> 8) as u8) & 0x1f;
        if pusi {
            p[1] |= 0x40;
        }
        p[2] = pid as u8;
        p[3] = 0x30; // adaptation + payload
        p[4] = 7;
        p[5] = if rai { 0x40 } else { 0 };
        p[6] = 0;
        p[7] = 0;
        p[8] = 0;
        p[9] = 0;
        p[10] = 0;
        p[11] = 0;
        if let Some(pts) = pts {
            let i = 12;
            p[i] = 0;
            p[i + 1] = 0;
            p[i + 2] = 1;
            p[i + 3] = 0xe0;
            p[i + 4] = 0;
            p[i + 5] = 0;
            p[i + 6] = 0x80;
            p[i + 7] = 0x80;
            p[i + 8] = 5;
            p[i + 9] = 0x21 | ((((pts >> 30) as u8) & 0x07) << 1);
            p[i + 10] = (pts >> 22) as u8;
            p[i + 11] = 0x01 | (((pts >> 15) as u8) << 1);
            p[i + 12] = (pts >> 7) as u8;
            p[i + 13] = 0x01 | ((pts as u8) << 1);
        }
        p
    }

    #[test]
    fn writer_publishes_length_after_flush_and_indexes_keyframes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("live.ts");
        let (file, mut writer) = GrowingFile::create(&path, true, "video/mp2t").unwrap();
        assert_eq!(file.path(), path.as_path());
        writer.write(&packet(0x100, true, true, Some(0))).unwrap();
        assert_eq!(file.have_bytes(), TS as u64);
        writer
            .write(&packet(0x100, true, false, Some(90_000)))
            .unwrap();
        writer
            .write(&packet(0x100, true, true, Some(180_000)))
            .unwrap();
        assert!(file.segment_count() >= 1);
        let (media, segs) = file.segments_from(0);
        assert!(media.growing && media.live);
        assert_eq!(media.length, 3 * TS as u64);
        assert!(!segs.is_empty());
        writer.finish(Some(270_000));
        assert!(!file.media().growing);
    }

    #[test]
    fn incomplete_packets_are_held_until_complete() {
        let dir = tempfile::tempdir().unwrap();
        let (file, mut writer) = GrowingFile::create(dir.path().join("a.ts"), false, "video/mp2t").unwrap();
        writer.write(&[0x47, 0x00]).unwrap();
        assert_eq!(file.have_bytes(), 0);
        let mut rest = packet(0x100, true, true, Some(0)).to_vec();
        rest.drain(..2);
        writer.write(&rest).unwrap();
        assert_eq!(file.have_bytes(), TS as u64);
    }

    #[test]
    fn segment_serializes_as_tuple() {
        let s = Segment {
            offset: 0,
            length: 188,
            duration_seconds: 1.2345,
        };
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v, serde_json::json!([0, 188, 1.235]));
    }

    #[tokio::test]
    async fn reader_waits_for_bytes_then_reads() {
        let dir = tempfile::tempdir().unwrap();
        let (file, mut writer) = GrowingFile::create(dir.path().join("w.ts"), true, "video/mp2t").unwrap();
        let src = GrowingSource(file.clone());
        let reader = tokio::spawn(async move { src.read(0, 188).await });
        tokio::time::sleep(Duration::from_millis(20)).await;
        writer.write(&packet(0x100, true, true, Some(0))).unwrap();
        let bytes = reader.await.unwrap().unwrap();
        assert_eq!(bytes.len(), TS);
    }
}
