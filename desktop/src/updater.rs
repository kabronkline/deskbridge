use crate::protocol::compare_semver;
use serde::Deserialize;
use std::cmp::Ordering;

#[derive(Debug, Clone)]
pub struct UpdateStatus {
    pub current_version: String,
    pub latest_version: String,
    pub min_version: String,
    pub update_available: bool,
    pub update_required: bool,
    pub download_url: String,
    #[allow(dead_code)]
    pub release_page_url: String,
}

impl Default for UpdateStatus {
    fn default() -> Self {
        let cur = env!("CARGO_PKG_VERSION").to_string();
        Self {
            current_version: cur.clone(),
            latest_version: cur.clone(),
            min_version: "1.0.0".to_string(),
            update_available: false,
            update_required: false,
            download_url: "https://support.kabronkline.com".to_string(),
            release_page_url: "https://github.com/kabronkline/deskbridge/releases"
                .to_string(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientVersionResponse {
    latest: Option<String>,
    min: Option<String>,
    release_page_url: Option<String>,
    downloads: Option<VersionDownloads>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VersionDownloads {
    mac_arm64: Option<String>,
    mac_x64: Option<String>,
    win_portable: Option<String>,
    #[serde(alias = "winInstaller")]
    win_setup: Option<String>,
}

pub async fn check_client_version(server_url: &str) -> Result<UpdateStatus, String> {
    if crate::autostart::is_store_packaged() {
        return Ok(UpdateStatus::default());
    }
    let base = server_url.trim_end_matches('/');
    let url = format!("{base}/api/client/version");
    let client = crate::tls::build_http_client(std::time::Duration::from_secs(12));

    let res = client.get(&url).send().await.map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status()));
    }
    let body: ClientVersionResponse = res.json().await.map_err(|e| e.to_string())?;
    let current = env!("CARGO_PKG_VERSION").to_string();
    let latest = body.latest.unwrap_or_else(|| current.clone());
    let min = body.min.unwrap_or_else(|| "1.0.0".to_string());

    let update_available = compare_semver(&current, &latest) == Ordering::Less;
    let update_required = compare_semver(&current, &min) == Ordering::Less;

    let dl_path = if cfg!(target_os = "windows") {
        if crate::autostart::is_installed_build() {
            body.downloads
                .as_ref()
                .and_then(|d| d.win_setup.as_deref().or(d.win_portable.as_deref()))
                .unwrap_or("/download/win")
        } else {
            body.downloads
                .as_ref()
                .and_then(|d| d.win_portable.as_deref())
                .unwrap_or("/download/win")
        }
    } else if cfg!(target_arch = "aarch64") {
        body.downloads
            .as_ref()
            .and_then(|d| d.mac_arm64.as_deref())
            .unwrap_or("/download/mac-arm64")
    } else {
        body.downloads
            .as_ref()
            .and_then(|d| d.mac_x64.as_deref())
            .unwrap_or("/download/mac-x64")
    };

    let download_url = if dl_path.starts_with("http://") || dl_path.starts_with("https://") {
        dl_path.to_string()
    } else {
        format!("{base}{dl_path}")
    };

    Ok(UpdateStatus {
        current_version: current,
        latest_version: latest,
        min_version: min,
        update_available,
        update_required,
        download_url,
        release_page_url: body
            .release_page_url
            .unwrap_or_else(|| format!("{base}/security")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_server_win_setup_and_portable_downloads() {
        let json = r#"{
            "latest": "1.5.0",
            "min": "1.2.0",
            "downloads": {
                "winSetup": "/download/win-setup",
                "winPortable": "/download/win-portable"
            }
        }"#;
        let parsed: ClientVersionResponse = serde_json::from_str(json).unwrap();
        let dl = parsed.downloads.unwrap();
        assert_eq!(dl.win_setup.as_deref(), Some("/download/win-setup"));
        assert_eq!(dl.win_portable.as_deref(), Some("/download/win-portable"));
    }
}
