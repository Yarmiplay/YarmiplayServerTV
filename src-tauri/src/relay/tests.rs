//! End to end: a seeder and a leecher talk to a real server over TCP (Syncplay
//! lines) and HTTP (the relay endpoints) on the same port.

use super::*;
use crate::syncplay::protocol::line;
use futures_util::future::BoxFuture;
use crate::syncplay::{Extensions, SyncplayOptions, SyncplayServer};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

struct Client {
    r: BufReader<TcpStream>,
    token: String,
}

impl Client {
    async fn connect(port: u16, name: &str, ext: bool) -> Self {
        let mut r = BufReader::new(TcpStream::connect(("127.0.0.1", port)).await.unwrap());
        let mut features = json!({ "sharedPlaylists": true });
        if ext {
            features["yarmiplay"] = json!({ "protocol": 1 });
        }
        let hello = json!({ "Hello": { "username": name, "room": { "name": "movie" }, "version": "1.2.255", "realversion": "1.7.4", "features": features } });
        r.get_mut()
            .write_all(line(&hello).as_bytes())
            .await
            .unwrap();
        let mut c = Self {
            r,
            token: String::new(),
        };
        if ext {
            let s = c.ext("session").await;
            c.token = s["token"].as_str().unwrap().to_string();
        } else {
            c.until(|m| m.get("Hello").is_some()).await;
        }
        c
    }

    async fn next(&mut self) -> Value {
        let mut buf = String::new();
        let n = tokio::time::timeout(Duration::from_secs(10), self.r.read_line(&mut buf))
            .await
            .expect("timed out waiting for the server")
            .unwrap();
        assert!(n > 0, "connection closed");
        serde_json::from_str(buf.trim()).unwrap()
    }

    async fn until(&mut self, f: impl Fn(&Value) -> bool) -> Value {
        loop {
            let m = self.next().await;
            if f(&m) {
                return m;
            }
        }
    }

    /// The next `{"Yarmiplay": {sub: ...}}`.
    async fn ext(&mut self, sub: &str) -> Value {
        self.until(|m| m["Yarmiplay"].get(sub).is_some()).await["Yarmiplay"][sub].clone()
    }

    async fn send(&mut self, v: Value) {
        self.r
            .get_mut()
            .write_all(line(&v).as_bytes())
            .await
            .unwrap();
    }
}

fn content(size: usize) -> Vec<u8> {
    (0..size).map(|i| (i * 7 + i / 4093) as u8).collect()
}

fn hash_of(data: &[u8]) -> String {
    let m = (1usize << 20).min(data.len());
    quick_hash(&data[..m], &data[data.len() - m..], data.len() as u64)
}

async fn start() -> (SyncplayServer, Relay, tempfile::TempDir) {
    start_with_limit(1 << 30).await
}

async fn start_with_limit(limit: u64) -> (SyncplayServer, Relay, tempfile::TempDir) {
    crate::net::install_crypto_provider();
    let dir = tempfile::tempdir().unwrap();
    let relay = Relay::new(dir.path().join("relay"), limit, true);
    let opts = SyncplayOptions {
        file_relay: true,
        ..Default::default()
    };
    let ext = Extensions {
        relay: Some(relay.clone()),
        ..Default::default()
    };
    let server = SyncplayServer::start(0, opts, Arc::default(), Arc::new(|| {}), ext)
        .await
        .unwrap();
    (server, relay, dir)
}

/// Answer upload requests from `data` until told to stop.
fn seed(
    mut c: Client,
    port: u16,
    data: Arc<Vec<u8>>,
    fail_first: bool,
) -> tokio::task::JoinHandle<Client> {
    tokio::spawn(async move {
        let http = reqwest::Client::new();
        let mut failed = !fail_first;
        loop {
            let m = c.next().await;
            let Some(u) = m["Yarmiplay"].get("upload").cloned() else {
                if m["Yarmiplay"]
                    .get("files")
                    .is_some_and(|f| f.as_array().is_some_and(|a| a.is_empty()))
                {
                    return c;
                }
                continue;
            };
            let id = u["id"].as_str().unwrap().to_string();
            if !failed {
                failed = true;
                c.send(
                    json!({ "Yarmiplay": { "uploadFailed": { "id": id, "error": "disk busy" } } }),
                )
                .await;
                continue;
            }
            let offset = u["offset"].as_u64().unwrap() as usize;
            let length = u["length"].as_u64().unwrap() as usize;
            let body = data[offset..offset + length].to_vec();
            let r = http
                .put(format!("http://127.0.0.1:{port}/yarmiplay/upload/{id}"))
                .bearer_auth(&c.token)
                .body(body)
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 204, "{}", r.text().await.unwrap_or_default());
        }
    })
}

#[tokio::test]
async fn leecher_streams_a_file_from_a_seeder_through_the_cache() {
    let (server, relay, _dir) = start().await;
    let port = server.port;
    let data = Arc::new(content(2 * CHUNK as usize + 12_345));
    let hash = hash_of(&data);

    let mut seeder = Client::connect(port, "seeder", true).await;
    seeder.ext("files").await;
    let mut leecher = Client::connect(port, "leecher", true).await;
    assert_eq!(leecher.ext("files").await, json!([]));
    seeder
        .send(json!({ "Yarmiplay": { "offer": { "files": [
            { "name": "Movie.mkv", "size": data.len(), "duration": 60.0, "quickHash": hash }
        ] } } }))
        .await;
    let files = leecher.ext("files").await;
    assert_eq!(files[0]["name"], "Movie.mkv");
    assert_eq!(files[0]["sources"], 1);
    assert_eq!(files[0]["quickHash"], hash);
    let id = files[0]["id"].as_str().unwrap().to_string();
    let seeding = seed(seeder, port, data.clone(), false);

    let http = reqwest::Client::new();
    let url = format!("http://127.0.0.1:{port}/yarmiplay/files/{id}");
    assert_eq!(http.get(&url).send().await.unwrap().status(), 401);
    let head = http
        .head(&url)
        .bearer_auth(&leecher.token)
        .send()
        .await
        .unwrap();
    assert_eq!(head.status(), 200);
    assert_eq!(head.headers()["content-length"], data.len().to_string());
    assert_eq!(head.headers()["content-type"], "video/x-matroska");

    let got = http
        .get(format!("{url}?t={}", leecher.token))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(got.len(), data.len());
    assert!(got[..] == data[..], "relayed bytes differ");

    // A range read straddling a chunk boundary, from the cache.
    let start = CHUNK as usize - 10;
    let r = http
        .get(&url)
        .bearer_auth(&leecher.token)
        .header("Range", format!("bytes={start}-{}", start + 19))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 206);
    assert_eq!(
        r.headers()["content-range"],
        format!("bytes {start}-{}/{}", start + 19, data.len())
    );
    assert_eq!(&r.bytes().await.unwrap()[..], &data[start..start + 20]);

    let status = relay.status();
    assert_eq!(status.cache_bytes, data.len() as u64);
    assert_eq!(status.active[0].sources, 1);

    // The seeder leaves; the cached copy is still listed and readable.
    seeding.abort();
    let _ = seeding.await;
    leecher
        .until(|m| m["Yarmiplay"]["files"][0]["sources"] == 0)
        .await;
    let r = http
        .get(&url)
        .bearer_auth(&leecher.token)
        .header("Range", "bytes=-100")
        .send()
        .await
        .unwrap();
    assert_eq!(&r.bytes().await.unwrap()[..], &data[data.len() - 100..]);

    // Other rooms can't see it.
    let mut other = Client::connect(port, "other", true).await;
    other
        .send(json!({ "Set": { "room": { "name": "elsewhere" } } }))
        .await;
    other.until(|m| m["Yarmiplay"]["files"] == json!([])).await;
    let r = http
        .get(&url)
        .bearer_auth(&other.token)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);

    relay.clear_cache();
    assert_eq!(relay.status().cache_bytes, 0);
    server.stop();
}

#[tokio::test]
async fn failed_uploads_move_to_another_seeder() {
    let (server, _relay, _dir) = start().await;
    let port = server.port;
    let data = Arc::new(content(CHUNK as usize + 1));
    let offer = json!({ "Yarmiplay": { "offer": { "files": [
        { "name": "a.mkv", "size": data.len(), "duration": 1.0, "quickHash": hash_of(&data) }
    ] } } });
    let mut a = Client::connect(port, "a", true).await;
    a.send(offer.clone()).await;
    a.ext("files").await;
    let mut b = Client::connect(port, "b", true).await;
    b.send(offer).await;
    let files = b
        .until(|m| m["Yarmiplay"]["files"][0]["sources"] == 2)
        .await;
    let id = files["Yarmiplay"]["files"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    // `a` is asked first (lowest connection id) and refuses; `b` takes over.
    let a = seed(a, port, data.clone(), true);
    let b = seed(b, port, data.clone(), false);

    let reader = Client::connect(port, "reader", true).await;
    let got = reqwest::Client::new()
        .get(format!(
            "http://127.0.0.1:{port}/yarmiplay/files/{id}?mode=download"
        ))
        .bearer_auth(&reader.token)
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert!(got[..] == data[..]);
    a.abort();
    b.abort();
    server.stop();
}

/// A file bigger than the cache streams through a sliding window of chunks.
#[tokio::test]
async fn files_bigger_than_the_cache_stream_through() {
    let (server, relay, _dir) = start_with_limit(2 * CHUNK).await;
    let port = server.port;
    let data = Arc::new(content(5 * CHUNK as usize + 99));
    let mut seeder = Client::connect(port, "seeder", true).await;
    seeder
        .send(json!({ "Yarmiplay": { "offer": { "files": [
            { "name": "big.mkv", "size": data.len(), "duration": 1.0, "quickHash": hash_of(&data) }
        ] } } }))
        .await;
    let files = seeder
        .until(|m| m["Yarmiplay"]["files"][0]["id"].is_string())
        .await;
    let id = files["Yarmiplay"]["files"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let seeding = seed(seeder, port, data.clone(), false);

    let reader = Client::connect(port, "reader", true).await;
    let mut resp = reqwest::Client::new()
        .get(format!("http://127.0.0.1:{port}/yarmiplay/files/{id}"))
        .bearer_auth(&reader.token)
        .send()
        .await
        .unwrap();
    let mut got = Vec::new();
    let mut peak = 0;
    while let Some(part) = resp.chunk().await.unwrap() {
        got.extend_from_slice(&part);
        peak = peak.max(relay.status().cache_bytes);
    }
    assert!(got[..] == data[..]);
    assert!(peak <= 2 * CHUNK, "cache grew to {peak}");
    seeding.abort();
    server.stop();
}

/// When the only seeder working on a request leaves, another seeder finishes it.
#[tokio::test]
async fn work_moves_on_when_a_seeder_leaves() {
    let (server, _relay, _dir) = start().await;
    let port = server.port;
    let data = Arc::new(content(CHUNK as usize * 2));
    let offer = json!({ "Yarmiplay": { "offer": { "files": [
        { "name": "a.mkv", "size": data.len(), "duration": 1.0, "quickHash": hash_of(&data) }
    ] } } });
    let mut quitter = Client::connect(port, "quitter", true).await;
    quitter.send(offer.clone()).await;
    quitter.ext("files").await;
    let mut stayer = Client::connect(port, "stayer", true).await;
    stayer.send(offer).await;
    let files = stayer
        .until(|m| m["Yarmiplay"]["files"][0]["sources"] == 2)
        .await;
    let id = files["Yarmiplay"]["files"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let stayer = seed(stayer, port, data.clone(), false);

    let reader = Client::connect(port, "reader", true).await;
    let fetch = tokio::spawn(async move {
        reqwest::Client::new()
            .get(format!("http://127.0.0.1:{port}/yarmiplay/files/{id}"))
            .bearer_auth(&reader.token)
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap()
    });
    // The quitter gets the first request (lowest id) and disconnects instead of answering.
    quitter
        .until(|m| m["Yarmiplay"].get("upload").is_some())
        .await;
    drop(quitter);
    let got = tokio::time::timeout(Duration::from_secs(20), fetch)
        .await
        .expect("the stayer never took over")
        .unwrap();
    assert!(got[..] == data[..]);
    stayer.abort();
    server.stop();
}

#[tokio::test]
async fn vanilla_clients_and_vanilla_mode_get_no_relay() {
    let (server, relay, _dir) = start().await;
    let port = server.port;
    let mut v = Client::connect(port, "vanilla", false).await;
    v.send(json!({ "Yarmiplay": { "offer": { "files": [
        { "name": "a.mkv", "size": 10, "quickHash": "a".repeat(64) }
    ] } } }))
    .await;
    let info: Value = reqwest::get(format!("http://127.0.0.1:{port}/yarmiplay/info"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(info["capabilities"]["fileRelay"], true);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(relay.status().active.is_empty());

    let mut y = Client::connect(port, "yarmi", true).await;
    server.set_options(SyncplayOptions {
        vanilla_mode: true,
        file_relay: true,
        ..Default::default()
    });
    let caps = y.ext("capabilities").await;
    assert_eq!(caps["fileRelay"], false);
    assert!(!relay.enabled());
    // HTTP is no longer sniffed: the request is read as a broken Syncplay line.
    let r = reqwest::get(format!("http://127.0.0.1:{port}/yarmiplay/info")).await;
    assert!(r.is_err() || !r.unwrap().status().is_success());
    server.stop();
}

/// A file still arriving on the server's disk, as a torrent would be.
struct Growing {
    data: Arc<Vec<u8>>,
    have: Arc<tokio::sync::watch::Sender<u64>>,
}

impl LocalSource for Growing {
    fn read(&self, offset: u64, max: u64) -> BoxFuture<'static, Option<Vec<u8>>> {
        let (data, mut rx) = (self.data.clone(), self.have.subscribe());
        Box::pin(async move {
            rx.wait_for(|have| *have > offset).await.ok()?;
            let have = *rx.borrow();
            let end = have.min(offset + max) as usize;
            Some(data[offset as usize..end].to_vec())
        })
    }

    fn have_bytes(&self) -> u64 {
        *self.have.borrow()
    }
}

/// The server's own file is listed as a source and streams while it grows.
#[tokio::test]
async fn local_files_stream_while_they_arrive() {
    let (server, relay, _dir) = start().await;
    let port = server.port;
    let data = Arc::new(content(3 * CHUNK as usize + 7));
    let have = Arc::new(tokio::sync::watch::channel(0u64).0);
    let mut reader = Client::connect(port, "reader", true).await;
    let id = relay
        .add_local(
            "movie",
            "[SubsPlease] Show - 01 (1080p) [X].mkv",
            data.len() as u64,
            1440.0,
            &hash_of(&data),
            Arc::new(Growing { data: data.clone(), have: have.clone() }),
        )
        .unwrap();
    let files = reader
        .until(|m| m["Yarmiplay"]["files"][0]["id"].is_string())
        .await;
    let entry = &files["Yarmiplay"]["files"][0];
    assert_eq!(entry["sources"], 1, "the server counts as a source");
    assert_eq!(entry["name"], "[SubsPlease] Show - 01 (1080p) [X].mkv");
    assert_eq!(entry["duration"], 1440.0);

    // Half of it is there: a range in that half comes back at once.
    have.send_replace(data.len() as u64 / 2);
    let resp = reqwest::Client::new()
        .get(format!("http://127.0.0.1:{port}/yarmiplay/files/{id}"))
        .bearer_auth(&reader.token)
        .header("Range", "bytes=100-199")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 206);
    assert!(resp.bytes().await.unwrap()[..] == data[100..200]);

    // The whole file waits for the rest, then arrives intact.
    let all = {
        let (token, id) = (reader.token.clone(), id.clone());
        tokio::spawn(async move {
            reqwest::Client::new()
                .get(format!("http://127.0.0.1:{port}/yarmiplay/files/{id}"))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .bytes()
                .await
                .unwrap()
        })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!all.is_finished(), "the end isn't there yet");
    have.send_replace(data.len() as u64);
    let got = all.await.unwrap();
    assert!(got[..] == data[..]);

    relay.remove_local(&id);
    let files = reader.until(|m| m["Yarmiplay"].get("files").is_some()).await;
    assert_eq!(files["Yarmiplay"]["files"], json!([]));
    server.stop();
}

/// The sweep leaves the server's own files alone, and adding one again (a
/// torrent that finished) keeps the people already watching it.
#[tokio::test]
async fn local_files_outlive_the_sweep_and_keep_their_viewers() {
    let dir = tempfile::tempdir().unwrap();
    let relay = Relay::new(dir.path().join("cache"), 1 << 30, true);
    let data = Arc::new(content(CHUNK as usize + 7));
    let source = || {
        Arc::new(Growing {
            data: data.clone(),
            have: Arc::new(tokio::sync::watch::channel(data.len() as u64).0),
        })
    };
    let add = || relay.add_local("movie", "a.mkv", data.len() as u64, 60.0, "hash", source()).unwrap();
    let id = add();
    let sweep = |later: Duration| relay.sweep(&mut relay.inner.st.lock(), Instant::now() + later);
    sweep(Duration::ZERO);
    sweep(UNUSED_TTL * 2);
    assert!(relay.file_info("movie", &id).is_some(), "still there with nobody reading");

    let (reader, mut rx) = relay.open_reader(&id, 0, Mode::Stream, 0).unwrap();
    assert_eq!(add(), id);
    assert_eq!(relay.reader_count(&id), 1, "the viewer is still registered");
    assert_eq!(relay.read_at(&id, reader, &mut rx, 5, 10).await.unwrap(), data[5..15]);

    // Removed while someone reads it: no panic, and the entry goes once they leave.
    relay.remove_local(&id);
    let read = relay.read_at(&id, reader, &mut rx, 0, 10);
    assert!(tokio::time::timeout(Duration::from_millis(100), read).await.is_err(), "waits for another source");
    relay.close_reader(&id, reader);
    sweep(Duration::ZERO);
    assert!(relay.file_info("movie", &id).is_none());
}

/// The browser player streams with many `Range` requests at once, from another origin.
#[tokio::test]
async fn concurrent_ranges_through_cors() {
    let (server, _relay, _dir) = start().await;
    let port = server.port;
    let data = Arc::new(content(3 * CHUNK as usize + 777));
    let mut seeder = Client::connect(port, "seeder", true).await;
    seeder
        .send(json!({ "Yarmiplay": { "offer": { "files": [
            { "name": "Movie.mkv", "size": data.len(), "duration": 60.0, "quickHash": hash_of(&data) }
        ] } } }))
        .await;
    let files = seeder
        .until(|m| m["Yarmiplay"]["files"][0]["id"].is_string())
        .await;
    let id = files["Yarmiplay"]["files"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let seeding = seed(seeder, port, data.clone(), false);
    let reader = Client::connect(port, "web", true).await;

    let origin = "https://tv.yarmiplay.com";
    let url = format!("http://127.0.0.1:{port}/yarmiplay/files/{id}?mode=stream");
    let pieces = 12u64;
    let step = data.len() as u64 / pieces;
    let gets = (0..pieces).map(|i| {
        let (url, token) = (url.clone(), reader.token.clone());
        let (from, to) = (
            i * step,
            if i + 1 == pieces {
                data.len() as u64 - 1
            } else {
                (i + 1) * step - 1
            },
        );
        async move {
            let r = reqwest::Client::new()
                .get(url)
                .header("x-yarmiplay-session", token)
                .header("origin", origin)
                .header("range", format!("bytes={from}-{to}"))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 206);
            assert_eq!(r.headers()["access-control-allow-origin"], origin);
            assert!(r.headers()["access-control-expose-headers"]
                .to_str()
                .unwrap()
                .contains("Content-Range"));
            assert_eq!(
                r.headers()["content-range"],
                format!("bytes {from}-{to}/{}", 3 * CHUNK + 777).as_str()
            );
            (from, r.bytes().await.unwrap())
        }
    });
    let got = tokio::time::timeout(
        Duration::from_secs(30),
        futures_util::future::join_all(gets),
    )
    .await
    .expect("parallel ranges finish");
    for (from, bytes) in got {
        let from = from as usize;
        assert!(bytes[..] == data[from..from + bytes.len()]);
    }
    seeding.abort();
    server.stop();
}

#[tokio::test]
async fn prefetch_mode_and_stream_preemption() {
    let (server, _relay, _dir) = start().await;
    let port = server.port;
    let ep1 = Arc::new(content(CHUNK as usize + 512));
    let ep2 = Arc::new(content(2 * CHUNK as usize + 1024));
    let mut seeder = Client::connect(port, "seeder", true).await;
    seeder
        .send(json!({ "Yarmiplay": { "offer": { "files": [
            { "name": "Ep1.mkv", "size": ep1.len(), "duration": 60.0, "quickHash": hash_of(&ep1) },
            { "name": "Ep2.mkv", "size": ep2.len(), "duration": 60.0, "quickHash": hash_of(&ep2) }
        ] } } }))
        .await;
    let files = seeder
        .until(|m| {
            m["Yarmiplay"]["files"]
                .as_array()
                .is_some_and(|a| a.len() == 2)
        })
        .await;
    let list = files["Yarmiplay"]["files"].as_array().unwrap();
    let id1 = list
        .iter()
        .find(|f| f["name"] == "Ep1.mkv")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let id2 = list
        .iter()
        .find(|f| f["name"] == "Ep2.mkv")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let leecher = Client::connect(port, "leecher", true).await;
    let http = reqwest::Client::new();

    // Check advertised capabilities include prefetch and subtitles.
    let info: Value = http
        .get(format!("http://127.0.0.1:{port}/yarmiplay/info"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(info["capabilities"]["prefetch"], true);
    assert_eq!(info["capabilities"]["subtitles"], true);

    // Start a prefetch read on Ep2; seeder gets an upload request for Ep2 (held open).
    let prefetch_req = tokio::spawn({
        let http = http.clone();
        let token = leecher.token.clone();
        let id2 = id2.clone();
        async move {
            http.get(format!(
                "http://127.0.0.1:{port}/yarmiplay/files/{id2}?mode=prefetch&order=1"
            ))
            .bearer_auth(&token)
            .header("Range", "bytes=0-1023")
            .send()
            .await
        }
    });
    let first_upload = seeder.ext("upload").await;
    assert_eq!(first_upload["file"], id2);
    let prefetch_upload_id = first_upload["id"].as_str().unwrap().to_string();

    // Now start an active stream read on Ep1; because seeder is busy with Ep2 prefetch
    // (1/2 slots used, or if we saturate), Ep1 must immediately get scheduled first.
    let stream_req = tokio::spawn({
        let http = http.clone();
        let token = leecher.token.clone();
        let id1 = id1.clone();
        async move {
            let r = http
                .get(format!(
                    "http://127.0.0.1:{port}/yarmiplay/files/{id1}?mode=stream"
                ))
                .bearer_auth(&token)
                .header("Range", "bytes=0-1023")
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 206);
            r.bytes().await.unwrap()
        }
    });
    let stream_upload = seeder.ext("upload").await;
    assert_eq!(stream_upload["file"], id1, "stream must be scheduled ahead of prefetch");

    // Fulfill Ep1 upload and verify stream finishes cleanly.
    let su_id = stream_upload["id"].as_str().unwrap().to_string();
    let su_off = stream_upload["offset"].as_u64().unwrap() as usize;
    let su_len = stream_upload["length"].as_u64().unwrap() as usize;
    let put1 = http
        .put(format!("http://127.0.0.1:{port}/yarmiplay/upload/{su_id}"))
        .bearer_auth(&seeder.token)
        .body(ep1[su_off..su_off + su_len].to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(put1.status(), 204);
    let got1 = stream_req.await.unwrap();
    assert_eq!(&got1[..], &ep1[..1024]);

    // Fulfill Ep2 prefetch upload and verify prefetch finishes too.
    let pu_off = first_upload["offset"].as_u64().unwrap() as usize;
    let pu_len = first_upload["length"].as_u64().unwrap() as usize;
    let put2 = http
        .put(format!(
            "http://127.0.0.1:{port}/yarmiplay/upload/{prefetch_upload_id}"
        ))
        .bearer_auth(&seeder.token)
        .body(ep2[pu_off..pu_off + pu_len].to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(put2.status(), 204);
    let got2 = prefetch_req.await.unwrap().unwrap().bytes().await.unwrap();
    assert_eq!(&got2[..], &ep2[..1024]);

    server.stop();
}
