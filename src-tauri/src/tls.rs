//! Certificate lifecycle for the DuckDNS name or the user's own domain: load
//! the cached certificate, issue or renew through ACME, keep the DuckDNS
//! address current (an own domain's DNS is the user's), and publish
//! the active certificate in a [`CertStore`]. The Syncplay server reads the
//! store on every STARTTLS, so renewed certificates are picked up without a
//! restart; Jellyfin's HTTPS port is served the same way (`jellyfin::https`).

use crate::net::acme::{self, AcmeOptions, DuckDns, IssuedCert, Validation};
use parking_lot::{Mutex, RwLock};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tracing::{info, warn};

pub struct CertBundle {
    pub host: String,
    /// Every DNS name the certificate covers (`host` first, then the LAN name).
    pub names: Vec<String>,
    pub cert_pem: String,
    pub key_pem: String,
    pub not_before: i64,
    pub not_after: i64,
    pub staging: bool,
    /// SHA-256 of the certificate chain PEM.
    pub fingerprint: String,
    pub config: Arc<rustls::ServerConfig>,
}

pub type CertStore = Arc<RwLock<Option<Arc<CertBundle>>>>;

pub fn server_config(cert_pem: &str, key_pem: &str) -> Result<Arc<rustls::ServerConfig>, String> {
    let certs = rustls_pemfile::certs(&mut cert_pem.as_bytes())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("certificate PEM: {e}"))?;
    if certs.is_empty() {
        return Err("no certificate in PEM".into());
    }
    let key = rustls_pemfile::private_key(&mut key_pem.as_bytes())
        .map_err(|e| format!("private key PEM: {e}"))?
        .ok_or("no private key in PEM")?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS protocols: {e}"))?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| format!("TLS certificate: {e}"))?;
    Ok(Arc::new(config))
}

fn bundle(cert: &IssuedCert, staging: bool) -> Result<CertBundle, String> {
    Ok(CertBundle {
        host: cert.host.clone(),
        names: cert.names.clone(),
        cert_pem: cert.cert_pem.clone(),
        key_pem: cert.key_pem.clone(),
        not_before: cert.not_before,
        not_after: cert.not_after,
        staging,
        fingerprint: hex::encode(Sha256::digest(cert.cert_pem.as_bytes())),
        config: server_config(&cert.cert_pem, &cert.key_pem)?,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct TlsRequest {
    /// The DuckDNS name (and LAN name), or the user's own domain.
    pub validation: Validation,
    pub staging: bool,
    pub email: Option<String>,
    /// Also publish this PC's public IPv6 address (AAAA) on DuckDNS, so
    /// devices with IPv6 at home reach it directly instead of through the
    /// router's NAT.
    pub ipv6: bool,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TlsStatus {
    /// `off`, `incomplete` (missing domain/token), `issuing`, `ready` or `error`.
    pub phase: &'static str,
    pub host: Option<String>,
    pub not_after: Option<i64>,
    pub renew_at: Option<i64>,
    pub staging: bool,
    pub error: Option<String>,
    /// Address DNS has for the name (DuckDNS's record, or the own domain's A record).
    pub duckdns_ip: Option<String>,
    /// IPv6 address DNS has for the name.
    pub duckdns_ipv6: Option<String>,
    /// The LAN name, when set, and the LAN address DuckDNS has for it.
    pub lan_host: Option<String>,
    pub lan_ip: Option<String>,
    #[serde(skip)]
    problems: Problems,
}

/// What is wrong now, by what it is about, so one success only clears its own.
#[derive(Debug, Clone, Default, PartialEq)]
struct Problems {
    certificate: Option<String>,
    address: Option<String>,
    lan: Option<String>,
}

impl Problems {
    fn first(&self) -> Option<String> {
        let p = self.certificate.as_ref().or(self.address.as_ref());
        p.or(self.lan.as_ref()).cloned()
    }
}

pub type Notify = Arc<dyn Fn() + Send + Sync>;
pub type IpSource = Arc<dyn Fn() -> Option<IpAddr> + Send + Sync>;

struct Running {
    request: TlsRequest,
    task: JoinHandle<()>,
    renew: mpsc::UnboundedSender<()>,
}

pub struct TlsManager {
    acme_dir: PathBuf,
    store: CertStore,
    status: RwLock<TlsStatus>,
    running: Mutex<Option<Running>>,
}

impl TlsManager {
    pub fn new(acme_dir: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            acme_dir,
            store: Arc::default(),
            status: RwLock::new(TlsStatus {
                phase: "off",
                ..Default::default()
            }),
            running: Mutex::new(None),
        })
    }

    pub fn store(&self) -> CertStore {
        self.store.clone()
    }

    pub fn current(&self) -> Option<Arc<CertBundle>> {
        self.store.read().clone()
    }

    pub fn status(&self) -> TlsStatus {
        self.status.read().clone()
    }

    /// Start, restart or stop the certificate task so it matches `request`.
    /// `incomplete` marks TLS as switched on but missing a domain or token.
    pub fn apply(
        self: &Arc<Self>,
        request: Option<TlsRequest>,
        incomplete: Option<String>,
        ip: IpSource,
        notify: Notify,
    ) {
        let mut running = self.running.lock();
        if let (Some(req), Some(r)) = (&request, running.as_ref()) {
            if &r.request == req {
                return;
            }
        }
        if let Some(r) = running.take() {
            r.task.abort();
        }
        let Some(request) = request else {
            let had_cert = self.store.write().take().is_some();
            let status = match incomplete {
                Some(msg) => TlsStatus {
                    phase: "incomplete",
                    error: Some(msg),
                    ..Default::default()
                },
                None => TlsStatus {
                    phase: "off",
                    ..Default::default()
                },
            };
            let changed = *self.status.read() != status;
            *self.status.write() = status;
            if had_cert || changed {
                drop(running);
                notify();
            }
            return;
        };
        // A different name or environment invalidates the published certificate.
        let keep = self
            .store
            .read()
            .as_ref()
            .is_some_and(|b| b.host == request.validation.host() && b.staging == request.staging);
        if !keep {
            self.store.write().take();
        }
        *self.status.write() = TlsStatus {
            phase: "issuing",
            host: Some(request.validation.host()),
            staging: request.staging,
            lan_host: request.validation.lan().map(DuckDns::fqdn),
            ..Default::default()
        };
        // Publish a still-valid cached certificate right away so services
        // started in the same reconcile already use it.
        let opts = self.options(&request);
        if self.store.read().is_none() {
            if let Some(cached) = acme::load_cached(&opts) {
                if acme::unix_now() < cached.not_after
                    && self.install(&cached, request.staging).is_ok()
                {
                    self.set_status(|s| s.phase = "ready");
                }
            }
        } else {
            let wanted = opts.names();
            let ready = self.store.read().as_ref().is_some_and(|b| {
                let now = acme::unix_now();
                now < b.not_after
                    && !acme::needs_renewal(b.not_before, b.not_after, now)
                    && acme::names_covered(&b.names, &wanted)
            });
            if ready {
                self.set_status(|s| s.phase = "ready");
            }
        }
        let (tx, rx) = mpsc::unbounded_channel();
        let me = self.clone();
        let req = request.clone();
        let task = tokio::spawn(async move { me.run(req, rx, ip, notify).await });
        *running = Some(Running {
            request,
            task,
            renew: tx,
        });
    }

    pub fn renew_now(&self) -> Result<(), String> {
        match self.running.lock().as_ref() {
            Some(r) => r
                .renew
                .send(())
                .map_err(|_| "certificate task stopped".into()),
            None => Err("TLS is not enabled".into()),
        }
    }

    fn set_status(&self, f: impl FnOnce(&mut TlsStatus)) {
        let mut s = self.status.write();
        f(&mut s);
        if let Some(b) = self.store.read().as_ref() {
            s.host = Some(b.host.clone());
            s.not_after = Some(b.not_after);
            s.renew_at = Some(b.not_before + (b.not_after - b.not_before) / 2);
            s.staging = b.staging;
        }
        s.error = s.problems.first().filter(|_| s.phase != "issuing");
    }

    fn install(&self, cert: &IssuedCert, staging: bool) -> Result<bool, String> {
        let next = bundle(cert, staging)?;
        let changed = self
            .store
            .read()
            .as_ref()
            .map(|b| b.fingerprint != next.fingerprint)
            .unwrap_or(true);
        if changed {
            *self.store.write() = Some(Arc::new(next));
        }
        Ok(changed)
    }

    fn options(&self, req: &TlsRequest) -> AcmeOptions {
        AcmeOptions {
            dir: self.acme_dir.clone(),
            staging: req.staging,
            email: req.email.clone(),
            validation: req.validation.clone(),
            duckdns_api: None,
            directory: None,
            http01_port: None,
        }
    }

    async fn run(
        self: Arc<Self>,
        req: TlsRequest,
        mut renew: mpsc::UnboundedReceiver<()>,
        ip: IpSource,
        notify: Notify,
    ) {
        let opts = self.options(&req);
        let host = req.validation.host();
        if let Some(b) = self.current() {
            info!(%host, not_after = b.not_after, "using cached certificate");
        }
        notify();

        self.refresh_ip(&opts, &ip, req.ipv6).await;
        let mut lan_ip = self.refresh_lan_ip(&opts, None).await;
        notify();

        let wanted_names = opts.names();
        let mut failed = false;
        let mut force = false;
        let mut retry_at: i64 = 0;
        let mut ip_tick = tokio::time::interval(acme::DUCKDNS_IP_REFRESH);
        ip_tick.tick().await;
        loop {
            let now = acme::unix_now();
            let due = force
                || (now >= retry_at
                    && (failed || self.current().is_none_or(|b| {
                        acme::needs_renewal(b.not_before, b.not_after, now)
                            || !acme::names_covered(&b.names, &wanted_names)
                    })));
            if due {
                self.set_status(|s| {
                    s.phase = "issuing";
                    s.problems.certificate = None;
                });
                notify();
                match acme::load_or_issue_with_error(&opts, force).await {
                    Ok((cert, renewal_err)) => match self.install(&cert, req.staging) {
                        Ok(changed) => {
                            if changed {
                                info!(%host, not_after = cert.not_after, "certificate active");
                            }
                            if let Some(e) = renewal_err {
                                failed = true;
                                self.set_status(|s| {
                                    s.phase = "ready";
                                    s.problems.certificate = Some(e);
                                });
                            } else {
                                failed = false;
                                self.set_status(|s| {
                                    s.phase = "ready";
                                    s.problems.certificate = None;
                                });
                            }
                        }
                        Err(e) => {
                            warn!(error = %e, "certificate could not be loaded");
                            failed = true;
                            self.set_status(|s| {
                                s.phase = "error";
                                s.problems.certificate = Some(e);
                            });
                        }
                    },
                    Err(e) => {
                        warn!(error = %e, "certificate issuance failed");
                        failed = true;
                        let has_cert = self.current().is_some();
                        self.set_status(|s| {
                            s.phase = if has_cert { "ready" } else { "error" };
                            s.problems.certificate = Some(e);
                        });
                    }
                }
                force = false;
                retry_at = if failed {
                    acme::unix_now() + acme::RETRY_AFTER_FAILURE.as_secs() as i64
                } else {
                    0
                };
                notify();
            }

            let delay = match self.current() {
                Some(b) => acme::next_check_delay(
                    &IssuedCert {
                        host: String::new(),
                        names: Vec::new(),
                        cert_pem: String::new(),
                        key_pem: String::new(),
                        not_before: b.not_before,
                        not_after: b.not_after,
                    },
                    acme::unix_now(),
                    failed,
                ),
                None => acme::RETRY_AFTER_FAILURE,
            };
            tokio::select! {
                _ = tokio::time::sleep(delay) => {}
                _ = ip_tick.tick() => {
                    self.refresh_ip(&opts, &ip, req.ipv6).await;
                    lan_ip = self.refresh_lan_ip(&opts, lan_ip).await;
                    notify();
                }
                msg = renew.recv() => {
                    if msg.is_none() { return; }
                    force = true;
                }
            }
        }
    }

    /// Point the LAN name at this PC's LAN IPv4 when it differs from `last`
    /// (what DuckDNS was last given). Returns the address on record.
    async fn refresh_lan_ip(&self, opts: &AcmeOptions, last: Option<Ipv4Addr>) -> Option<Ipv4Addr> {
        let lan = opts.validation.lan()?;
        let Some(now) = crate::net::ip::primary_lan_ipv4() else {
            return last;
        };
        if last == Some(now) {
            return last;
        }
        match acme::duckdns_set_ip(opts.duckdns_api(), lan, Some(IpAddr::V4(now)), None).await {
            Ok(recorded) => {
                self.set_status(|s| {
                    s.lan_ip = recorded.ip.map(|i| i.to_string());
                    s.problems.lan = None;
                });
                Some(now)
            }
            Err(e) => {
                warn!(error = %e, "DuckDNS LAN address update failed");
                self.set_status(|s| s.problems.lan = Some(format!("LAN name: {e}")));
                last
            }
        }
    }

    async fn refresh_ip(&self, opts: &AcmeOptions, ip: &IpSource, ipv6: bool) {
        let duck = match &opts.validation {
            Validation::DuckDns { duck, .. } => duck,
            // The user keeps their domain's DNS; show where it points.
            Validation::Http { domain } => {
                let found = acme::resolve_public(domain).await;
                let v4 = found.iter().find(|a| a.is_ipv4()).map(|a| a.to_string());
                let v6 = found.iter().find(|a| a.is_ipv6()).map(|a| a.to_string());
                let unresolved = format!(
                    "{domain} doesn't resolve yet: add an A record for it (or a CNAME to your DuckDNS name) at your domain's DNS"
                );
                let missing = found.is_empty();
                return self.set_status(|s| {
                    s.duckdns_ip = v4;
                    s.duckdns_ipv6 = v6;
                    s.problems.address = missing.then_some(unresolved);
                });
            }
        };
        let v6 = if ipv6 {
            crate::net::ip::global_ipv6()
        } else {
            None
        };
        match acme::duckdns_set_ip(opts.duckdns_api(), duck, ip(), v6).await {
            Ok(recorded) => self.set_status(|s| {
                s.duckdns_ip = recorded.ip.map(|i| i.to_string());
                s.duckdns_ipv6 = recorded.ipv6.map(|i| i.to_string());
                s.problems.address = None;
            }),
            Err(e) => {
                warn!(error = %e, "DuckDNS address update failed");
                self.set_status(|s| s.problems.address = Some(e));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_config_from_self_signed() {
        let params = rcgen::CertificateParams::new(vec!["example.duckdns.org".into()]).unwrap();
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        assert!(server_config(&cert.pem(), &key.serialize_pem()).is_ok());
        assert!(server_config("", &key.serialize_pem()).is_err());
    }

    #[test]
    fn a_problem_goes_when_its_own_cause_does() {
        let tls = TlsManager::new(PathBuf::new());
        let error = || tls.status().error;
        tls.set_status(|s| {
            s.phase = "issuing";
            s.problems.address = Some("dns".into());
        });
        assert_eq!(error(), None, "not while a certificate is on its way");
        tls.set_status(|s| {
            s.phase = "ready";
            s.problems.certificate = Some("renewal".into());
        });
        assert_eq!(error().as_deref(), Some("renewal"));
        tls.set_status(|s| s.problems.address = None);
        assert_eq!(error().as_deref(), Some("renewal"), "a working address says nothing about it");
        tls.set_status(|s| s.problems.lan = Some("lan".into()));
        tls.set_status(|s| s.problems.certificate = None);
        assert_eq!(error().as_deref(), Some("lan"));
        tls.set_status(|s| s.problems.lan = None);
        assert_eq!(error(), None);
    }
}
