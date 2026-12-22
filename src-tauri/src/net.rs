//! Einziger Weg der App ins Internet. Die Oberfläche darf laut Content-Security-Policy nicht selbst laden.
//!
//! Die Kennung im User-Agent ist allgemein und enthält keine persönlichen Daten. Nur Wikipedia bekommt zusätzlich die
//! Adresse des Projekts als Kontakt.

use crate::error::AppError;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const USER_AGENT: &str = concat!("StargazingVisualizer/", env!("CARGO_PKG_VERSION"));
const OFFLINE_MESSAGE: &str =
    "Keine Verbindung zum Internet. Die App funktioniert weiter, nur ohne diese Daten.";
/// Wikimedia verlangt eine Kontaktmöglichkeit und kann Programme ohne sie sperren:
/// <https://foundation.wikimedia.org/wiki/Policy:Wikimedia_Foundation_User-Agent_Policy>
const WIKIPEDIA_USER_AGENT: &str = concat!(
    "StargazingVisualizer/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/StarVisz/StargazingVisualizer)"
);

pub fn client() -> Result<reqwest::Client, AppError> {
    build(USER_AGENT, Duration::from_secs(15), Duration::from_secs(60), false)
}

/// Nur für Wikipedia. Alle anderen Dienste bekommen die Kennung ohne Kontakt. Gepackte Antworten verlangt die
/// <https://wikitech.wikimedia.org/wiki/Robot_policy>.
pub fn wikipedia_client() -> Result<reqwest::Client, AppError> {
    build(WIKIPEDIA_USER_AGENT, Duration::from_secs(15), Duration::from_secs(60), true)
}

/// Für viele kleine Anfragen wie Himmelskacheln: Ein Server, der nicht schnell antwortet, wird übersprungen.
pub fn quick_client() -> Result<reqwest::Client, AppError> {
    build(USER_AGENT, Duration::from_secs(5), Duration::from_secs(20), false)
}

/// `gzip` nimmt der Antwort die Größenangabe, deshalb nicht für Downloads mit Fortschritt.
fn build(user_agent: &str, connect: Duration, read: Duration, gzip: bool) -> Result<reqwest::Client, AppError> {
    reqwest::Client::builder()
        .user_agent(user_agent)
        .connect_timeout(connect)
        .read_timeout(read)
        .gzip(gzip)
        .build()
        .map_err(|error| AppError::message(format!("Netzwerk nicht verfügbar: {error}")))
}

pub(crate) fn is_offline_env() -> bool {
    std::env::var_os("STARGAZING_OFFLINE").is_some()
}

pub(crate) fn offline_error() -> AppError {
    AppError::message(OFFLINE_MESSAGE)
}

pub(crate) fn offline(error: reqwest::Error) -> AppError {
    if error.is_connect() || error.is_timeout() {
        offline_error()
    } else if let Some(status) = error.status() {
        AppError::message(format!("Der Server antwortet mit Fehler {}", status.as_u16()))
    } else {
        AppError::message(format!("Laden fehlgeschlagen: {error}"))
    }
}

/// Lädt `url` nach `target` und ersetzt die Datei erst, wenn die SHA-256-Prüfsumme stimmt. Bis dahin liegt der
/// Inhalt in `<target>.teil`, der bei Fehler oder Abbruch gelöscht wird. `progress` bekommt die geladenen Bytes.
pub async fn download_verified(
    client: &reqwest::Client,
    url: &str,
    target: &Path,
    sha256: &str,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64),
) -> Result<(), AppError> {
    let partial = target.with_extension("teil");
    let result = async {
        let mut response = client.get(url).send().await.and_then(|r| r.error_for_status()).map_err(offline)?;
        let mut file = std::fs::File::create(&partial)
            .map_err(|error| AppError::message(format!("{} nicht anlegbar: {error}", partial.display())))?;
        let mut hasher = Sha256::new();
        let mut done = 0u64;
        while let Some(chunk) = response.chunk().await.map_err(offline)? {
            if cancel.load(Ordering::Acquire) {
                return Err(AppError::message("Abgebrochen"));
            }
            hasher.update(&chunk);
            file.write_all(&chunk)
                .map_err(|error| AppError::message(format!("{} nicht schreibbar: {error}", partial.display())))?;
            done += chunk.len() as u64;
            progress(done);
        }
        file.sync_all().map_err(|error| AppError::message(error.to_string()))?;
        drop(file);
        let found: String = hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
        if !found.eq_ignore_ascii_case(sha256) {
            return Err(AppError::message(format!(
                "{}: Prüfsumme stimmt nicht, die Datei wurde verworfen",
                target.file_name().unwrap_or_default().to_string_lossy()
            )));
        }
        std::fs::rename(&partial, target)
            .map_err(|error| AppError::message(format!("{} nicht ersetzbar: {error}", target.display())))
    }
    .await;
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Die Debug-Ausgabe von `reqwest::Client` zeigt die Kopfzeilen, die jede Anfrage mitbekommt.
    fn headers(client: Result<reqwest::Client, AppError>) -> String {
        format!("{:?}", client.expect("Client"))
    }

    #[test]
    fn only_wikipedia_gets_a_contact() {
        let version = env!("CARGO_PKG_VERSION");
        // Der genaue Wortlaut schließt jeden Kontakt aus.
        assert_eq!(USER_AGENT, format!("StargazingVisualizer/{version}"));
        for general in [headers(client()), headers(quick_client())] {
            assert!(general.contains(USER_AGENT), "{general}");
            assert!(!general.contains("github"), "{general}");
        }
        let expected =
            format!("StargazingVisualizer/{version} (https://github.com/StarVisz/StargazingVisualizer)");
        assert_eq!(WIKIPEDIA_USER_AGENT, expected);
        assert!(headers(wikipedia_client()).contains(&expected));
    }
}
