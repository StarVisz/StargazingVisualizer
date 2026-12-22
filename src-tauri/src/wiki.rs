//! Kurztexte aus der deutschen Wikipedia, nur auf Klick geladen und danach im Index gemerkt.
//!
//! Inhalt steht unter CC BY-SA 4.0; die Oberfläche zeigt Quelle und Link.

use crate::error::AppError;
use crate::net;
use crate::state::AppState;
use astro_index::WikiEntry;
use serde::Serialize;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::Mutex as AsyncMutex;

const SUMMARY_URL: &str = "https://de.wikipedia.org/api/rest_v1/page/summary/";
const ARTICLE_PREFIX: &str = "https://de.wikipedia.org/wiki/";
/// Die Nutzungsbedingungen verlangen beim Weiterverwenden einen Link zum Lizenztext.
const LICENSE_URL: &str = "https://creativecommons.org/licenses/by-sa/4.0/deed.de";
/// Höchstens so viele Titel je Klick.
const MAX_QUERIES: usize = 4;
/// Die Wikimedia möchte Anfragen nacheinander. Wer schnell mehrere Objekte anklickt, wartet hier.
static ONE_AT_A_TIME: AsyncMutex<()> = AsyncMutex::const_new(());
/// Ein Text ohne eines dieser Wörter gehört nicht zu einem Himmelsobjekt (z. B. „B 352“ als Bundesstraße).
const SKY_WORDS: [&str; 14] = [
    "nebel", "galaxie", "stern", "lichtjahr", "parsec", "supernova", "astronom", "himmel", "haufen", "komet",
    "planet", "rektaszension", "deklination", "magnitude",
];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WikiSummary {
    title: String,
    extract: String,
    url: String,
    /// `true`, wenn der Text ohne Netz aus dem Index kam.
    cached: bool,
}

/// Erster passender Artikel zu den Titeln in `candidates` (wichtigster zuerst), `None`, wenn es keinen gibt.
#[tauri::command]
pub async fn wikipedia_summary(
    state: State<'_, AppState>,
    candidates: Vec<String>,
) -> Result<Option<WikiSummary>, AppError> {
    let _turn = ONE_AT_A_TIME.lock().await;
    let titles: Vec<&str> = candidates.iter().map(|c| c.trim()).filter(|c| !c.is_empty()).take(MAX_QUERIES).collect();
    let mut client = None;
    for (index, &candidate) in titles.iter().enumerate() {
        match state.library.wiki_cached(candidate)? {
            Some(Some(entry)) => return Ok(Some(summary(entry, true))),
            Some(None) => continue,
            None => {}
        }
        if client.is_none() {
            client = Some(net::wikipedia_client()?);
        }
        let Some(http) = client.as_ref() else { continue };
        let found = match fetch(http, candidate).await {
            Ok(found) => found,
            Err(error) => {
                // Ohne Netz hilft vielleicht ein Text, der früher unter einem späteren Titel gespeichert wurde.
                for later in &titles[index + 1..] {
                    if let Some(Some(entry)) = state.library.wiki_cached(later)? {
                        return Ok(Some(summary(entry, true)));
                    }
                }
                return Err(error);
            }
        };
        state.library.wiki_store(candidate, found.as_ref(), now_ms())?;
        if let Some(entry) = found {
            return Ok(Some(summary(entry, false)));
        }
    }
    Ok(None)
}

/// Öffnet einen Artikel der deutschen Wikipedia oder ihren Lizenztext im Browser. Andere Adressen werden abgelehnt.
#[tauri::command]
pub fn open_wikipedia(app: AppHandle, url: String) -> Result<(), AppError> {
    if !may_open(&url) {
        return Err(AppError::message("Nur Artikel der deutschen Wikipedia lassen sich öffnen"));
    }
    app.opener().open_url(url, None::<&str>).map_err(|error| AppError::message(error.to_string()))
}

fn may_open(url: &str) -> bool {
    url == LICENSE_URL || (url.starts_with(ARTICLE_PREFIX) && !url.chars().any(char::is_whitespace))
}

fn summary(entry: WikiEntry, cached: bool) -> WikiSummary {
    WikiSummary { title: entry.title, extract: entry.extract, url: entry.url, cached }
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(0))
}

async fn fetch(client: &reqwest::Client, title: &str) -> Result<Option<WikiEntry>, AppError> {
    let url = format!("{SUMMARY_URL}{}", encode_title(title));
    let response = client.get(&url).header("Accept", "application/json").send().await.map_err(net::offline)?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(AppError::message("Die Wikipedia nimmt gerade keine Anfragen an. Versuch es in ein paar Minuten noch einmal."));
    }
    let body = response.error_for_status().map_err(net::offline)?.bytes().await.map_err(net::offline)?;
    let json: serde_json::Value = serde_json::from_slice(&body)
        .map_err(|error| AppError::message(format!("Antwort der Wikipedia nicht lesbar: {error}")))?;
    Ok(parse_summary(&json))
}

/// Nur echte Artikel mit Text und astronomischem Bezug, keine Begriffsklärungen.
fn parse_summary(json: &serde_json::Value) -> Option<WikiEntry> {
    if json["type"].as_str() == Some("disambiguation") {
        return None;
    }
    let extract = json["extract"].as_str()?.trim();
    let title = json["titles"]["normalized"].as_str().or_else(|| json["title"].as_str())?;
    let url = json["content_urls"]["desktop"]["page"].as_str()?;
    let lower = extract.to_lowercase();
    let sky = SKY_WORDS.iter().any(|word| lower.contains(word));
    (!extract.is_empty() && sky && url.starts_with(ARTICLE_PREFIX)).then(|| WikiEntry {
        title: title.to_owned(),
        extract: extract.to_owned(),
        url: url.to_owned(),
    })
}

/// Leerzeichen werden zu `_`, alles außer unreservierten Zeichen wird prozentkodiert (UTF-8).
fn encode_title(title: &str) -> String {
    let mut out = String::new();
    for byte in title.trim().replace(' ', "_").bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn titles_are_encoded_for_the_address() {
        assert_eq!(encode_title("NGC 7000"), "NGC_7000");
        assert_eq!(encode_title("Pelikannebel"), "Pelikannebel");
        assert_eq!(encode_title("Größe/Test"), "Gr%C3%B6%C3%9Fe%2FTest");
    }

    #[test]
    fn only_articles_and_the_license_open() {
        assert!(may_open("https://de.wikipedia.org/wiki/Wega"));
        assert!(may_open(LICENSE_URL));
        assert!(!may_open("https://de.wikipedia.org/wiki/Wega 2"));
        assert!(!may_open("https://de.wikipedia.org.example/wiki/Wega"));
        assert!(!may_open("https://creativecommons.org/licenses/by-sa/4.0/x"));
    }

    #[test]
    fn only_astronomical_articles_count() {
        let page = |kind: &str, extract: &str| {
            json!({
                "type": kind,
                "title": "X",
                "titles": { "normalized": "Pelikannebel" },
                "extract": extract,
                "content_urls": { "desktop": { "page": "https://de.wikipedia.org/wiki/Pelikannebel" } }
            })
        };
        let found = parse_summary(&page("standard", "Der Pelikannebel ist ein Emissionsnebel im Sternbild Schwan."));
        assert_eq!(found.map(|entry| entry.title), Some("Pelikannebel".to_owned()));
        assert!(parse_summary(&page("disambiguation", "Nebel steht für …")).is_none());
        assert!(parse_summary(&page("standard", "Die Bundesstraße 352 verläuft in Bayern.")).is_none());
        assert!(parse_summary(&page("standard", "")).is_none());
    }
}
