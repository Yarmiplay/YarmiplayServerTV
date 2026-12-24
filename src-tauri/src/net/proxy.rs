//! Media servers on the Syncplay port: a streaming reverse proxy to a local
//! server (Jellyfin or Plex), so a friend who reaches the Syncplay server also
//! reaches what the host shares without another open port. WebSocket upgrades
//! are tunnelled. Jellyfin trusts the `X-Forwarded-*` headers because 127.0.0.1
//! is in its `KnownProxies` (see `jellyfin::netconfig`).

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Request, Response, StatusCode};
use parking_lot::RwLock;
use std::net::IpAddr;
use std::time::Duration;
use tracing::debug;

pub struct LocalProxy {
    /// Shown in errors and logs, e.g. "Jellyfin".
    name: &'static str,
    client: reqwest::Client,
    target: RwLock<Option<u16>>,
}

const HOP_BY_HOP: [&str; 9] = [
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

/// Headers that must not be forwarded: hop-by-hop ones, and any the
/// `Connection` header names.
fn strip_hop_by_hop(headers: &HeaderMap, keep_upgrade: bool) -> HeaderMap {
    let named: Vec<String> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    let mut out = HeaderMap::new();
    for (k, v) in headers {
        let name = k.as_str();
        let upgrade_header = keep_upgrade && (name == "connection" || name == "upgrade");
        let hop = HOP_BY_HOP.contains(&name) || named.iter().any(|n| n == name);
        if upgrade_header || !hop {
            out.append(k.clone(), v.clone());
        }
    }
    out
}

fn is_upgrade(headers: &HeaderMap) -> bool {
    headers.contains_key(header::UPGRADE)
        && headers
            .get_all(header::CONNECTION)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .any(|v| {
                v.split(',')
                    .any(|t| t.trim().eq_ignore_ascii_case("upgrade"))
            })
}

fn text(status: StatusCode, body: &str) -> Response<Body> {
    let mut r = Response::new(Body::from(body.to_string()));
    *r.status_mut() = status;
    r
}

impl LocalProxy {
    pub fn new(name: &'static str) -> Self {
        let client = crate::net::client_builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            // Idle gap only. A video stream keeps resetting it; a library
            // request that is accepted and then never answered does not.
            .read_timeout(Duration::from_secs(30))
            .pool_idle_timeout(Duration::from_secs(30))
            .build()
            .expect("reqwest client");
        Self {
            name,
            client,
            target: RwLock::new(None),
        }
    }

    /// The local server's HTTP port while sharing is on; None turns the proxy off.
    pub fn set_target(&self, port: Option<u16>) {
        *self.target.write() = port;
    }

    pub fn target(&self) -> Option<u16> {
        *self.target.read()
    }

    pub async fn forward(&self, mut req: Request<Body>, peer: IpAddr, tls: bool) -> Response<Body> {
        let Some(port) = self.target() else {
            return text(StatusCode::NOT_FOUND, "Not found");
        };
        let path = req
            .uri()
            .path_and_query()
            .map(|p| p.as_str().to_string())
            .unwrap_or_else(|| "/".into());
        let url = format!("http://127.0.0.1:{port}{path}");
        let upgrade = is_upgrade(req.headers());
        let mut headers = strip_hop_by_hop(req.headers(), upgrade);
        let host = headers.remove(header::HOST);
        // Only the real peer address goes upstream, so a client can't claim to be on the LAN.
        let forwarded_for = peer.to_string();
        headers.remove("x-forwarded-for");
        headers.remove("x-forwarded-proto");
        headers.remove("x-forwarded-host");
        headers.remove("x-real-ip");
        headers.remove("forwarded");
        if let Ok(v) = HeaderValue::from_str(&forwarded_for) {
            headers.insert(HeaderName::from_static("x-forwarded-for"), v);
        }
        headers.insert(
            HeaderName::from_static("x-forwarded-proto"),
            HeaderValue::from_static(if tls { "https" } else { "http" }),
        );
        if let Some(h) = host {
            headers.insert(HeaderName::from_static("x-forwarded-host"), h);
        }

        let on_upgrade = upgrade.then(|| hyper::upgrade::on(&mut req));
        let method = req.method().clone();
        let body = req.into_body();
        let mut rb = self.client.request(method, url).headers(headers);
        if !upgrade {
            rb = rb.body(reqwest::Body::wrap_stream(body.into_data_stream()));
        }
        let resp = match rb.send().await {
            Ok(r) => r,
            Err(e) => {
                debug!(error = %e, server = self.name, "proxy: upstream unreachable");
                return text(
                    StatusCode::BAD_GATEWAY,
                    &format!("{} is not reachable", self.name),
                );
            }
        };
        let status = resp.status();
        let mut out_headers =
            strip_hop_by_hop(resp.headers(), status == StatusCode::SWITCHING_PROTOCOLS);

        if status == StatusCode::SWITCHING_PROTOCOLS {
            let Some(on_upgrade) = on_upgrade else {
                return text(StatusCode::BAD_GATEWAY, "unexpected upgrade");
            };
            tokio::spawn(async move {
                let (Ok(client), Ok(upstream)) = (on_upgrade.await, resp.upgrade().await) else {
                    return;
                };
                let mut client = hyper_util::rt::TokioIo::new(client);
                let mut upstream = upstream;
                let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
            });
            let mut r = Response::new(Body::empty());
            *r.status_mut() = status;
            std::mem::swap(r.headers_mut(), &mut out_headers);
            return r;
        }

        let mut r = Response::new(Body::from_stream(resp.bytes_stream()));
        *r.status_mut() = status;
        std::mem::swap(r.headers_mut(), &mut out_headers);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    #[tokio::test]
    async fn no_target_is_the_not_found_page_and_a_target_returns_the_upstream_body() {
        let proxy = LocalProxy::new("Jellyfin");
        let req = Request::builder().uri("/").body(Body::empty()).unwrap();
        let resp = proxy.forward(req, "203.0.113.5".parse().unwrap(), true).await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        let body = to_bytes(resp.into_body(), 64).await.unwrap();
        assert_eq!(&body[..], b"Not found");

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let app = axum::Router::new().fallback(|| async { "jellyfin web" });
            let _ = axum::serve(listener, app).await;
        });
        proxy.set_target(Some(port));
        let req = Request::builder()
            .uri("/web/index.html")
            .body(Body::empty())
            .unwrap();
        let resp = proxy.forward(req, "203.0.113.5".parse().unwrap(), true).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = to_bytes(resp.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"jellyfin web");
    }


    #[test]
    fn hop_by_hop_headers_are_dropped() {
        let mut h = HeaderMap::new();
        h.insert(
            "connection",
            HeaderValue::from_static("keep-alive, x-secret"),
        );
        h.insert("x-secret", HeaderValue::from_static("1"));
        h.insert("keep-alive", HeaderValue::from_static("timeout=5"));
        h.insert("x-emby-token", HeaderValue::from_static("abc"));
        h.insert("transfer-encoding", HeaderValue::from_static("chunked"));
        let out = strip_hop_by_hop(&h, false);
        assert_eq!(out.len(), 1);
        assert!(out.contains_key("x-emby-token"));
        assert!(!is_upgrade(&h));

        let mut ws = HeaderMap::new();
        ws.insert("connection", HeaderValue::from_static("Upgrade"));
        ws.insert("upgrade", HeaderValue::from_static("websocket"));
        assert!(is_upgrade(&ws));
        assert_eq!(strip_hop_by_hop(&ws, true).len(), 2);
    }
}
