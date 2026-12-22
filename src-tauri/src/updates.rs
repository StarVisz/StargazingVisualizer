//! Versionsabfrage gegen GitHub Releases, nur auf Klick des Nutzers.
//!
//! Eine einzelne unauthentifizierte GET-Anfrage mit allgemeinem User-Agent, ohne weitere Angaben. Die Adresse der
//! Release-Seite wird nie aus der Antwort übernommen, sondern aus der geprüften Versionsnummer selbst gebaut.

use crate::error::AppError;
use crate::net;
use serde::{Deserialize, Serialize};
use std::fmt;
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

const RELEASES_URL: &str = "https://api.github.com/repos/StarVisz/StargazingVisualizer/releases?per_page=30";
const RELEASE_TAG_BASE: &str = "https://github.com/StarVisz/StargazingVisualizer/releases/tag/v";
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    /// Diese App, zum Beispiel `1.0.0`.
    pub current: String,
    /// Neueste veröffentlichte Fassung, `None`: noch keine veröffentlicht.
    pub latest: Option<String>,
    pub newer: bool,
    /// Seite des Release, nur wenn `newer`.
    pub url: Option<String>,
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Version {
    major: u32,
    minor: u32,
    patch: u32,
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[tauri::command]
pub fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

#[tauri::command]
pub async fn check_update() -> Result<UpdateInfo, AppError> {
    if net::is_offline_env() {
        return Err(net::offline_error());
    }
    let current = env!("CARGO_PKG_VERSION");
    let client = net::quick_client()?;
    let response = client
        .get(RELEASES_URL)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(net::offline)?;

    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        let current_version = parse_version(current)
            .ok_or_else(|| AppError::message("Eigene Versionsnummer ist ungültig."))?;
        return Ok(build_info(current_version, None));
    }
    if matches!(status, reqwest::StatusCode::FORBIDDEN | reqwest::StatusCode::TOO_MANY_REQUESTS) {
        return Err(AppError::message(
            "GitHub nimmt gerade keine Anfragen an. Versuch es später noch einmal.",
        ));
    }
    let mut response = response.error_for_status().map_err(net::offline)?;

    if response.content_length().is_some_and(|len| len > MAX_RESPONSE_BYTES as u64) {
        return Err(AppError::message("Antwort von GitHub ist zu groß."));
    }
    let initial = response
        .content_length()
        .and_then(|len| usize::try_from(len).ok())
        .map_or(0, |len| len.min(64 * 1024));
    let mut body = Vec::with_capacity(initial);
    while let Some(chunk) = response.chunk().await.map_err(net::offline)? {
        if body.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err(AppError::message("Antwort von GitHub ist zu groß."));
        }
        body.extend_from_slice(&chunk);
    }
    evaluate(current, &body)
}

/// Öffnet die Release-Seite einer geprüften Fassung im Browser. Andere Angaben werden abgelehnt.
#[tauri::command]
pub fn open_update_page(app: AppHandle, version: String) -> Result<(), AppError> {
    let url = release_url(&version).ok_or_else(|| AppError::message("Ungültige Versionsnummer."))?;
    app.opener().open_url(url, None::<&str>).map_err(|error| AppError::message(error.to_string()))
}

/// Reine Auswertung der Antwort, damit sie ohne Netz testbar ist.
fn evaluate(current: &str, body: &[u8]) -> Result<UpdateInfo, AppError> {
    let current_version = parse_version(current)
        .ok_or_else(|| AppError::message("Eigene Versionsnummer ist ungültig."))?;
    let releases: Vec<GitHubRelease> = serde_json::from_slice(body)
        .map_err(|_| AppError::message("Antwort von GitHub ist nicht lesbar."))?;

    let latest = releases
        .into_iter()
        .filter(|release| !release.draft && !release.prerelease)
        .filter_map(|release| parse_release_tag(&release.tag_name))
        .max();

    Ok(build_info(current_version, latest))
}

fn build_info(current: Version, latest: Option<Version>) -> UpdateInfo {
    let newer = latest.is_some_and(|version| version > current);
    let url = if newer { latest.map(tag_url) } else { None };
    UpdateInfo {
        current: current.to_string(),
        latest: latest.map(|version| version.to_string()),
        newer,
        url,
    }
}

fn tag_url(version: Version) -> String {
    format!("{RELEASE_TAG_BASE}{version}")
}

fn release_url(version: &str) -> Option<String> {
    parse_version(version).map(tag_url)
}

fn parse_release_tag(tag: &str) -> Option<Version> {
    parse_version(tag.strip_prefix('v')?)
}

fn parse_version(text: &str) -> Option<Version> {
    let mut parts = text.split('.');
    let major = parse_part(parts.next()?)?;
    let minor = parse_part(parts.next()?)?;
    let patch = parse_part(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some(Version { major, minor, patch })
}

fn parse_part(part: &str) -> Option<u32> {
    if part.is_empty()
        || (part.len() > 1 && part.starts_with('0'))
        || !part.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    part.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(tag: &str, draft: bool, prerelease: bool) -> serde_json::Value {
        json!({
            "tag_name": tag,
            "draft": draft,
            "prerelease": prerelease,
            "html_url": "https://evil.example/nicht-uebernehmen"
        })
    }

    fn eval(current: &str, items: serde_json::Value) -> UpdateInfo {
        evaluate(current, items.to_string().as_bytes()).expect("gültige Antwort")
    }

    #[test]
    fn app_version_matches_package_version_and_is_valid() {
        let version = app_version();
        assert_eq!(version, env!("CARGO_PKG_VERSION"));
        assert!(parse_version(&version).is_some(), "ungültige Paketversion: {version}");
    }

    #[test]
    fn evaluate_detects_newer_equal_and_older_releases_and_builds_url_itself() {
        let releases = json!([release("v1.2.3", false, false)]);

        assert_eq!(
            eval("1.0.0", releases.clone()),
            UpdateInfo {
                current: "1.0.0".to_owned(),
                latest: Some("1.2.3".to_owned()),
                newer: true,
                url: Some("https://github.com/StarVisz/StargazingVisualizer/releases/tag/v1.2.3".to_owned()),
            }
        );

        assert_eq!(
            eval("1.2.3", releases.clone()),
            UpdateInfo {
                current: "1.2.3".to_owned(),
                latest: Some("1.2.3".to_owned()),
                newer: false,
                url: None,
            }
        );

        assert_eq!(
            eval("2.0.0", releases),
            UpdateInfo {
                current: "2.0.0".to_owned(),
                latest: Some("1.2.3".to_owned()),
                newer: false,
                url: None,
            }
        );
    }

    #[test]
    fn evaluate_compares_numerically_and_picks_highest_version() {
        // Textvergleich würde `1.9.0` über `1.10.0` stellen; zudem steht das höchste nicht vorn.
        let releases = json!([
            release("v1.9.0", false, false),
            release("v1.2.0", false, false),
            release("v1.10.0", false, false),
            release("v1.9.9", false, false),
        ]);
        let info = eval("1.9.0", releases);
        assert_eq!(info.latest.as_deref(), Some("1.10.0"));
        assert!(info.newer);
        assert_eq!(
            info.url.as_deref(),
            Some("https://github.com/StarVisz/StargazingVisualizer/releases/tag/v1.10.0")
        );

        let patch_releases = json!([
            release("v1.9.9", false, false),
            release("v1.9.10", false, false),
        ]);
        let patch_info = eval("1.9.9", patch_releases);
        assert_eq!(patch_info.latest.as_deref(), Some("1.9.10"));
        assert!(patch_info.newer);
    }

    #[test]
    fn evaluate_ignores_data_packages_and_empty_list() {
        assert_eq!(
            eval("1.0.0", json!([])),
            UpdateInfo { current: "1.0.0".to_owned(), latest: None, newer: false, url: None }
        );

        let data_only = json!([
            release("himmel-1", false, false),
            release("karte-1", false, false),
            release("himmel-2", false, false),
        ]);
        assert_eq!(
            eval("1.0.0", data_only),
            UpdateInfo { current: "1.0.0".to_owned(), latest: None, newer: false, url: None }
        );

        let mixed = json!([
            release("himmel-1", false, false),
            release("v1.1.0", false, false),
            release("karte-1", false, false),
        ]);
        assert_eq!(eval("1.0.0", mixed).latest.as_deref(), Some("1.1.0"));
    }

    #[test]
    fn evaluate_skips_drafts_and_prereleases() {
        let only_unreleased = json!([
            release("v2.0.0", true, false),
            release("v3.0.0", false, true),
            release("v4.0.0", true, true),
        ]);
        assert_eq!(
            eval("1.0.0", only_unreleased),
            UpdateInfo { current: "1.0.0".to_owned(), latest: None, newer: false, url: None }
        );

        let mixed = json!([
            release("v2.0.0", true, false),
            release("v3.0.0", false, true),
            release("v1.1.0", false, false),
        ]);
        let info = eval("1.0.0", mixed);
        assert_eq!(info.latest.as_deref(), Some("1.1.0"));
        assert!(info.newer);
    }

    #[test]
    fn evaluate_skips_leading_zeros_and_invalid_tag_shapes() {
        let invalid_tags = json!([
            release("v01.2.3", false, false),
            release("v1.02.3", false, false),
            release("v1.2.03", false, false),
            release("v00.0.1", false, false),
            release("1.2.3", false, false),
            release("V1.2.3", false, false),
            release("v1.2", false, false),
            release("v1.2.3.4", false, false),
            release("v1.2.3-rc1", false, false),
            release("v1.2.3+build", false, false),
            release("v+1.2.3", false, false),
            release("v-1.2.3", false, false),
            release(" v1.2.3", false, false),
            release("v1.2.3 ", false, false),
        ]);
        assert_eq!(
            eval("1.0.0", invalid_tags),
            UpdateInfo { current: "1.0.0".to_owned(), latest: None, newer: false, url: None }
        );

        // Einzelne Nullen sind gültig (`0.0.0`, `0.1.0`).
        let zero_parts = json!([
            release("v0.0.0", false, false),
            release("v0.2.0", false, false),
        ]);
        let info = eval("0.1.0", zero_parts);
        assert_eq!(info.latest.as_deref(), Some("0.2.0"));
        assert!(info.newer);
    }

    #[test]
    fn evaluate_skips_huge_numbers_without_overflow() {
        let huge = json!([
            release("v4294967296.0.0", false, false),
            release("v18446744073709551615.0.0", false, false),
            release("v18446744073709551616.0.0", false, false),
            release("v999999999999999999999999999999.0.0", false, false),
            release("v1.99999999999999999999.0", false, false),
            release("v1.0.99999999999999999999", false, false),
        ]);
        assert_eq!(
            eval("1.0.0", huge),
            UpdateInfo { current: "1.0.0".to_owned(), latest: None, newer: false, url: None }
        );

        let mixed = json!([
            release("v999999999999999999999999999999.0.0", false, false),
            release("v1.2.0", false, false),
        ]);
        assert_eq!(eval("1.0.0", mixed).latest.as_deref(), Some("1.2.0"));
    }

    #[test]
    fn evaluate_rejects_non_json_and_wrong_structure() {
        let cases: &[&[u8]] = &[
            b"",
            b"kein json",
            b"<html>502 Bad Gateway</html>",
            b"[{",
            b"{}",
            b"{\"message\":\"Not Found\"}",
            b"null",
            b"42",
            b"\"v1.2.3\"",
            b"[null]",
            b"[123]",
            b"[\"v1.2.3\"]",
            b"[{}]",
            b"[{\"tag_name\":\"v1.2.3\"}]",
            b"[{\"tag_name\":123,\"draft\":false,\"prerelease\":false}]",
            b"[{\"tag_name\":null,\"draft\":false,\"prerelease\":false}]",
            b"[{\"tag_name\":\"v1.2.3\",\"draft\":\"false\",\"prerelease\":false}]",
            b"[{\"tag_name\":\"v1.2.3\",\"draft\":false,\"prerelease\":null}]",
        ];
        for bad in cases {
            assert!(
                evaluate("1.0.0", bad).is_err(),
                "fehlerhafte Antwort akzeptiert: {:?}",
                String::from_utf8_lossy(bad)
            );
        }

        assert!(evaluate("kaputt", b"[]").is_err());
    }

    #[test]
    fn release_url_validates_version_strictly() {
        assert_eq!(
            release_url("1.2.3").as_deref(),
            Some("https://github.com/StarVisz/StargazingVisualizer/releases/tag/v1.2.3")
        );
        assert_eq!(
            release_url("0.1.0").as_deref(),
            Some("https://github.com/StarVisz/StargazingVisualizer/releases/tag/v0.1.0")
        );
        for invalid in [
            "",
            "v1.2.3",
            "01.2.3",
            "1.02.3",
            "1.2.03",
            "1.2",
            "1.2.3.4",
            "1.2.3-rc1",
            "1.2.3/../../evil",
            "1.2.3?x=1",
            "1.2.3#frag",
            " 1.2.3",
            "1.2.3 ",
            "https://github.com/StarVisz/StargazingVisualizer",
            "99999999999999999999.0.0",
        ] {
            assert!(release_url(invalid).is_none(), "ungültige Version akzeptiert: {invalid:?}");
        }
    }
}
