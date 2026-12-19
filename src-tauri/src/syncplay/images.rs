//! Opaque HMAC poster/image proxy cache. Ids are the first 32 hex chars of
//! HMAC-SHA256(key, url). The public default allowlist is empty, so a stock
//! server fetches nothing.

use hmac::{Hmac, Mac};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex as AsyncMutex;

type HmacSha256 = Hmac<Sha256>;

const MAX_FILES: usize = 2000;
const MAX_BYTES: u64 = 256 * 1024 * 1024;
const MAX_BODY: usize = 2 * 1024 * 1024;
const FETCH_TIMEOUT: Duration = Duration::from_secs(8);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    Art,
    Preview,
}

impl ImageKind {
    fn ttl_secs(self) -> u64 {
        match self {
            Self::Art => 7 * 24 * 3600,
            Self::Preview => 3 * 60,
        }
    }

    fn cache_control(self) -> &'static str {
        match self {
            Self::Art => "public, max-age=86400",
            Self::Preview => "public, max-age=60",
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Art => "art",
            Self::Preview => "preview",
        }
    }

    fn parse(s: &str) -> Self {
        if s == "preview" {
            Self::Preview
        } else {
            Self::Art
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct IndexEntry {
    url: String,
    lib: String,
    kind: String,
    content_type: String,
    fetched: u64,
    bytes: u64,
}

pub struct CachedImage {
    pub bytes: Vec<u8>,
    pub content_type: String,
    pub cache_control: &'static str,
}

struct Inner {
    dir: PathBuf,
    key: [u8; 32],
    allowed: HashSet<String>,
    index: HashMap<String, IndexEntry>,
    inflight: HashMap<String, Arc<AsyncMutex<()>>>,
}

#[derive(Clone)]
pub struct ImageCache {
    inner: Arc<Mutex<Inner>>,
    http: reqwest::Client,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn load_or_create_key(dir: &Path) -> [u8; 32] {
    let path = dir.join("key");
    if let Ok(bytes) = std::fs::read(&path) {
        if bytes.len() == 32 {
            let mut key = [0u8; 32];
            key.copy_from_slice(&bytes);
            return key;
        }
    }
    let key: [u8; 32] = rand::random();
    let _ = std::fs::create_dir_all(dir);
    let _ = crate::paths::write_atomic(&path, &key);
    key
}

fn hmac_id(key: &[u8; 32], url: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC key");
    mac.update(url.as_bytes());
    hex::encode(mac.finalize().into_bytes())[..32].to_string()
}

/// https only, no userinfo, port absent or 443, host exact match.
pub fn url_allowed(url: &str, allowed: &HashSet<String>) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    if parsed.port().is_some_and(|p| p != 443) {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    allowed.iter().any(|h| h.eq_ignore_ascii_case(host))
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

impl ImageCache {
    pub fn new(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        let key = load_or_create_key(&dir);
        let mut index = HashMap::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                let Some(id) = name.strip_suffix(".json") else {
                    continue;
                };
                if !valid_id(id) {
                    continue;
                }
                if let Ok(raw) = std::fs::read(entry.path()) {
                    if let Ok(meta) = serde_json::from_slice::<IndexEntry>(&raw) {
                        index.insert(id.to_ascii_lowercase(), meta);
                    }
                }
            }
        }
        let http = crate::net::client_builder()
            .user_agent(concat!("YarmiplayServerTV/", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(FETCH_TIMEOUT)
            .build()
            .unwrap_or_default();
        Self {
            inner: Arc::new(Mutex::new(Inner {
                dir,
                key,
                allowed: HashSet::new(),
                index,
                inflight: HashMap::new(),
            })),
            http,
        }
    }

    pub fn set_allowed_hosts(&self, hosts: impl IntoIterator<Item = String>) {
        self.inner.lock().allowed = hosts
            .into_iter()
            .map(|h| h.to_ascii_lowercase())
            .collect();
    }

    pub fn allowed_hosts(&self) -> Vec<String> {
        self.inner.lock().allowed.iter().cloned().collect()
    }

    /// Register `url` for `lib` and return the same-host path, or None if the URL is not allowed.
    pub fn register(&self, lib: &str, url: &str, kind: ImageKind) -> Option<String> {
        let mut inner = self.inner.lock();
        if !url_allowed(url, &inner.allowed) {
            return None;
        }
        let id = hmac_id(&inner.key, url);
        inner.index.entry(id.clone()).or_insert_with(|| IndexEntry {
            url: url.to_string(),
            lib: lib.to_string(),
            kind: kind.as_str().into(),
            content_type: String::new(),
            fetched: 0,
            bytes: 0,
        });
        let meta = inner.index.get(&id).cloned();
        let dir = inner.dir.clone();
        drop(inner);
        if let Some(meta) = meta {
            let _ = write_meta(&dir, &id, &meta);
        }
        Some(format!("/yarmiplay/libraries/{lib}/images/{id}"))
    }

    pub async fn serve(&self, lib: &str, id: &str) -> Option<CachedImage> {
        if !valid_id(id) {
            return None;
        }
        let id = id.to_ascii_lowercase();
        let (meta, dir, lock) = {
            let mut inner = self.inner.lock();
            let meta = inner.index.get(&id)?.clone();
            if meta.lib != lib {
                return None;
            }
            let lock = inner
                .inflight
                .entry(id.clone())
                .or_insert_with(|| Arc::new(AsyncMutex::new(())))
                .clone();
            (meta, inner.dir.clone(), lock)
        };
        let _guard = lock.lock().await;
        let kind = ImageKind::parse(&meta.kind);
        let bin = dir.join(format!("{id}.bin"));
        let fresh = meta.bytes > 0
            && meta.fetched > 0
            && now_secs().saturating_sub(meta.fetched) < kind.ttl_secs()
            && bin.exists();
        if fresh {
            if let Ok(bytes) = std::fs::read(&bin) {
                return Some(CachedImage {
                    bytes,
                    content_type: content_type(&meta.content_type),
                    cache_control: kind.cache_control(),
                });
            }
        }
        self.fetch_and_store(lib, &id, &meta).await
    }

    async fn fetch_and_store(&self, lib: &str, id: &str, meta: &IndexEntry) -> Option<CachedImage> {
        let allowed = self.inner.lock().allowed.clone();
        if !url_allowed(&meta.url, &allowed) {
            return None;
        }
        let mut url = meta.url.clone();
        let mut hops = 0;
        let response = loop {
            let resp = self.http.get(&url).send().await.ok()?;
            if resp.status().is_redirection() {
                hops += 1;
                if hops > 1 {
                    return None;
                }
                let loc = resp.headers().get(reqwest::header::LOCATION)?.to_str().ok()?;
                let next = reqwest::Url::parse(&url).ok()?.join(loc).ok()?;
                if !url_allowed(next.as_str(), &allowed) {
                    return None;
                }
                url = next.to_string();
                continue;
            }
            break resp;
        };
        if !response.status().is_success() {
            return None;
        }
        let ctype = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        if !ctype.to_ascii_lowercase().starts_with("image/") {
            return None;
        }
        let bytes = response.bytes().await.ok()?.to_vec();
        if bytes.is_empty() || bytes.len() > MAX_BODY {
            return None;
        }
        let dir = self.inner.lock().dir.clone();
        let bin = dir.join(format!("{id}.bin"));
        let _ = std::fs::write(&bin, &bytes);
        let mut stored = meta.clone();
        stored.content_type = ctype.clone();
        stored.fetched = now_secs();
        stored.bytes = bytes.len() as u64;
        stored.lib = lib.to_string();
        {
            let mut inner = self.inner.lock();
            inner.index.insert(id.to_string(), stored.clone());
        }
        let _ = write_meta(&dir, id, &stored);
        self.evict();
        Some(CachedImage {
            bytes,
            content_type: content_type(&ctype),
            cache_control: ImageKind::parse(&meta.kind).cache_control(),
        })
    }

    fn evict(&self) {
        let mut inner = self.inner.lock();
        loop {
            let files = inner.index.values().filter(|e| e.bytes > 0).count();
            let bytes: u64 = inner.index.values().map(|e| e.bytes).sum();
            if files <= MAX_FILES && bytes <= MAX_BYTES {
                break;
            }
            let Some(oldest) = inner
                .index
                .iter()
                .filter(|(_, e)| e.bytes > 0)
                .min_by_key(|(_, e)| e.fetched)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            let _ = std::fs::remove_file(inner.dir.join(format!("{oldest}.bin")));
            let dir = inner.dir.clone();
            if let Some(entry) = inner.index.get_mut(&oldest) {
                entry.bytes = 0;
                entry.fetched = 0;
                let snapshot = entry.clone();
                let _ = write_meta(&dir, &oldest, &snapshot);
            }
        }
    }

    /// Test helper: insert a cached file without fetching.
    #[cfg(test)]
    pub fn seed_for_test(&self, lib: &str, url: &str, bytes: &[u8], fetched: u64) -> String {
        let mut inner = self.inner.lock();
        inner.allowed.insert("cdn.example.test".into());
        let id = hmac_id(&inner.key, url);
        let meta = IndexEntry {
            url: url.into(),
            lib: lib.into(),
            kind: "art".into(),
            content_type: "image/jpeg".into(),
            fetched,
            bytes: bytes.len() as u64,
        };
        let _ = std::fs::write(inner.dir.join(format!("{id}.bin")), bytes);
        let _ = write_meta(&inner.dir, &id, &meta);
        inner.index.insert(id.clone(), meta);
        id
    }

    #[cfg(test)]
    pub fn index_bytes(&self, id: &str) -> Option<u64> {
        self.inner.lock().index.get(id).map(|e| e.bytes)
    }

    #[cfg(test)]
    pub fn force_evict(&self) {
        self.evict();
    }
}

fn write_meta(dir: &Path, id: &str, meta: &IndexEntry) -> Result<(), String> {
    let json = serde_json::to_vec(meta).map_err(|e| e.to_string())?;
    crate::paths::write_atomic(&dir.join(format!("{id}.json")), &json)
}

fn content_type(stored: &str) -> String {
    if stored.to_ascii_lowercase().starts_with("image/") {
        stored.to_string()
    } else {
        "image/jpeg".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_is_https_and_exact_host() {
        let mut allowed = HashSet::new();
        allowed.insert("cdn.example.test".into());
        assert!(url_allowed("https://cdn.example.test/a.jpg", &allowed));
        assert!(!url_allowed("http://cdn.example.test/a.jpg", &allowed));
        assert!(!url_allowed("https://evil.example.test/a.jpg", &allowed));
        assert!(!url_allowed("https://user@cdn.example.test/a.jpg", &allowed));
        assert!(!url_allowed("https://cdn.example.test:8443/a.jpg", &allowed));
        assert!(!url_allowed("https://cdn.example.test/a.jpg", &HashSet::new()));
    }

    #[test]
    fn register_returns_none_when_allowlist_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ImageCache::new(dir.path().to_path_buf());
        assert!(cache
            .register("lib", "https://cdn.example.test/a.jpg", ImageKind::Art)
            .is_none());
    }

    #[test]
    fn eviction_keeps_index_so_the_id_can_be_refetched() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ImageCache::new(dir.path().to_path_buf());
        let mut ids = Vec::new();
        for i in 0..3 {
            ids.push(cache.seed_for_test(
                "lib",
                &format!("https://cdn.example.test/{i}.jpg"),
                &[1, 2, 3, 4],
                i as u64 + 1,
            ));
        }
        // Force the file-count cap by pretending we already have too many:
        // drop MAX_FILES by evicting after stuffing bytes over the cap via
        // rewriting one entry's size is hard; instead evict until empty of bins
        // by calling evict after setting bytes high.
        {
            let mut inner = cache.inner.lock();
            for e in inner.index.values_mut() {
                e.bytes = MAX_BYTES + 1; // each file alone exceeds the byte cap
            }
        }
        cache.force_evict();
        for id in &ids {
            assert_eq!(cache.index_bytes(id), Some(0), "index kept after eviction");
            assert!(!dir.path().join(format!("{id}.bin")).exists());
            assert!(dir.path().join(format!("{id}.json")).exists());
        }
    }

    #[test]
    fn hmac_ids_are_32_hex_chars() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ImageCache::new(dir.path().to_path_buf());
        cache.set_allowed_hosts(["cdn.example.test".into()]);
        let path = cache
            .register("movies", "https://cdn.example.test/p.jpg", ImageKind::Art)
            .unwrap();
        let id = path.rsplit('/').next().unwrap();
        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(path.starts_with("/yarmiplay/libraries/movies/images/"));
    }
}
