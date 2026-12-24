use std::net::{Ipv4Addr, Ipv6Addr};

pub mod acme;
pub mod ip;
pub mod proxy;
pub mod upnp;

#[cfg(test)]
pub mod testutil;

/// Where servers listen: every IPv4 address in the app, loopback in the test build. Listening beyond
/// loopback makes Windows Firewall ask about each newly named test binary, and
/// answering that needs administrator rights.
pub const LISTEN_V4: Ipv4Addr = if cfg!(test) { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED };
/// The same for IPv6.
pub const LISTEN_V6: Ipv6Addr = if cfg!(test) { Ipv6Addr::LOCALHOST } else { Ipv6Addr::UNSPECIFIED };

/// reqwest is built with rustls-*-no-provider, so a process-wide CryptoProvider
/// must exist before any client is built (even for plain-HTTP router calls).
pub fn install_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// Every reqwest client starts here so the crypto provider is always present.
pub fn client_builder() -> reqwest::ClientBuilder {
    install_crypto_provider();
    reqwest::Client::builder()
}
