//! Tägliche Sicherung des Index. Er enthält Dinge, die sich nicht neu einlesen lassen:
//! Notizen, Anzeigenamen, festgelegte Hauptbilder und später die Archivorte.

use astro_index::{IndexError, Library};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const KEEP: usize = 7;

/// Legt höchstens eine Sicherung je Tag an und behält die letzten sieben.
pub fn daily_backup(library: &Library, folder: &Path, now: SystemTime) -> Result<(), IndexError> {
    let target = folder.join(backup_name(now));
    if target.exists() {
        return Ok(());
    }
    library.backup_to(&target)?;

    let Ok(entries) = std::fs::read_dir(folder) else { return Ok(()) };
    let names = entries.flatten().filter_map(|entry| entry.file_name().into_string().ok()).collect();
    for name in outdated(names) {
        let _ = std::fs::remove_file(folder.join(name));
    }
    Ok(())
}

/// Eine Sicherung je Tag, deshalb steht nur das Datum im Namen.
fn backup_name(now: SystemTime) -> String {
    let days = now.duration_since(UNIX_EPOCH).map_or(0, |age| age.as_secs() / 86_400);
    format!("index-{}.db", iso_date(days))
}

/// Was von den Dateien im Ordner weg kann: alle täglichen Sicherungen bis auf die jüngsten sieben. Eine selbst angelegte
/// wie `index-vor-umbau.db` bleibt immer und nimmt auch keiner täglichen den Platz.
fn outdated(names: Vec<String>) -> Vec<String> {
    let mut backups: Vec<String> = names.into_iter().filter(|name| is_daily(name)).collect();
    // Der Name enthält das Datum, alphabetisch ist also zeitlich.
    backups.sort();
    backups.truncate(backups.len().saturating_sub(KEEP));
    backups
}

/// `index-JJJJ-MM-TT.db`, genau wie [`backup_name`] sie nennt.
fn is_daily(name: &str) -> bool {
    name.strip_prefix("index-").and_then(|rest| rest.strip_suffix(".db")).is_some_and(|date| {
        date.len() == 10
            && date
                .bytes()
                .enumerate()
                .all(|(at, byte)| if at == 4 || at == 7 { byte == b'-' } else { byte.is_ascii_digit() })
    })
}

/// Tage seit 1970 als `JJJJ-MM-TT` (Verfahren von Howard Hinnant).
fn iso_date(days: u64) -> String {
    let shifted = days + 719_468;
    let era = shifted / 146_097;
    let day_of_era = shifted % 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn dates_are_correct_across_leap_years() {
        for (days, expected) in
            [(0, "1970-01-01"), (11_016, "2000-02-29"), (11_017, "2000-03-01"), (20_798, "2026-12-11")]
        {
            assert_eq!(iso_date(days), expected);
        }
    }

    // Nur die Entscheidung, ohne Dateien: Ein Testprogramm, das Dateien anlegt, auflistet und löscht, hält der
    // Virenscanner für Schadsoftware und sperrt es.
    #[test]
    fn keeps_one_backup_per_day_and_seven_in_total() {
        let at = |day: u64, hour: u64| UNIX_EPOCH + Duration::from_secs((20_000 + day) * 86_400 + hour * 3600);
        assert_eq!(backup_name(at(3, 1)), backup_name(at(3, 20)));

        let mut names: Vec<String> = (0..10).map(|day| backup_name(at(day, 1))).collect();
        let own = [
            "eigene-datei.txt",
            "index.db",
            "index-vor-stand-6.db.alt",
            "index-1.db",
            "index-vor-umbau.db",
            "index-2024-10-04 (Kopie).db",
            "index-2024_10_04.db",
        ];
        names.extend(own.map(str::to_owned));
        names.reverse();
        assert_eq!(outdated(names), [backup_name(at(0, 1)), backup_name(at(1, 1)), backup_name(at(2, 1))]);
        assert!(outdated(vec![backup_name(at(0, 1))]).is_empty());
    }
}
