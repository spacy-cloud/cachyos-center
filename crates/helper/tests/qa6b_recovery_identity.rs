#![allow(clippy::unwrap_used)]
//! QA zu PR #6, Nachprüfung (Kopf 4ab64f8): Rekonstruktion mit Journalen MIT Identität
//! (Gerät/Inode), alten Journalen ohne das Feld, fehlendem Versatz und fehlendem Log.
//! Grundsatz: Erfolg nur mit Beleg, „nichts geändert“ nur mit Beleg.
//!
//! Tests mit `#[ignore = "Befund ..."]` beschreiben das erwartete Verhalten und schlagen
//! auf diesem Stand fehl: `cargo test -p cachyos-center-helper --test
//! qa6b_recovery_identity -- --ignored`.

use cachyos_center_core::bridge::AlpmConfig;
use cachyos_center_core::operation::{Operation, OperationKind, OperationOrigin, OperationState};
use cachyos_center_helper::config::HelperConfig;
use cachyos_center_helper::engine::Engine;
use cachyos_center_helper::journal::{Journal, RecoveryState};
use cachyos_center_packages::{PackageService, pacman_log};

const ID: &str = "12345678-1234-4234-8234-123456789abd";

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

#[test]
fn new_journal_own_transaction_appended_is_reconstructed() {
    // Positivkontrolle: Identität stimmt, eigene Transaktion angehängt -> Erfolg.
    let dir = tempfile::tempdir().unwrap();
    let log = log_path(dir.path());
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, OLD_TX).unwrap();
    installing_op(dir.path());
    save_position(dir.path(), pacman_log::position(&log));
    let mut f = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
    std::io::Write::write_all(&mut f, format!("{OWN_COMPLETED}{FOREIGN_TX}").as_bytes()).unwrap();
    drop(f);
    let op = recovered(dir.path());
    assert_eq!(op.state, OperationState::Succeeded, "{op:?}");
    assert_eq!(
        op.changes.upgraded, 1,
        "only the own transaction counts: {op:?}"
    );
    assert_eq!(op.changes.installed, 0, "{op:?}");
}

#[test]
fn new_journal_rotated_log_that_outgrew_the_offset_needs_a_check() {
    // Identität im Journal: neue Datei (andere Inode) länger als der Versatz.
    let dir = tempfile::tempdir().unwrap();
    let log = log_path(dir.path());
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, OLD_TX).unwrap();
    installing_op(dir.path());
    save_position(dir.path(), pacman_log::position(&log));
    std::fs::rename(&log, log.with_extension("log.1")).unwrap();
    std::fs::write(&log, format!("{FOREIGN_TX}{FOREIGN_TX}{FOREIGN_TX}")).unwrap();
    let op = recovered(dir.path());
    assert_eq!(op.state, OperationState::NeedsAttention, "{op:?}");
    assert!(op.outcome_unknown, "{op:?}");
}

#[test]
fn old_state_file_without_identity_field_is_still_read() {
    // Journal eines Helpers vor 4ab64f8: kein `pacmanLogFile`.
    let dir = tempfile::tempdir().unwrap();
    let log = log_path(dir.path());
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, format!("{OLD_TX}{OWN_COMPLETED}")).unwrap();
    installing_op(dir.path());
    let state = HelperConfig::development(dir.path().to_path_buf())
        .journal_dir()
        .join(format!("{ID}.state"));
    std::fs::write(
        &state,
        format!(
            "{{\"pacmanLogOffset\":{},\"unit\":null,\"initiatorUid\":1000}}",
            OLD_TX.len()
        ),
    )
    .unwrap();
    let loaded = journal(dir.path()).load_recovery(ID);
    assert_eq!(loaded.pacman_log_offset, Some(OLD_TX.len() as u64));
    assert_eq!(loaded.pacman_log_file, None);
    let op = recovered(dir.path());
    assert_eq!(op.state, OperationState::Succeeded, "{op:?}");
    assert_eq!(op.changes.upgraded, 1);
}

#[test]
#[ignore = "Befund: fehlt der Versatz (State-Datei fehlt/kaputt), gilt 0 und die älteste Transaktion des Logs als eigene"]
fn unknown_offset_is_no_evidence() {
    // Op-Journal sagt `Installing`, die State-Datei fehlt (save_recovery-Fehler wird in
    // `commit` ignoriert, oder Datei beschädigt). Im Log: alte, abgeschlossene
    // Transaktion, danach die eigene, abgebrochene.
    let dir = tempfile::tempdir().unwrap();
    let log = log_path(dir.path());
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, format!("{OLD_TX}{OWN_INTERRUPTED}")).unwrap();
    installing_op(dir.path());
    let op = recovered(dir.path());
    assert_ne!(
        op.state,
        OperationState::Succeeded,
        "success from a transaction weeks old: {:?} / {:?}",
        op.summary,
        op.changes
    );
}

#[test]
#[ignore = "Befund: fehlendes/unlesbares Log wird als „nichts geändert“ gewertet"]
fn missing_log_is_not_reported_as_nothing_changed() {
    // Das Log wurde nach dem Absturz gelöscht (oder ist unlesbar). Es gibt keinen Beleg
    // dafür, dass nichts geändert wurde.
    let dir = tempfile::tempdir().unwrap();
    let log = log_path(dir.path());
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, OLD_TX).unwrap();
    installing_op(dir.path());
    save_position(dir.path(), pacman_log::position(&log));
    std::fs::remove_file(&log).unwrap();
    let op = recovered(dir.path());
    assert!(
        !op.summary.contains("no package was changed"),
        "claims nothing changed without any evidence: {op:?}"
    );
    assert_ne!(op.state, OperationState::Failed, "{op:?}");
}
