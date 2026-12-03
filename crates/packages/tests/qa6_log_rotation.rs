#![allow(clippy::unwrap_used)]
//! QA zu PR #6: `pacman_log::read_from` nach Rotation, Kürzung und Umschreiben.
//!
//! Die Tests ohne `#[ignore]` prüfen das zugesagte Verhalten und müssen bestehen.
//! Die Tests mit `#[ignore = "Befund ..."]` beschreiben das erwartete Verhalten in
//! Fällen, die die neue Logik nicht erkennt; sie schlagen auf dem Stand des PR fehl
//! (`cargo test -p cachyos-center-packages --test qa6_log_rotation -- --ignored`).

use std::io::Write;
use std::path::Path;

use cachyos_center_core::history::LogOutcome;
use cachyos_center_packages::pacman_log;

const OLD_TX: &str = "[2026-11-01T10:00:00+0100] [PACMAN] Running 'pacman -S --noconfirm -- alt'\n\
[2026-11-01T10:00:01+0100] [ALPM] transaction started\n\
[2026-11-01T10:00:02+0100] [ALPM] installed alt (1-1)\n\
[2026-11-01T10:00:03+0100] [ALPM] transaction completed\n";

fn own_tx(outcome: &str) -> String {
    format!(
        "[2026-12-03T22:00:00+0100] [PACMAN] Running 'pacman -Syu --noconfirm'\n\
[2026-12-03T22:00:00+0100] [PACMAN] starting full system upgrade\n\
[2026-12-03T22:00:01+0100] [ALPM] transaction started\n\
[2026-12-03T22:00:02+0100] [ALPM] upgraded neu (1-1 -> 2-1)\n\
[2026-12-03T22:00:03+0100] [ALPM] transaction {outcome}\n"
    )
}

/// Bisheriges Log, groß genug, dass der Versatz hinter dem Ende der neuen Datei liegt.
fn big_old_log(path: &Path) -> u64 {
    let mut text = String::new();
    for _ in 0..200 {
        text.push_str(OLD_TX);
    }
    std::fs::write(path, &text).unwrap();
    pacman_log::size(path)
}

fn summarize(text: &str) -> pacman_log::LogSummary {
    pacman_log::summarize(&pacman_log::parse_events(text))
}

#[test]
fn rotation_with_new_file_is_read_from_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    let offset = big_old_log(&log);
    // logrotate `create`: umbenennen, neue leere Datei, pacman schreibt hinein.
    std::fs::rename(&log, dir.path().join("pacman.log.1")).unwrap();
    std::fs::write(&log, own_tx("completed")).unwrap();

    let (text, next) = pacman_log::read_from(&log, offset).unwrap();
    let summary = summarize(&text);
    assert_eq!(summary.transactions.len(), 1, "{text}");
    assert_eq!(summary.transactions[0].outcome, LogOutcome::Completed);
    assert_eq!(summary.transactions[0].upgraded, 1);
    assert_eq!(next, pacman_log::size(&log));
}

#[test]
fn copytruncate_is_read_from_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    let offset = big_old_log(&log);
    // logrotate `copytruncate`: dieselbe Datei (Inode) wird auf 0 gekürzt.
    let f = std::fs::OpenOptions::new().write(true).open(&log).unwrap();
    f.set_len(0).unwrap();
    drop(f);
    let mut f = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
    f.write_all(own_tx("completed").as_bytes()).unwrap();
    drop(f);

    let (text, _) = pacman_log::read_from(&log, offset).unwrap();
    assert_eq!(summarize(&text).transactions.len(), 1, "{text}");
}

#[test]
fn progress_watcher_does_not_count_twice_after_rotation() {
    // Ablauf wie `spawn_progress_watcher`: wiederholtes Lesen ab dem letzten Versatz.
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    let mut pos = big_old_log(&log);
    let mut counted = 0usize;
    let poll = |pos: &mut u64| {
        let (text, next) = pacman_log::read_from(&log, *pos).unwrap();
        *pos = next;
        pacman_log::parse_events(&text)
            .iter()
            .filter(|e| matches!(e.event, pacman_log::LogEvent::Upgraded(..)))
            .count()
    };
    counted += poll(&mut pos);
    std::fs::rename(&log, dir.path().join("pacman.log.1")).unwrap();
    std::fs::write(&log, own_tx("completed")).unwrap();
    counted += poll(&mut pos);
    counted += poll(&mut pos);
    counted += poll(&mut pos);
    assert_eq!(counted, 1);
}

#[test]
fn partial_last_line_is_not_consumed() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    let offset = big_old_log(&log);
    std::fs::rename(&log, dir.path().join("pacman.log.1")).unwrap();
    std::fs::write(&log, "[2026-12-03T22:00:01+0100] [ALPM] transaction sta").unwrap();
    let (text, next) = pacman_log::read_from(&log, offset).unwrap();
    assert_eq!(text, "");
    assert_eq!(next, 0, "a partial line must be read again later");
}

#[test]
fn unicode_and_invalid_utf8_do_not_break_reading() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    let offset = big_old_log(&log);
    std::fs::rename(&log, dir.path().join("pacman.log.1")).unwrap();
    let mut bytes =
        b"[2026-12-03T22:00:00+0100] [ALPM] installed \xff\xfe-\xc3\xa4 (1-1)\n".to_vec();
    bytes.extend_from_slice(own_tx("completed").as_bytes());
    std::fs::write(&log, bytes).unwrap();
    let (text, _) = pacman_log::read_from(&log, offset).unwrap();
    assert_eq!(summarize(&text).transactions.len(), 1);
}

#[test]
fn missing_log_is_an_error_not_a_panic() {
    let dir = tempfile::tempdir().unwrap();
    assert!(pacman_log::read_from(&dir.path().join("fehlt.log"), 10).is_err());
    assert_eq!(pacman_log::size(&dir.path().join("fehlt.log")), 0);
}

// ---- Befunde: Fälle, die die Längenprüfung nicht erkennt ---------------------------

#[test]
#[ignore = "Befund: neue Datei wächst über den alten Versatz, Rotation bleibt unerkannt"]
fn rotation_is_detected_even_if_the_new_file_outgrew_the_offset() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    std::fs::write(&log, OLD_TX).unwrap();
    let offset = pacman_log::size(&log); // kleines Log, z. B. frisch rotiert
    std::fs::rename(&log, dir.path().join("pacman.log.1")).unwrap();
    // Die neue Datei ist bis zum Lesen schon länger als der alte Versatz.
    let mut text = own_tx("completed");
    for i in 0..20 {
        text.push_str(&format!(
            "[2026-12-03T22:00:04+0100] [ALPM-SCRIPTLET] hook {i}\n"
        ));
    }
    std::fs::write(&log, &text).unwrap();
    assert!(pacman_log::size(&log) > offset);

    let (read, _) = pacman_log::read_from(&log, offset).unwrap();
    let summary = summarize(&read);
    assert_eq!(
        summary.transactions.len(),
        1,
        "own transaction must be found after rotation; read only:\n{read}"
    );
}

#[test]
#[ignore = "Befund: umgeschriebenes (gefiltertes) Log wird als neu gewertet, alte Transaktionen zählen mit"]
fn rewritten_shorter_log_does_not_count_old_transactions() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    let offset = big_old_log(&log);
    // Jemand filtert das Log (z. B. `sed -i`), es wird kürzer, die alten Einträge bleiben.
    let mut text = String::new();
    for _ in 0..150 {
        text.push_str(OLD_TX);
    }
    text.push_str(&own_tx("failed"));
    std::fs::write(&log, &text).unwrap();
    assert!(pacman_log::size(&log) < offset);

    let (read, _) = pacman_log::read_from(&log, offset).unwrap();
    let summary = summarize(&read);
    assert!(
        summary.transactions.len() <= 1,
        "{} transactions counted as belonging to this operation",
        summary.transactions.len()
    );
}

#[test]
#[ignore = "Befund: Log über MAX_READ_BYTES wird nach Kürzung von vorn gelesen und endet mitten in alten Einträgen"]
fn shrunk_log_larger_than_the_read_limit_still_shows_the_newest_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    // Altes Log: 12 MiB; neues (gefiltertes) Log: 9 MiB alte Einträge + eigene, fehlgeschlagene Transaktion.
    let mut f = std::fs::File::create(&log).unwrap();
    while pacman_log::size(&log) < 12 * 1024 * 1024 {
        f.write_all(OLD_TX.as_bytes()).unwrap();
        f.flush().unwrap();
    }
    drop(f);
    let offset = pacman_log::size(&log);
    let mut f = std::fs::File::create(&log).unwrap();
    while pacman_log::size(&log) < 9 * 1024 * 1024 {
        f.write_all(OLD_TX.as_bytes()).unwrap();
        f.flush().unwrap();
    }
    f.write_all(own_tx("failed").as_bytes()).unwrap();
    drop(f);

    let (read, _) = pacman_log::read_from(&log, offset).unwrap();
    let last = summarize(&read).transactions.last().map(|t| t.outcome);
    assert_eq!(
        last,
        Some(LogOutcome::Failed),
        "the last transaction seen must be the own, failed one"
    );
}
