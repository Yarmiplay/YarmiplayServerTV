//! Choose the certificate Jellyfin's HTTPS port presents: a user PEM pair,
//! the Network page Let's Encrypt certificate, or a self-signed fallback.

use crate::paths::{resolve_user_path, write_atomic};
use crate::tls::{server_config, CertBundle};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;

pub struct ChosenCert {
    pub bundle: Option<Arc<CertBundle>>,
    pub label: String,
    pub follow_acme: bool,
    pub warning: Option<String>,
}

fn self_signed(name: &str) -> Result<(String, String), String> {
    let mut params = rcgen::CertificateParams::new(vec![name.to_string()])
        .map_err(|e| format!("certificate params: {e}"))?;
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, name);
    let key = rcgen::KeyPair::generate().map_err(|e| format!("certificate key: {e}"))?;
    let cert = params
        .self_signed(&key)
        .map_err(|e| format!("self-signed certificate: {e}"))?;
    Ok((cert.pem(), key.serialize_pem()))
}

fn bundle_from_pem(name: &str, cert_pem: String, key_pem: String) -> Result<CertBundle, String> {
    Ok(CertBundle {
        host: name.to_string(),
        names: vec![name.to_string()],
        fingerprint: hex::encode(Sha256::digest(cert_pem.as_bytes())),
        config: server_config(&cert_pem, &key_pem)?,
        cert_pem,
        key_pem,
        not_before: 0,
        not_after: 0,
        staging: false,
    })
}

fn load_user(cert_path: &Path, key_path: &Path) -> Result<CertBundle, String> {
    let cert_pem = std::fs::read_to_string(cert_path)
        .map_err(|e| format!("certificate {}: {e}", cert_path.display()))?;
    let key_pem = std::fs::read_to_string(key_path)
        .map_err(|e| format!("private key {}: {e}", key_path.display()))?;
    let name = cert_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("jellyfin");
    bundle_from_pem(name, cert_pem, key_pem)
}

fn load_or_make_self_signed(dir: &Path, name: &str) -> Result<CertBundle, String> {
    let cert_path = dir.join("https-self-signed.pem");
    let key_path = dir.join("https-self-signed.key");
    let name_path = dir.join("https-self-signed.name");
    let saved = std::fs::read_to_string(&name_path).unwrap_or_default();
    if saved.trim() == name && cert_path.exists() && key_path.exists() {
        let cert_pem = std::fs::read_to_string(&cert_path).map_err(|e| e.to_string())?;
        let key_pem = std::fs::read_to_string(&key_path).map_err(|e| e.to_string())?;
        return bundle_from_pem(name, cert_pem, key_pem);
    }
    let (cert_pem, key_pem) = self_signed(name)?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    write_atomic(&cert_path, cert_pem.as_bytes())?;
    write_atomic(&key_path, key_pem.as_bytes())?;
    write_atomic(&name_path, name.as_bytes())?;
    bundle_from_pem(name, cert_pem, key_pem)
}

/// Pick a certificate for Jellyfin HTTPS.
///
/// Order: user PEM pair, Network page Let's Encrypt, persisted self-signed,
/// in-memory self-signed last resort.
pub fn choose(
    cert_path: &str,
    key_path: &str,
    acme: Option<Arc<CertBundle>>,
    name: &str,
    dir: &Path,
    data_dir: &Path,
    https_port: u16,
) -> ChosenCert {
    let cert_raw = cert_path.trim();
    let key_raw = key_path.trim();
    if !cert_raw.is_empty() || !key_raw.is_empty() {
        if cert_raw.is_empty() || key_raw.is_empty() {
            return fallback_after_user_error(
                acme,
                name,
                dir,
                https_port,
                "Both a certificate file and a key file are required".into(),
            );
        }
        let cert = resolve_user_path(data_dir, cert_raw);
        let key = resolve_user_path(data_dir, key_raw);
        match load_user(&cert, &key) {
            Ok(bundle) => {
                return ChosenCert {
                    label: format!(
                        "Jellyfin HTTPS on port {https_port} is using the certificate files you chose"
                    ),
                    bundle: Some(Arc::new(bundle)),
                    follow_acme: false,
                    warning: None,
                };
            }
            Err(e) => {
                return fallback_after_user_error(acme, name, dir, https_port, e);
            }
        }
    }
    if let Some(bundle) = acme {
        let staging = if bundle.staging { " (staging)" } else { "" };
        return ChosenCert {
            label: format!(
                "Jellyfin HTTPS on port {https_port} is using the Let's Encrypt certificate for {}{staging}",
                bundle.host
            ),
            bundle: Some(bundle),
            follow_acme: true,
            warning: None,
        };
    }
    self_signed_choice(name, dir, https_port, None)
}

fn fallback_after_user_error(
    acme: Option<Arc<CertBundle>>,
    name: &str,
    dir: &Path,
    https_port: u16,
    warning: String,
) -> ChosenCert {
    let mut chosen = if acme.is_some() {
        choose("", "", acme, name, dir, dir, https_port)
    } else {
        self_signed_choice(name, dir, https_port, None)
    };
    chosen.warning = Some(warning);
    chosen
}

fn self_signed_choice(
    name: &str,
    dir: &Path,
    https_port: u16,
    warning: Option<String>,
) -> ChosenCert {
    let name = if name.trim().is_empty() {
        "yarmiplayservertv.local"
    } else {
        name
    };
    match load_or_make_self_signed(dir, name) {
        Ok(bundle) => ChosenCert {
            label: format!(
                "Jellyfin HTTPS on port {https_port} is using a self-signed certificate for {name}. Browsers will warn until you trust it or a Let's Encrypt certificate is ready."
            ),
            bundle: Some(Arc::new(bundle)),
            follow_acme: false,
            warning,
        },
        Err(e) => {
            let fallback_name = "yarmiplayservertv.local";
            match self_signed(fallback_name).and_then(|(c, k)| bundle_from_pem(fallback_name, c, k)) {
                Ok(bundle) => ChosenCert {
                    label: format!(
                        "Jellyfin HTTPS on port {https_port} is using a temporary self-signed certificate for {fallback_name}"
                    ),
                    bundle: Some(Arc::new(bundle)),
                    follow_acme: false,
                    warning: Some(warning.unwrap_or(e)),
                },
                Err(e2) => ChosenCert {
                    bundle: None,
                    label: format!("Jellyfin HTTPS on port {https_port} has no certificate"),
                    follow_acme: false,
                    warning: Some(format!("{e}; {e2}")),
                },
            }
        }
    }
}

/// Bind `0.0.0.0:port` and drop it, so a later Jellyfin launch can report a
/// clear "already in use" error.
pub fn probe_http_port(port: u16) -> Result<(), String> {
    match std::net::TcpListener::bind((crate::net::LISTEN_V4, port)) {
        Ok(listener) => {
            drop(listener);
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => Err(format!(
            "EADDRINUSE: Jellyfin plain HTTP port {port} is already in use. Comfyplay Server cannot start Jellyfin while another program, including YarmiplayServerTV, is using that port. Stop the other program or pick another port."
        )),
        Err(e) => Err(format!("Jellyfin plain HTTP port {port}: {e}")),
    }
}

pub fn quiet_jellyfin_line(line: &str) -> bool {
    let Some(rest) = line.split("Error processing request: Token is required. URL ").nth(1) else {
        return false;
    };
    let path = rest.split_whitespace().next().unwrap_or("");
    let last = path.rsplit('/').next().unwrap_or("");
    last != "socket" && last != "embywebsocket"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_signed_is_reused_while_the_name_matches() {
        crate::net::install_crypto_provider();
        let dir = tempfile::tempdir().unwrap();
        let a = choose("", "", None, "media.local", dir.path(), dir.path(), 8920);
        assert!(a.bundle.is_some());
        assert!(a.label.contains("self-signed"));
        assert!(a.label.contains("8920"));
        let fp = a.bundle.as_ref().unwrap().fingerprint.clone();
        let b = choose("", "", None, "media.local", dir.path(), dir.path(), 8920);
        assert_eq!(b.bundle.unwrap().fingerprint, fp);
        let c = choose("", "", None, "other.local", dir.path(), dir.path(), 8920);
        assert_ne!(c.bundle.unwrap().fingerprint, fp);
    }

    #[test]
    fn user_cert_requires_both_files() {
        let dir = tempfile::tempdir().unwrap();
        let chosen = choose("cert.pem", "", None, "x", dir.path(), dir.path(), 8920);
        assert!(chosen.warning.unwrap().contains("Both"));
        assert!(chosen.bundle.is_some(), "falls back to self-signed");
    }

    #[test]
    fn port_probe_reports_addr_in_use() {
        let listener = std::net::TcpListener::bind((crate::net::LISTEN_V4, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let err = probe_http_port(port).unwrap_err();
        assert!(err.contains("already in use"));
        assert!(err.contains("YarmiplayServerTV"));
        assert!(err.contains(&port.to_string()));
    }

    #[test]
    fn noisy_token_probes_are_dropped_but_socket_errors_stay() {
        assert!(quiet_jellyfin_line(
            "Error processing request: Token is required. URL /foo/bar"
        ));
        assert!(!quiet_jellyfin_line(
            "Error processing request: Token is required. URL /socket"
        ));
        assert!(!quiet_jellyfin_line(
            "Error processing request: Token is required. URL /embywebsocket"
        ));
        assert!(!quiet_jellyfin_line("something else"));
    }
}
