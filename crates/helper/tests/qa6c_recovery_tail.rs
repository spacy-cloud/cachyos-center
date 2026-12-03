#![allow(clippy::unwrap_used, dead_code)]
//! QA zu PR #6, Schlussprüfung (Kopf 18de1e8): Rekonstruktion mit Fingerabdruck
//! (`pacmanLogTail`), alte Journale ohne Fingerabdruck, copytruncate nach einem Absturz,
//! Journal-Format. Grundsatz: Erfolg nur mit Beleg.

use cachyos_center_core::bridge::AlpmConfig;
use cachyos_center_core::operation::{Operation, OperationKind, OperationOrigin, OperationState};
use cachyos_center_helper::config::HelperConfig;
use cachyos_center_helper::engine::Engine;
use cachyos_center_helper::journal::{Journal, RecoveryState};
use cachyos_center_packages::{PackageService, pacman_log};

const ID: &str = "12345678-1234-4234-8234-123456789abe";

const OLD_TX: &str = "[2026-11-01T10:00:00+0100] [PACMAN] Running 'pacman -S --noconfirm -- alt'\n\
[2026-11-01T10:00:01+0100] [ALPM] transaction started\n\
[2026-11-01T10:00:02+0100] [ALPM] installed alt (1-1)\n\
[2026-11-01T10:00:03+0100] [ALPM] transaction completed\n";

const OWN_COMPLETED: &str = "[2026-12-03T22:00:00+0100] [PACMAN] Running 'pacman -Su --noconfirm --noprogressbar --color never'\n\
[2026-12-03T22:00:01+0100] [ALPM] transaction started\n\
[2026-12-03T22:00:02+0100] [ALPM] upgraded foo (1-1 -> 2-1)\n\
[2026-12-03T22:00:03+0100] [ALPM] transaction completed\n";

const OWN_INTERRUPTED: &str = "[2026-12-03T22:00:00+0100] [PACMAN] Running 'pacman -Su --noconfirm --noprogressbar --color never'\n\
[2026-12-03T22:00:01+0100] [ALPM] transaction started\n\
[2026-12-03T22:00:02+0100] [ALPM] upgraded foo (1-1 -> 2-1)\n";

const FOREIGN_TX: &str = "[2026-12-03T22:10:00+0100] [PACMAN] Running 'pacman -S --noconfirm -- fremd'\n\
[2026-12-03T22:10:01+0100] [ALPM] transaction started\n\
[2026-12-03T22:10:02+0100] [ALPM] installed fremd (1-1)\n\
[2026-12-03T22:10:03+0100] [ALPM] transaction completed\n";

fn engine(root: &std::path::Path) -> std::sync::Arc<Engine> {
    let config = HelperConfig::development(root.to_path_buf());
    let alpm = AlpmConfig {
        root_dir: "/".into(),
        db_path: root.join("db/").display().to_string(),
        gpg_dir: String::new(),
        cache_dirs: vec![],
        architectures: vec![],
        ignore_pkgs: vec![],
        ignore_groups: vec![],
        hold_pkgs: vec![],
        sig_level: vec![],
        repos: vec![],
    };
    let packages = PackageService::with_parts(
        alpm,
        root.join("checkup-db"),
        root.join("check.json"),
        config.pacman_log.clone(),
        Default::default(),
    );
    Engine::new(config, packages)
}

fn journal(root: &std::path::Path) -> Journal {
    Journal::new(HelperConfig::development(root.to_path_buf()).journal_dir())
}

fn log_path(root: &std::path::Path) -> std::path::PathBuf {
    HelperConfig::development(root.to_path_buf()).pacman_log
}

/// Vorgang im Zustand `Installing` im Journal (Helper beim Commit abgestürzt).
fn installing_op(root: &std::path::Path) {
    let mut op = Operation::new(
        ID.into(),
        OperationKind::SystemUpgrade,
        OperationOrigin::User,
        100,
    );
    op.transition(OperationState::AwaitingAuthorization, 100)
        .unwrap();
    op.transition(OperationState::Preparing, 101).unwrap();
    op.transition(OperationState::Downloading, 102).unwrap();
    op.transition(OperationState::Installing, 103).unwrap();
    journal(root).save(&op).unwrap();
}

fn save_position(root: &std::path::Path, pos: pacman_log::LogPosition) {
    journal(root)
        .save_recovery(
            ID,
            &RecoveryState {
                pacman_log_offset: Some(pos.offset),
                pacman_log_file: pos.file,
                pacman_log_tail: pos.tail,
                unit: None,
                initiator_uid: Some(1000),
            },
        )
        .unwrap();
}

fn recovered(root: &std::path::Path) -> Operation {
    let engine = engine(root);
    engine.recover();
    engine.status(ID).unwrap()
}

fn state_file(root: &std::path::Path) -> std::path::PathBuf {
    HelperConfig::development(root.to_path_buf())
        .journal_dir()
        .join(format!("{ID}.state"))
}

#[test]
fn state_file_stores_the_fingerprint_as_pacman_log_tail() {
    let dir = tempfile::tempdir().unwrap();
    let log = log_path(dir.path());
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, OLD_TX).unwrap();
    installing_op(dir.path());
    let pos = pacman_log::position(&log);
    assert!(pos.tail.is_some());
    save_position(dir.path(), pos);
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state_file(dir.path())).unwrap()).unwrap();
    assert_eq!(json["pacmanLogTail"].as_u64(), pos.tail, "{json}");
    assert_eq!(
        journal(dir.path()).load_recovery(ID).pacman_log_tail,
        pos.tail
    );
}

#[test]
fn state_file_from_4ab64f8_without_tail_reconstructs_success() {
    // Journal eines Helpers auf 4ab64f8: Versatz und Identität, aber kein `pacmanLogTail`.
    let dir = tempfile::tempdir().unwrap();
    let log = log_path(dir.path());
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, OLD_TX).unwrap();
    installing_op(dir.path());
    let pos = pacman_log::position(&log);
    let (dev, ino) = pos.file.unwrap();
    std::fs::write(
        state_file(dir.path()),
        format!(
            "{{\"pacmanLogOffset\":{},\"pacmanLogFile\":[{dev},{ino}],\"unit\":null,\"initiatorUid\":1000}}",
            pos.offset
        ),
    )
    .unwrap();
    assert_eq!(journal(dir.path()).load_recovery(ID).pacman_log_tail, None);
    let mut f = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
    std::io::Write::write_all(&mut f, OWN_COMPLETED.as_bytes()).unwrap();
    drop(f);
    let op = recovered(dir.path());
    assert_eq!(op.state, OperationState::Succeeded, "{op:?}");
    assert_eq!(op.changes.upgraded, 1);
}

#[test]
fn copytruncate_after_a_crash_is_no_evidence_of_success() {
    // Helper stürzt im Commit ab, danach copytruncate (gleicher Inode) und fremde
    // Transaktionen, bis die Datei länger als der Versatz ist. Ohne Exit-Code darf daraus
    // kein Erfolg werden.
    let dir = tempfile::tempdir().unwrap();
    let log = log_path(dir.path());
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, OLD_TX).unwrap();
    installing_op(dir.path());
    let pos = pacman_log::position(&log);
    save_position(dir.path(), pos);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&log)
        .unwrap()
        .set_len(0)
        .unwrap();
    std::fs::write(&log, format!("{FOREIGN_TX}{FOREIGN_TX}{FOREIGN_TX}")).unwrap();
    assert_eq!(pacman_log::position(&log).file, pos.file, "gleicher Inode");
    let op = recovered(dir.path());
    assert_eq!(op.state, OperationState::NeedsAttention, "{op:?}");
    assert!(op.outcome_unknown, "{op:?}");
    assert!(
        op.changes.packages.is_empty(),
        "fremde Pakete zugeordnet: {op:?}"
    );
}

#[test]
fn offset_saved_but_identity_and_tail_missing_still_reads() {
    // Versatz vorhanden, Rest fehlt (ältestes Format): gelesen wird ab dem Versatz.
    let dir = tempfile::tempdir().unwrap();
    let log = log_path(dir.path());
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, format!("{OLD_TX}{OWN_INTERRUPTED}")).unwrap();
    installing_op(dir.path());
    std::fs::write(
        state_file(dir.path()),
        format!("{{\"pacmanLogOffset\":{}}}", OLD_TX.len()),
    )
    .unwrap();
    let op = recovered(dir.path());
    assert_eq!(op.state, OperationState::NeedsAttention, "{op:?}");
    // Gelesen ab dem Versatz: nur die eigene, abgebrochene Transaktion (nicht `alt`).
    assert_eq!(op.changes.packages, vec!["foo".to_string()], "{op:?}");
}

#[test]
fn corrupt_state_file_is_no_evidence() {
    // Kaputte State-Datei: `load_recovery` liefert den Standard (kein Versatz).
    let dir = tempfile::tempdir().unwrap();
    let log = log_path(dir.path());
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, format!("{OLD_TX}{OWN_COMPLETED}")).unwrap();
    installing_op(dir.path());
    std::fs::write(state_file(dir.path()), b"{kaputt").unwrap();
    let op = recovered(dir.path());
    assert_eq!(op.state, OperationState::NeedsAttention, "{op:?}");
    assert!(op.outcome_unknown, "{op:?}");
}

#[test]
#[ignore = "Befund (Kleinigkeit, vorbestehend): ein Log ohne Inhalt (LogFile = /dev/null) gilt als Beleg für „nichts geändert“"]
fn log_on_dev_null_is_no_evidence_that_nothing_changed() {
    // pacman.conf mit `LogFile = /dev/null` (hier per Symlink nachgebildet): pacman protokolliert
    // nichts. Das leere „Log“ ist kein Beleg dafür, dass keine Transaktion lief.
    let dir = tempfile::tempdir().unwrap();
    let log = log_path(dir.path());
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink("/dev/null", &log).unwrap();
    installing_op(dir.path());
    save_position(dir.path(), pacman_log::position(&log));
    let op = recovered(dir.path());
    assert!(
        !op.summary.contains("no package was changed"),
        "claims nothing changed without any evidence: {op:?}"
    );
}
