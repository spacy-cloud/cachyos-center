#![allow(clippy::unwrap_used, clippy::cast_possible_truncation)]
//! QA zu PR #6, Schlussprüfung (Kopf 18de1e8): Fingerabdruck `LogPosition::tail`
//! (FNV-1a über die 256 Bytes vor dem Versatz).
//!
//! Geprüft: richtiger Wert bei Versatz 0, < 256, = 256 und > 256; keine Falsch-Positiven
//! beim normalen Anhängen (auch bei unvollständigen Zeilen, zerteilten UTF-8-Zeichen und
//! gleichzeitigem Schreiber); Erkennung von `copytruncate` und Inode-Wiederverwendung;
//! alte Positionen ohne Fingerabdruck; Kosten je Abfrage.

use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use cachyos_center_packages::pacman_log::{self, LogPosition, LogRead, TAIL_BYTES};

/// Unabhängige FNV-1a-64-Implementierung (Referenzwerte siehe `fnv1a_reference_values`).
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

fn append(path: &Path, bytes: &[u8]) {
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .unwrap();
    f.write_all(bytes).unwrap();
}

fn line(i: usize) -> String {
    // Mit Umlauten und einem 4-Byte-Zeichen, damit Teilschreibvorgänge UTF-8 zerteilen.
    format!(
        "[2026-12-04T00:{:02}:{:02}+0100] [ALPM] upgraded paket-ä-{i} (1-1 -> 2-1) 𝄞\n",
        i / 60 % 60,
        i % 60
    )
}

#[test]
fn fnv1a_reference_values() {
    // Bekannte Testvektoren von FNV-1a 64 Bit.
    assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    assert_eq!(fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
}

#[test]
fn tail_is_fnv1a_of_the_bytes_before_the_offset_at_all_sizes() {
    assert_eq!(TAIL_BYTES, 256);
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    let content: Vec<u8> = (0..1000u32).map(|i| (i * 7 % 251) as u8).collect();
    for len in [0usize, 1, 6, 255, 256, 257, 300, 1000] {
        std::fs::write(&log, &content[..len]).unwrap();
        let pos = pacman_log::position(&log);
        assert_eq!(pos.offset, len as u64);
        let from = len.saturating_sub(256);
        assert_eq!(
            pos.tail,
            Some(fnv1a(&content[from..len])),
            "Länge {len}: Fingerabdruck nicht über die letzten min(256, Länge) Bytes"
        );
    }
    // Sonderfall "foobar": Versatz 6 < 256, ganze Datei.
    std::fs::write(&log, b"foobar").unwrap();
    assert_eq!(pacman_log::position(&log).tail, Some(0x8594_4171_f739_67e8));
}

#[test]
fn missing_log_gives_no_identity_and_no_fingerprint() {
    let dir = tempfile::tempdir().unwrap();
    let pos = pacman_log::position(&dir.path().join("fehlt.log"));
    assert_eq!(pos, LogPosition::default());
}

#[test]
fn offset_zero_then_append_is_text() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    std::fs::write(&log, b"").unwrap();
    let pos = pacman_log::position(&log);
    assert_eq!(pos.offset, 0);
    assert_eq!(pos.tail, Some(fnv1a(b"")));
    append(&log, line(1).as_bytes());
    match pacman_log::read_since(&log, &pos).unwrap() {
        LogRead::Text { text, next } => {
            assert_eq!(text, line(1));
            assert_eq!(next.offset, line(1).len() as u64);
            assert_eq!(next.tail, Some(fnv1a(line(1).as_bytes())));
        }
        LogRead::Replaced => panic!("leeres Log plus Anhängen gilt als ersetzt"),
    }
}

#[test]
fn small_offset_copytruncate_and_regrow_is_replaced() {
    // Versatz < 256: copytruncate, danach anderer, längerer Inhalt im selben Inode.
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    std::fs::write(&log, line(1)).unwrap();
    let pos = pacman_log::position(&log);
    assert!(pos.offset < 256);
    let ino = pos.file;
    {
        let f = std::fs::OpenOptions::new().write(true).open(&log).unwrap();
        f.set_len(0).unwrap();
    }
    append(
        &log,
        format!("{}{}{}", line(2), line(3), line(4)).as_bytes(),
    );
    assert_eq!(
        pacman_log::position(&log).file,
        ino,
        "Inode muss gleich bleiben"
    );
    assert_eq!(
        pacman_log::read_since(&log, &pos).unwrap(),
        LogRead::Replaced
    );
}

/// Kernfrage der Schlussprüfung: kann normales Anhängen ein `Replaced` auslösen? pacman
/// schreibt Zeilen ggf. in Teilen; `next` zeigt dann hinter die letzte vollständige Zeile.
/// Hier wird in pseudozufälligen Stücken (1 bis 300 Bytes, zerteilt auch UTF-8-Zeichen)
/// geschrieben und nach jedem Stück gelesen. Kein einziges `Replaced`, kein Byte verloren.
#[test]
fn appending_in_partial_chunks_never_reports_replaced() {
    for start_len in [0usize, 10, 255, 256, 257, 5000] {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("pacman.log");
        // Vorhandener Inhalt, bei manchen Startlängen mit unvollständiger letzter Zeile.
        let prefix: Vec<u8> =
            (0..200).map(line).collect::<String>().into_bytes()[..start_len].to_vec();
        std::fs::write(&log, &prefix).unwrap();
        let mut pos = pacman_log::position(&log);
        let body: Vec<u8> = (1000..1400).map(line).collect::<String>().into_bytes();
        let mut seed: u64 = 0x2545_f491_4f6c_dd1d ^ start_len as u64;
        let mut written = 0;
        let mut collected = Vec::new();
        while written < body.len() {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let n = (1 + (seed % 300) as usize).min(body.len() - written);
            append(&log, &body[written..written + n]);
            written += n;
            match pacman_log::read_since(&log, &pos).unwrap() {
                LogRead::Text { text, next } => {
                    collected.extend_from_slice(text.as_bytes());
                    pos = next;
                }
                LogRead::Replaced => {
                    panic!("Falsch-Positiv nach {written} Bytes (Startlänge {start_len})")
                }
            }
        }
        // Gelesen wird ab dem Versatz; eine unvollständige Startzeile wird mitgelesen.
        let expected_from_offset = body.clone();
        assert_eq!(
            collected, expected_from_offset,
            "Startlänge {start_len}: Text nicht vollständig oder doppelt"
        );
    }
}

/// Gleichzeitiger Schreiber (wie pacman) und Leser (Fortschritts-Watcher), Leser ohne Pause.
#[test]
fn concurrent_writer_never_causes_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    std::fs::write(&log, (0..50).map(line).collect::<String>()).unwrap();
    let start = pacman_log::position(&log);
    let done = Arc::new(AtomicBool::new(false));
    let writer = {
        let log = log.clone();
        let done = Arc::clone(&done);
        std::thread::spawn(move || {
            let mut f = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
            let mut all = Vec::new();
            for i in 0..3000 {
                let l = line(i).into_bytes();
                let cut = 1 + i % (l.len() - 1);
                f.write_all(&l[..cut]).unwrap();
                f.write_all(&l[cut..]).unwrap();
                all.extend_from_slice(&l);
            }
            done.store(true, Ordering::SeqCst);
            all
        })
    };
    let mut pos = start;
    let mut collected = Vec::new();
    let mut reads = 0;
    loop {
        let finished = done.load(Ordering::SeqCst);
        match pacman_log::read_since(&log, &pos).unwrap() {
            LogRead::Text { text, next } => {
                collected.extend_from_slice(text.as_bytes());
                pos = next;
            }
            LogRead::Replaced => {
                panic!("Falsch-Positiv bei gleichzeitigem Schreiben nach {reads} Lesungen")
            }
        }
        reads += 1;
        if finished {
            break;
        }
    }
    let all = writer.join().unwrap();
    assert_eq!(collected, all);
    eprintln!("gleichzeitig: {reads} Lesungen ohne Falsch-Positiv");
}

#[test]
fn in_place_edit_inside_the_window_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    std::fs::write(&log, (0..40).map(line).collect::<String>()).unwrap();
    let pos = pacman_log::position(&log);
    append(&log, line(99).as_bytes());
    // Ein Byte 10 Bytes vor dem Versatz ändern, Länge gleich, Inode gleich.
    let mut f = std::fs::OpenOptions::new().write(true).open(&log).unwrap();
    f.seek(SeekFrom::Start(pos.offset - 10)).unwrap();
    f.write_all(b"X").unwrap();
    drop(f);
    assert_eq!(
        pacman_log::read_since(&log, &pos).unwrap(),
        LogRead::Replaced
    );
}

/// Dokumentierte Grenze: Änderungen vor dem 256-Byte-Fenster bei gleicher Länge bleiben
/// unerkannt. Kein Befund (das Log wird nicht umgeschrieben), nur festgehalten.
#[test]
fn in_place_edit_before_the_window_is_not_detected_documented_limit() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    std::fs::write(&log, (0..40).map(line).collect::<String>()).unwrap();
    let pos = pacman_log::position(&log);
    let mut f = std::fs::OpenOptions::new().write(true).open(&log).unwrap();
    f.seek(SeekFrom::Start(pos.offset - 257)).unwrap();
    f.write_all(b"X").unwrap();
    drop(f);
    assert!(matches!(
        pacman_log::read_since(&log, &pos).unwrap(),
        LogRead::Text { .. }
    ));
}

/// Inode-Wiederverwendung nachgebildet: gleiche Identität, gleiche Länge, anderer Inhalt.
#[test]
fn same_identity_with_different_content_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("alt.log");
    let log = dir.path().join("pacman.log");
    std::fs::write(&old, (100..140).map(line).collect::<String>()).unwrap();
    std::fs::write(&log, (200..240).map(line).collect::<String>()).unwrap();
    let old_pos = pacman_log::position(&old);
    let new_pos = pacman_log::position(&log);
    assert_eq!(old_pos.offset, new_pos.offset);
    let reused = LogPosition {
        offset: old_pos.offset,
        file: new_pos.file,
        tail: old_pos.tail,
    };
    append(&log, line(500).as_bytes());
    assert_eq!(
        pacman_log::read_since(&log, &reused).unwrap(),
        LogRead::Replaced
    );
}

#[test]
fn position_without_fingerprint_still_reads() {
    // Alte Journale: kein `tail`. Kein Vergleich, normales Lesen.
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    std::fs::write(&log, line(1)).unwrap();
    let mut pos = pacman_log::position(&log);
    pos.tail = None;
    append(&log, line(2).as_bytes());
    match pacman_log::read_since(&log, &pos).unwrap() {
        LogRead::Text { text, next } => {
            assert_eq!(text, line(2));
            assert!(
                next.tail.is_some(),
                "Folgeposition bekommt einen Fingerabdruck"
            );
        }
        LogRead::Replaced => panic!("alte Position ohne Fingerabdruck gilt als ersetzt"),
    }
}

/// Kosten je Fortschritts-Abfrage (alle 500 ms): `read_since` ohne neue Daten am Ende eines
/// 8-MiB-Logs, verglichen mit `read_from` (ohne Fingerabdruck). Nur grobe Obergrenze.
#[test]
fn cost_per_progress_query_is_small() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("pacman.log");
    let block: String = (0..1000).map(line).collect();
    let mut f = std::fs::File::create(&log).unwrap();
    while f.metadata().unwrap().len() < 8 * 1024 * 1024 {
        f.write_all(block.as_bytes()).unwrap();
    }
    drop(f);
    let pos = pacman_log::position(&log);
    let n = 5000;
    let t = Instant::now();
    for _ in 0..n {
        assert!(matches!(
            pacman_log::read_since(&log, &pos).unwrap(),
            LogRead::Text { .. }
        ));
    }
    let with_tail = t.elapsed() / n;
    let t = Instant::now();
    for _ in 0..n {
        let _ = pacman_log::read_from(&log, pos.offset).unwrap();
    }
    let without = t.elapsed() / n;
    eprintln!("je Abfrage: read_since {with_tail:?}, read_from {without:?}");
    assert!(with_tail < Duration::from_millis(2), "{with_tail:?}");
}
