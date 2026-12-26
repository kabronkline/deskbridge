//! Shared TLS root certificate store & connectors.
//!
//! Combines `webpki-roots` (Mozilla's curated CA bundle) with OS native roots
//! (`rustls-native-certs`). This prevents `DB-2002` TLS verification failures on
//! fresh Windows 11 / Windows Sandbox images that have not yet populated Windows
//! Update CTL intermediate/root certificates (e.g. Google Trust Services WE1 / GlobalSign R4),
//! while also honoring corporate/enterprise CAs installed in the Windows store.

use rustls::{ClientConfig, RootCertStore};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio_tungstenite::Connector;

static SHARED_TLS_CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();

/// Builds a `rustls::RootCertStore` seeded with `webpki-roots` and optionally OS native certs.
pub fn build_root_store(include_native: bool) -> RootCertStore {
    let mut store = RootCertStore::empty();
    store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    if include_native {
        let native = rustls_native_certs::load_native_certs();
        for cert in native.certs {
            let _ = store.add(cert);
        }
    }

    store
}

/// Returns the cached shared `rustls::ClientConfig` combining WebPKI and native OS roots.
pub fn shared_tls_config() -> Arc<ClientConfig> {
    Arc::clone(SHARED_TLS_CONFIG.get_or_init(|| {
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let store = build_root_store(true);
        let cfg = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("valid default rustls protocol versions")
            .with_root_certificates(store)
            .with_no_client_auth();
        Arc::new(cfg)
    }))
}

/// Returns a `tokio_tungstenite::Connector` backed by the shared TLS configuration.
pub fn ws_connector() -> Connector {
    Connector::Rustls(shared_tls_config())
}

/// Builds a `reqwest::Client` using the shared combined WebPKI + OS native TLS root store.
pub fn build_http_client(timeout: Duration) -> reqwest::Client {
    let mut tls = (*shared_tls_config()).clone();
    tls.alpn_protocols = vec![b"http/1.1".to_vec()];
    reqwest::Client::builder()
        .timeout(timeout)
        .use_preconfigured_tls(tls)
        .build()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webpki_roots_store_is_populated() {
        let store = build_root_store(false);
        assert!(
            store.len() >= 100,
            "Expected >= 100 WebPKI root certificates, got {}",
            store.len()
        );
    }

    #[test]
    fn shared_tls_config_initializes_cleanly() {
        let cfg = shared_tls_config();
        assert!(Arc::strong_count(&cfg) >= 2);
        let _client = build_http_client(Duration::from_secs(5));
    }
}
