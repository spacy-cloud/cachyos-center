#![allow(clippy::unwrap_used)]
//! QA zu PR #6: `pacman_log::read_since` nach Rotation, Kürzung und Umschreiben.
//!
//! Nach der Nachprüfung gilt: Ein rotiertes, neu angelegtes, gekürztes oder umgeschriebenes
//! Log ist kein Beleg (`LogRead::Replaced`); weder alte noch fremde Transaktionen werden dem
//! Vorgang zugeordnet. Die Szenarien sind die des Testmanagers, die Erwartungen angepasst.

use std::io::Write;
use std::path::Path;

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

fn read(log: &Path, pos: &pacman_log::LogPosition) -> pacman_log::LogRead {
    pacman_log::read_since(log, pos).unwrap()
}

fn text_of(read: pacman_log::LogRead) -> String {
    match read {
        pacman_log::LogRead::Text { text, .. } => text,
        pacman_log::LogRead::Replaced => panic!("unexpectedly replaced"),
    }
}

#[test]
fn appended_lines_are_read_from_the_position() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    big_old_log(&log);
    let pos = pacman_log::position(&log);
    let mut f = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
    f.write_all(own_tx("completed").as_bytes()).unwrap();
    drop(f);
    let text = text_of(read(&log, &pos));
    let summary = summarize(&text);
    assert_eq!(summary.transactions.len(), 1, "{text}");
    assert_eq!(summary.transactions[0].upgraded, 1);
}

#[test]
fn rotation_with_a_new_file_is_no_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    big_old_log(&log);
    let pos = pacman_log::position(&log);
    // logrotate `create`: umbenennen, neue Datei, pacman schreibt hinein.
    std::fs::rename(&log, dir.path().join("pacman.log.1")).unwrap();
    std::fs::write(&log, own_tx("completed")).unwrap();
    assert_eq!(read(&log, &pos), pacman_log::LogRead::Replaced);
}

#[test]
fn copytruncate_is_no_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    big_old_log(&log);
    let pos = pacman_log::position(&log);
    // logrotate `copytruncate`: dieselbe Datei (Inode) wird auf 0 gekürzt.
    let f = std::fs::OpenOptions::new().write(true).open(&log).unwrap();
    f.set_len(0).unwrap();
    drop(f);
    let mut f = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
    f.write_all(own_tx("completed").as_bytes()).unwrap();
    drop(f);
    assert_eq!(read(&log, &pos), pacman_log::LogRead::Replaced);
}

#[test]
fn progress_watcher_stops_counting_after_rotation() {
    // Ablauf wie `spawn_progress_watcher`: wiederholtes Lesen ab der letzten Position.
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    big_old_log(&log);
    let mut pos = pacman_log::position(&log);
    let mut counted = 0usize;
    let mut replaced = false;
    for round in 0..4 {
        if round == 1 {
            std::fs::rename(&log, dir.path().join("pacman.log.1")).unwrap();
            std::fs::write(&log, own_tx("completed")).unwrap();
        }
        match read(&log, &pos) {
            pacman_log::LogRead::Text { text, next } => {
                pos = next;
                counted += pacman_log::parse_events(&text)
                    .iter()
                    .filter(|e| matches!(e.event, pacman_log::LogEvent::Upgraded(..)))
                    .count();
            }
            pacman_log::LogRead::Replaced => replaced = true,
        }
    }
    assert!(replaced);
    assert_eq!(
        counted, 0,
        "nothing from the new file is counted twice or at all"
    );
}

#[test]
fn partial_last_line_is_not_consumed() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    big_old_log(&log);
    let pos = pacman_log::position(&log);
    let mut f = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
    f.write_all(b"[2026-12-03T22:00:01+0100] [ALPM] transaction sta")
        .unwrap();
    drop(f);
    match read(&log, &pos) {
        pacman_log::LogRead::Text { text, next } => {
            assert_eq!(text, "");
            assert_eq!(
                next.offset, pos.offset,
                "a partial line must be read again later"
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn unicode_and_invalid_utf8_do_not_break_reading() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    big_old_log(&log);
    let pos = pacman_log::position(&log);
    let mut bytes =
        b"[2026-12-03T22:00:00+0100] [ALPM] installed \xff\xfe-\xc3\xa4 (1-1)\n".to_vec();
    bytes.extend_from_slice(own_tx("completed").as_bytes());
    let mut f = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
    f.write_all(&bytes).unwrap();
    drop(f);
    assert_eq!(summarize(&text_of(read(&log, &pos))).transactions.len(), 1);
}

#[test]
fn missing_log_is_an_error_not_a_panic() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("fehlt.log");
    assert!(pacman_log::read_since(&missing, &pacman_log::LogPosition::default()).is_err());
    assert_eq!(
        pacman_log::position(&missing),
        pacman_log::LogPosition::default()
    );
}

#[test]
fn rotation_is_detected_even_if_the_new_file_outgrew_the_offset() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    std::fs::write(&log, OLD_TX).unwrap();
    let pos = pacman_log::position(&log); // kleines Log, z. B. frisch rotiert
    std::fs::rename(&log, dir.path().join("pacman.log.1")).unwrap();
    // Die neue Datei ist bis zum Lesen schon länger als der alte Versatz.
    let mut text = own_tx("completed");
    for i in 0..20 {
        text.push_str(&format!(
            "[2026-12-03T22:00:04+0100] [ALPM-SCRIPTLET] hook {i}\n"
        ));
    }
    std::fs::write(&log, &text).unwrap();
    assert!(pacman_log::size(&log) > pos.offset);
    assert_eq!(read(&log, &pos), pacman_log::LogRead::Replaced);
}

#[test]
fn rewritten_shorter_log_does_not_count_old_transactions() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    big_old_log(&log);
    let pos = pacman_log::position(&log);
    // Jemand filtert das Log (z. B. `sed -i`), es wird kürzer, die alten Einträge bleiben.
    let mut text = String::new();
    for _ in 0..150 {
        text.push_str(OLD_TX);
    }
    text.push_str(&own_tx("failed"));
    std::fs::write(&log, &text).unwrap();
    assert_eq!(read(&log, &pos), pacman_log::LogRead::Replaced);
}

#[test]
fn shrunk_log_larger_than_the_read_limit_is_no_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    // Altes Log: 12 MiB; neues (gefiltertes) Log: 9 MiB alte Einträge + eigene, fehlgeschlagene Transaktion.
    let mut f = std::fs::File::create(&log).unwrap();
    while pacman_log::size(&log) < 12 * 1024 * 1024 {
        f.write_all(OLD_TX.as_bytes()).unwrap();
        f.flush().unwrap();
    }
    drop(f);
    let pos = pacman_log::position(&log);
    let mut f = std::fs::File::create(&log).unwrap();
    while pacman_log::size(&log) < 9 * 1024 * 1024 {
        f.write_all(OLD_TX.as_bytes()).unwrap();
        f.flush().unwrap();
    }
    f.write_all(own_tx("failed").as_bytes()).unwrap();
    drop(f);
    assert_eq!(read(&log, &pos), pacman_log::LogRead::Replaced);
}
