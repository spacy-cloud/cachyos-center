#![allow(clippy::unwrap_used)]
//! QA zu PR #6, Nachprüfung (Kopf 4ab64f8): Randfälle von `pacman_log::read_since`
//! und `LogPosition` (Gerät/Inode + Versatz).
//!
//! Tests mit `#[ignore = "Befund ..."]` beschreiben das erwartete Verhalten und schlagen
//! auf diesem Stand fehl: `cargo test -p cachyos-center-packages --test qa6b_read_since
//! -- --ignored`.

use std::io::Write;
use std::path::Path;

use cachyos_center_packages::pacman_log::{self, LogPosition, LogRead};

const OLD_TX: &str = "[2026-11-01T10:00:00+0100] [PACMAN] Running 'pacman -S --noconfirm -- alt'\n\
[2026-11-01T10:00:01+0100] [ALPM] transaction started\n\
[2026-11-01T10:00:02+0100] [ALPM] installed alt (1-1)\n\
[2026-11-01T10:00:03+0100] [ALPM] transaction completed\n";

const FOREIGN_TX: &str = "[2026-12-03T22:10:00+0100] [PACMAN] Running 'pacman -S --noconfirm -- fremd'\n\
[2026-12-03T22:10:01+0100] [ALPM] transaction started\n\
[2026-12-03T22:10:02+0100] [ALPM] installed fremd (1-1)\n\
[2026-12-03T22:10:03+0100] [ALPM] transaction completed\n";

fn append(path: &Path, text: &str) {
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .unwrap();
    f.write_all(text.as_bytes()).unwrap();
}

fn transactions(read: &LogRead) -> usize {
    match read {
        LogRead::Text { text, .. } => pacman_log::summarize(&pacman_log::parse_events(text))
            .transactions
            .len(),
        LogRead::Replaced => 0,
    }
}

#[test]
fn log_created_during_the_operation_is_read_from_the_start() {
    // Kein Log beim Start (frisches System, Log gelöscht): pacman legt es an.
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    let pos = pacman_log::position(&log);
    assert_eq!(pos, LogPosition::default());
    append(&log, FOREIGN_TX);
    let read = pacman_log::read_since(&log, &pos).unwrap();
    assert_eq!(transactions(&read), 1, "{read:?}");
}

#[test]
fn identity_follows_a_symlink_and_detects_a_retargeted_link() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.log");
    let b = dir.path().join("b.log");
    std::fs::write(&a, OLD_TX).unwrap();
    std::fs::write(&b, format!("{OLD_TX}{OLD_TX}{FOREIGN_TX}")).unwrap();
    let link = dir.path().join("pacman.log");
    std::os::unix::fs::symlink(&a, &link).unwrap();
    let pos = pacman_log::position(&link);
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&b, &link).unwrap();
    assert_eq!(
        pacman_log::read_since(&link, &pos).unwrap(),
        LogRead::Replaced
    );
}

#[test]
fn large_growth_is_read_in_bounded_chunks_without_losing_lines() {
    // Speicher: pro Aufruf höchstens MAX_READ_BYTES; mehrere Aufrufe erfassen alles.
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    std::fs::write(&log, OLD_TX).unwrap();
    let mut pos = pacman_log::position(&log);
    let mut f = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
    let mut written = 0usize;
    let mut bytes = 0u64;
    while bytes < 2 * pacman_log::MAX_READ_BYTES + 12345 {
        f.write_all(FOREIGN_TX.as_bytes()).unwrap();
        bytes += FOREIGN_TX.len() as u64;
        written += 1;
    }
    drop(f);
    let mut seen = 0usize;
    let mut rounds = 0;
    loop {
        rounds += 1;
        match pacman_log::read_since(&log, &pos).unwrap() {
            LogRead::Text { text, next } => {
                assert!(text.len() as u64 <= pacman_log::MAX_READ_BYTES);
                if text.is_empty() {
                    break;
                }
                seen += text.matches("installed fremd").count();
                pos = next;
            }
            LogRead::Replaced => panic!("not replaced"),
        }
    }
    assert_eq!(seen, written);
    assert!(rounds >= 3);
}

#[test]
#[ignore = "Befund: copytruncate (gleicher Inode) bleibt unerkannt, sobald die Datei wieder über den Versatz gewachsen ist"]
fn copytruncate_then_regrow_beyond_the_offset_is_no_evidence() {
    // logrotate `copytruncate` behält den Inode. Wächst die gekürzte Datei bis zur
    // Auswertung (z. B. Neustart des Helpers Tage später, dazwischen manuelle
    // pacman-Läufe) wieder über den alten Versatz, sieht `read_since` dieselbe Datei
    // und liest ab einer beliebigen Stelle der neuen Einträge.
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    std::fs::write(&log, format!("{OLD_TX}{OLD_TX}")).unwrap();
    let pos = pacman_log::position(&log);
    let f = std::fs::OpenOptions::new().write(true).open(&log).unwrap();
    f.set_len(0).unwrap();
    drop(f);
    for _ in 0..5 {
        append(&log, FOREIGN_TX);
    }
    assert!(pacman_log::size(&log) > pos.offset);
    let read = pacman_log::read_since(&log, &pos).unwrap();
    assert_eq!(
        read,
        LogRead::Replaced,
        "truncated and regrown log was taken as the same file; {} foreign transaction(s) would be attributed",
        transactions(&read)
    );
}

#[test]
fn position_without_identity_only_detects_truncation() {
    // Altes Journal (vor 4ab64f8): keine Identität. Dokumentiert die Grenze: eine neue,
    // längere Datei wird ab dem alten Versatz gelesen.
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    std::fs::write(&log, OLD_TX).unwrap();
    let old = LogPosition {
        offset: pacman_log::size(&log),
        file: None,
    };
    std::fs::rename(&log, dir.path().join("pacman.log.1")).unwrap();
    std::fs::write(&log, format!("{FOREIGN_TX}{FOREIGN_TX}")).unwrap();
    assert!(matches!(
        pacman_log::read_since(&log, &old).unwrap(),
        LogRead::Text { .. }
    ));
}
