//! Generic custom-libraries protocol (`/yarmiplay/libraries`). A stock server
//! registers no providers, so every route is 404 and the Hello flag is absent.
//! Downstream builds register [`LibraryProvider`]s on [`LibraryRegistry`].

use super::images::{CachedImage, ImageCache};
use super::room::ConnId;
use axum::body::Body;
use axum::http::{header, HeaderValue, Response, StatusCode};
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const DEFAULT_LIMIT: usize = 48;
pub const MAX_LIMIT: usize = 200;
const VIEW_TTL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct LibSession {
    pub conn: ConnId,
    pub room: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibError {
    Off,
    Missing,
    Bad,
}

pub struct LibraryImage {
    pub bytes: Vec<u8>,
    pub content_type: String,
    pub max_age_secs: u32,
}

pub trait LibraryProvider: Send + Sync {
    fn enabled(&self) -> bool;
    fn list(&self, session: &LibSession) -> Value;
    fn items(
        &self,
        s: LibSession,
        lib: String,
        parent: Option<String>,
        q: Option<String>,
        cursor: Option<String>,
        limit: Option<usize>,
    ) -> BoxFuture<'static, Result<Value, LibError>>;
    fn search(
        &self,
        s: LibSession,
        lib: String,
        query: String,
        parent: Option<String>,
        cursor: Option<String>,
        limit: Option<usize>,
    ) -> BoxFuture<'static, Result<Value, LibError>>;
    fn live(&self, s: LibSession) -> BoxFuture<'static, Result<Value, LibError>>;
    fn live_of(&self, s: LibSession, lib: String) -> BoxFuture<'static, Result<Value, LibError>>;
    fn image(
        &self,
        lib: String,
        image_id: String,
    ) -> BoxFuture<'static, Result<LibraryImage, LibError>>;
    fn request(
        &self,
        s: LibSession,
        lib: String,
        item: String,
        mode: String,
    ) -> BoxFuture<'static, Result<Value, LibError>>;
    fn ticket(
        &self,
        s: LibSession,
        lib: String,
        ticket: String,
    ) -> BoxFuture<'static, Result<Value, LibError>>;
}

/// Optional `limit` query: empty/unparseable ignored; parsed values clamped to 1..=200.
pub fn parse_limit(raw: Option<&str>) -> Option<usize> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    let n: usize = raw.parse().ok()?;
    Some(n.clamp(1, MAX_LIMIT))
}

/// Short-lived cached sorted view used by paged providers.
#[derive(Clone)]
pub struct CachedView {
    pub items: Vec<Value>,
    pub created: Instant,
}

impl CachedView {
    pub fn fresh(&self) -> bool {
        self.created.elapsed() < VIEW_TTL
    }
}

/// Page `items` with an opaque numeric cursor.
pub fn page(items: &[Value], cursor: Option<&str>, limit: usize) -> Value {
    let start = cursor
        .and_then(|c| c.parse::<usize>().ok())
        .unwrap_or(0)
        .min(items.len());
    let end = (start + limit).min(items.len());
    let slice = items[start..end].to_vec();
    let mut body = json!({ "items": slice, "total": items.len() });
    if end < items.len() {
        body["next_cursor"] = json!(end.to_string());
    }
    body
}

/// Folder-scoped filter: keep items whose title/subtitle contain `q`.
pub fn filter_query(items: &[Value], q: &str) -> Vec<Value> {
    let q = q.to_ascii_lowercase();
    items
        .iter()
        .filter(|item| {
            let title = item.get("title").and_then(Value::as_str).unwrap_or("");
            let sub = item.get("subtitle").and_then(Value::as_str).unwrap_or("");
            title.to_ascii_lowercase().contains(&q) || sub.to_ascii_lowercase().contains(&q)
        })
        .cloned()
        .collect()
}

/// Dispatches on library id to registered providers. Starts empty.
#[derive(Default)]
pub struct LibraryRegistry {
    providers: Mutex<HashMap<String, Arc<dyn LibraryProvider>>>,
    images: Mutex<Option<ImageCache>>,
}

impl LibraryRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_images(&self, cache: ImageCache) {
        *self.images.lock() = Some(cache);
    }

    pub fn images(&self) -> Option<ImageCache> {
        self.images.lock().clone()
    }

    pub fn register(&self, lib: impl Into<String>, provider: Arc<dyn LibraryProvider>) {
        self.providers.lock().insert(lib.into(), provider);
    }

    pub fn is_empty(&self) -> bool {
        self.providers.lock().is_empty()
    }

    fn provider(&self, lib: &str) -> Option<Arc<dyn LibraryProvider>> {
        self.providers.lock().get(lib).cloned()
    }

    fn any_enabled(&self) -> bool {
        self.providers.lock().values().any(|p| p.enabled())
    }
}

impl LibraryProvider for LibraryRegistry {
    fn enabled(&self) -> bool {
        self.any_enabled()
    }

    fn list(&self, session: &LibSession) -> Value {
        let mut out = Vec::new();
        for p in self.providers.lock().values() {
            if !p.enabled() {
                continue;
            }
            if let Some(arr) = p.list(session).as_array() {
                out.extend(arr.iter().cloned());
            }
        }
        Value::Array(out)
    }

    fn items(
        &self,
        s: LibSession,
        lib: String,
        parent: Option<String>,
        q: Option<String>,
        cursor: Option<String>,
        limit: Option<usize>,
    ) -> BoxFuture<'static, Result<Value, LibError>> {
        match self.provider(&lib) {
            Some(p) if p.enabled() => p.items(s, lib, parent, q, cursor, limit),
            Some(_) => Box::pin(async { Err(LibError::Off) }),
            None => Box::pin(async { Err(LibError::Missing) }),
        }
    }

    fn search(
        &self,
        s: LibSession,
        lib: String,
        query: String,
        parent: Option<String>,
        cursor: Option<String>,
        limit: Option<usize>,
    ) -> BoxFuture<'static, Result<Value, LibError>> {
        match self.provider(&lib) {
            Some(p) if p.enabled() => p.search(s, lib, query, parent, cursor, limit),
            Some(_) => Box::pin(async { Err(LibError::Off) }),
            None => Box::pin(async { Err(LibError::Missing) }),
        }
    }

    fn live(&self, s: LibSession) -> BoxFuture<'static, Result<Value, LibError>> {
        let providers: Vec<_> = self.providers.lock().values().cloned().collect();
        Box::pin(async move {
            let mut items = Vec::new();
            for p in providers {
                if !p.enabled() {
                    continue;
                }
                if let Ok(v) = p.live(s.clone()).await {
                    if let Some(arr) = v.get("items").and_then(Value::as_array) {
                        items.extend(arr.iter().cloned());
                    }
                }
            }
            Ok(json!({ "items": items }))
        })
    }

    fn live_of(&self, s: LibSession, lib: String) -> BoxFuture<'static, Result<Value, LibError>> {
        match self.provider(&lib) {
            Some(p) if p.enabled() => p.live_of(s, lib),
            Some(_) => Box::pin(async { Err(LibError::Off) }),
            None => Box::pin(async { Err(LibError::Missing) }),
        }
    }

    fn image(
        &self,
        lib: String,
        image_id: String,
    ) -> BoxFuture<'static, Result<LibraryImage, LibError>> {
        if let Some(cache) = self.images() {
            return Box::pin(async move {
                match cache.serve(&lib, &image_id).await {
                    Some(CachedImage {
                        bytes,
                        content_type,
                        cache_control: _,
                    }) => Ok(LibraryImage {
                        bytes,
                        content_type,
                        max_age_secs: 86400,
                    }),
                    None => Err(LibError::Missing),
                }
            });
        }
        match self.provider(&lib) {
            Some(p) if p.enabled() => p.image(lib, image_id),
            Some(_) => Box::pin(async { Err(LibError::Off) }),
            None => Box::pin(async { Err(LibError::Missing) }),
        }
    }

    fn request(
        &self,
        s: LibSession,
        lib: String,
        item: String,
        mode: String,
    ) -> BoxFuture<'static, Result<Value, LibError>> {
        match self.provider(&lib) {
            Some(p) if p.enabled() => p.request(s, lib, item, mode),
            Some(_) => Box::pin(async { Err(LibError::Off) }),
            None => Box::pin(async { Err(LibError::Missing) }),
        }
    }

    fn ticket(
        &self,
        s: LibSession,
        lib: String,
        ticket: String,
    ) -> BoxFuture<'static, Result<Value, LibError>> {
        match self.provider(&lib) {
            Some(p) if p.enabled() => p.ticket(s, lib, ticket),
            Some(_) => Box::pin(async { Err(LibError::Off) }),
            None => Box::pin(async { Err(LibError::Missing) }),
        }
    }
}

fn status(code: StatusCode, msg: &str) -> Response<Body> {
    let mut r = Response::new(Body::from(msg.to_string()));
    *r.status_mut() = code;
    r
}

fn json_ok(v: Value) -> Response<Body> {
    let mut r = Response::new(Body::from(v.to_string()));
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    r
}

fn map_err(e: LibError) -> Response<Body> {
    match e {
        LibError::Off | LibError::Missing => status(StatusCode::NOT_FOUND, "Not found"),
        LibError::Bad => status(StatusCode::BAD_REQUEST, "Bad request"),
    }
}

fn provider_of(ext: &super::server::Extensions) -> Option<Arc<dyn LibraryProvider>> {
    ext.libraries.clone().filter(|p| p.enabled())
}

pub async fn list(
    ext: &super::server::Extensions,
    session: Option<LibSession>,
) -> Response<Body> {
    let Some(session) = session else {
        return status(StatusCode::UNAUTHORIZED, "Unknown session token");
    };
    let Some(p) = provider_of(ext) else {
        return status(StatusCode::NOT_FOUND, "Not found");
    };
    json_ok(p.list(&session))
}

pub async fn items(
    ext: &super::server::Extensions,
    session: Option<LibSession>,
    lib: String,
    parent: Option<String>,
    q: Option<String>,
    cursor: Option<String>,
    limit: Option<&str>,
) -> Response<Body> {
    let Some(session) = session else {
        return status(StatusCode::UNAUTHORIZED, "Unknown session token");
    };
    let Some(p) = provider_of(ext) else {
        return status(StatusCode::NOT_FOUND, "Not found");
    };
    match p
        .items(session, lib, parent, q, cursor, parse_limit(limit))
        .await
    {
        Ok(v) => json_ok(v),
        Err(e) => map_err(e),
    }
}

pub async fn search(
    ext: &super::server::Extensions,
    session: Option<LibSession>,
    lib: String,
    q: Option<String>,
    parent: Option<String>,
    cursor: Option<String>,
    limit: Option<&str>,
) -> Response<Body> {
    let Some(session) = session else {
        return status(StatusCode::UNAUTHORIZED, "Unknown session token");
    };
    let Some(p) = provider_of(ext) else {
        return status(StatusCode::NOT_FOUND, "Not found");
    };
    let query = q.unwrap_or_default();
    if query.trim().is_empty() {
        return json_ok(json!({ "items": [], "total": 0 }));
    }
    match p
        .search(session, lib, query, parent, cursor, parse_limit(limit))
        .await
    {
        Ok(v) => json_ok(v),
        Err(e) => map_err(e),
    }
}

pub async fn live_of(
    ext: &super::server::Extensions,
    session: Option<LibSession>,
    lib: String,
) -> Response<Body> {
    let Some(session) = session else {
        return status(StatusCode::UNAUTHORIZED, "Unknown session token");
    };
    let Some(p) = provider_of(ext) else {
        return status(StatusCode::NOT_FOUND, "Not found");
    };
    match p.live_of(session, lib).await {
        Ok(v) => json_ok(v),
        Err(e) => map_err(e),
    }
}

pub async fn image(ext: &super::server::Extensions, lib: String, id: String) -> Response<Body> {
    if ext.libraries.as_ref().is_none_or(|p| !p.enabled()) {
        // Images still 404 when the feature is off; a registered cache may
        // serve even without a session.
        if let Some(cache) = ext.images.clone() {
            if let Some(img) = cache.serve(&lib, &id).await {
                return image_response(img);
            }
        }
        return status(StatusCode::NOT_FOUND, "Not found");
    }
    let Some(p) = ext.libraries.clone() else {
        return status(StatusCode::NOT_FOUND, "Not found");
    };
    match p.image(lib, id).await {
        Ok(img) => {
            let mut r = Response::new(Body::from(img.bytes));
            if let Ok(v) = HeaderValue::from_str(&img.content_type) {
                r.headers_mut().insert(header::CONTENT_TYPE, v);
            }
            r.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_str(&format!("public, max-age={}", img.max_age_secs))
                    .unwrap_or(HeaderValue::from_static("public, max-age=86400")),
            );
            r
        }
        Err(e) => map_err(e),
    }
}

fn image_response(img: CachedImage) -> Response<Body> {
    let mut r = Response::new(Body::from(img.bytes));
    if let Ok(v) = HeaderValue::from_str(&img.content_type) {
        r.headers_mut().insert(header::CONTENT_TYPE, v);
    }
    r.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(img.cache_control),
    );
    r
}

pub async fn request(
    ext: &super::server::Extensions,
    session: Option<LibSession>,
    lib: String,
    item: String,
    body: &[u8],
) -> Response<Body> {
    let Some(session) = session else {
        return status(StatusCode::UNAUTHORIZED, "Unknown session token");
    };
    let Some(p) = provider_of(ext) else {
        return status(StatusCode::NOT_FOUND, "Not found");
    };
    let mode = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.get("mode").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    if mode != "room" && mode != "solo" {
        return status(StatusCode::BAD_REQUEST, "Bad request");
    }
    match p.request(session, lib, item, mode).await {
        Ok(v) => {
            let mut r = json_ok(v);
            *r.status_mut() = StatusCode::ACCEPTED;
            r
        }
        Err(e) => map_err(e),
    }
}

pub async fn ticket(
    ext: &super::server::Extensions,
    session: Option<LibSession>,
    lib: String,
    ticket: String,
) -> Response<Body> {
    let Some(session) = session else {
        return status(StatusCode::UNAUTHORIZED, "Unknown session token");
    };
    let Some(p) = provider_of(ext) else {
        return status(StatusCode::NOT_FOUND, "Not found");
    };
    match p.ticket(session, lib, ticket).await {
        Ok(v) => json_ok(v),
        Err(e) => map_err(e),
    }
}

/// In-memory provider used by tests: folders, paging, and preparing tickets.
#[cfg(test)]
pub struct MemoryLibrary {
    pub items: Vec<Value>,
}

#[cfg(test)]
impl LibraryProvider for MemoryLibrary {
    fn enabled(&self) -> bool {
        true
    }
    fn list(&self, _session: &LibSession) -> Value {
        json!([{
            "id": "mem",
            "name": "Memory",
            "searchable": true,
            "style": "poster_grid"
        }])
    }
    fn items(
        &self,
        _s: LibSession,
        lib: String,
        parent: Option<String>,
        q: Option<String>,
        cursor: Option<String>,
        limit: Option<usize>,
    ) -> BoxFuture<'static, Result<Value, LibError>> {
        if lib != "mem" {
            return Box::pin(async { Err(LibError::Missing) });
        }
        let mut items = self.items.clone();
        if parent.is_some() {
            items.retain(|i| i.get("kind").and_then(Value::as_str) == Some("video"));
        }
        if let Some(q) = q.filter(|s| !s.is_empty()) {
            items = filter_query(&items, &q);
        }
        let limit = limit.unwrap_or(DEFAULT_LIMIT);
        Box::pin(async move { Ok(page(&items, cursor.as_deref(), limit)) })
    }
    fn search(
        &self,
        s: LibSession,
        lib: String,
        query: String,
        parent: Option<String>,
        cursor: Option<String>,
        limit: Option<usize>,
    ) -> BoxFuture<'static, Result<Value, LibError>> {
        self.items(s, lib, parent, Some(query), cursor, limit)
    }
    fn live(&self, _s: LibSession) -> BoxFuture<'static, Result<Value, LibError>> {
        Box::pin(async { Ok(json!({ "items": [] })) })
    }
    fn live_of(&self, _s: LibSession, lib: String) -> BoxFuture<'static, Result<Value, LibError>> {
        if lib != "mem" {
            return Box::pin(async { Err(LibError::Missing) });
        }
        Box::pin(async { Ok(json!({ "items": [] })) })
    }
    fn image(
        &self,
        _lib: String,
        _image_id: String,
    ) -> BoxFuture<'static, Result<LibraryImage, LibError>> {
        Box::pin(async { Err(LibError::Missing) })
    }
    fn request(
        &self,
        _s: LibSession,
        lib: String,
        item: String,
        mode: String,
    ) -> BoxFuture<'static, Result<Value, LibError>> {
        if lib != "mem" {
            return Box::pin(async { Err(LibError::Missing) });
        }
        let _ = (item, mode);
        Box::pin(async {
            Ok(json!({
                "ticket": "t1",
                "status": "pending",
                "phase": "preparing"
            }))
        })
    }
    fn ticket(
        &self,
        _s: LibSession,
        lib: String,
        ticket: String,
    ) -> BoxFuture<'static, Result<Value, LibError>> {
        if lib != "mem" || ticket != "t1" {
            return Box::pin(async { Err(LibError::Missing) });
        }
        Box::pin(async { Ok(json!({ "status": "pending", "phase": "preparing" })) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_limit_clamps_and_ignores_junk() {
        assert_eq!(parse_limit(None), None);
        assert_eq!(parse_limit(Some("")), None);
        assert_eq!(parse_limit(Some("nope")), None);
        assert_eq!(parse_limit(Some("0")), Some(1));
        assert_eq!(parse_limit(Some("48")), Some(48));
        assert_eq!(parse_limit(Some("999")), Some(200));
    }

    #[test]
    fn paging_reports_total_and_opaque_cursor() {
        let items: Vec<Value> = (0..5).map(|i| json!({ "id": i, "title": format!("t{i}") })).collect();
        let page1 = page(&items, None, 2);
        assert_eq!(page1["total"], 5);
        assert_eq!(page1["items"].as_array().unwrap().len(), 2);
        assert_eq!(page1["next_cursor"], "2");
        let page2 = page(&items, Some("2"), 2);
        assert_eq!(page2["items"][0]["id"], 2);
        let last = page(&items, Some("4"), 2);
        assert!(last.get("next_cursor").is_none());
    }

    #[test]
    fn folder_search_filters_inside_parent() {
        let items = vec![
            json!({ "id": "1", "title": "Alpha", "kind": "video" }),
            json!({ "id": "2", "title": "Beta", "kind": "video" }),
        ];
        let hit = filter_query(&items, "alp");
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0]["id"], "1");
    }

    #[test]
    fn empty_registry_is_disabled() {
        let r = LibraryRegistry::new();
        assert!(!r.enabled());
        assert!(r.is_empty());
    }

    #[tokio::test]
    async fn memory_provider_pages_and_prepares() {
        let lib = MemoryLibrary {
            items: (0..3)
                .map(|i| json!({ "id": format!("{i}"), "title": format!("Item {i}"), "kind": "video" }))
                .collect(),
        };
        let s = LibSession {
            conn: 1,
            room: "r".into(),
        };
        let page = lib
            .items(s.clone(), "mem".into(), None, None, None, Some(2))
            .await
            .unwrap();
        assert_eq!(page["total"], 3);
        assert_eq!(page["items"].as_array().unwrap().len(), 2);
        let ticket = lib
            .request(s, "mem".into(), "0".into(), "solo".into())
            .await
            .unwrap();
        assert_eq!(ticket["phase"], "preparing");
        assert_eq!(ticket["status"], "pending");
    }
}
