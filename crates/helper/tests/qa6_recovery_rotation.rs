#![allow(clippy::unwrap_used)]
//! QA zu PR #6: Rekonstruktion eines Vorgangs aus dem pacman-Log, wenn das Log
//! zwischen Versatz und Auswertung rotiert wurde oder fremde Transaktionen enthält.
//! Grundsatz (scenario 10): Erfolg nur mit Beleg, „nichts geändert“ nur mit Beleg.
//!
//! Tests mit `#[ignore = "Befund ..."]` beschreiben das erwartete Verhalten und schlagen
//! auf dem Stand des PR fehl: `cargo test -p cachyos-center-helper --test
//! qa6_recovery_rotation -- --ignored`.

use cachyos_center_core::bridge::AlpmConfig;
use cachyos_center_core::operation::{Operation, OperationKind, OperationOrigin, OperationState};
use cachyos_center_helper::config::HelperConfig;
use cachyos_center_helper::engine::Engine;
use cachyos_center_helper::journal::{Journal, RecoveryState};
use cachyos_center_packages::PackageService;

const ID: &str = "12345678-1234-4234-8234-123456789abc";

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

/// Vorgang, der beim Absturz des Helpers in `Installing` stand; Versatz `offset`
/// im damaligen Log. `log` ist der Inhalt des Logs beim Neustart.
fn crashed_while_installing(root: &std::path::Path, offset: u64, log: &str) {
    let journal = Journal::new(HelperConfig::development(root.to_path_buf()).journal_dir());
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
    journal.save(&op).unwrap();
    std::fs::write(root.join("pacman.log"), log).unwrap();
    journal
        .save_recovery(
            ID,
            &RecoveryState {
                pacman_log_offset: Some(offset),
                unit: None,
                initiator_uid: Some(1000),
            },
        )
        .unwrap();
}

/// Großer Versatz: das Log war vor dem Absturz einige MB groß (übliche pacman.log).
const OLD_OFFSET: u64 = 4 * 1024 * 1024;

const MANUAL_TX: &str = "[2026-12-03T22:10:00+0100] [PACMAN] Running 'pacman -S --noconfirm -- fremd'\n\
[2026-12-03T22:10:01+0100] [ALPM] transaction started\n\
[2026-12-03T22:10:02+0100] [ALPM] installed fremd (1-1)\n\
[2026-12-03T22:10:03+0100] [ALPM] transaction completed\n";

#[test]
fn own_transaction_in_rotated_log_is_reconstructed() {
    // Zusage des PR: nach Rotation (neue Datei kürzer als der Versatz) wird die neue
    // Datei von vorn gelesen; steht die eigene, vollständige Transaktion darin, ist das
    // ein Beleg.
    let dir = tempfile::tempdir().unwrap();
    crashed_while_installing(
        dir.path(),
        OLD_OFFSET,
        "[2026-12-03T22:00:01+0100] [ALPM] transaction started\n\
[2026-12-03T22:00:02+0100] [ALPM] upgraded foo (1-1 -> 2-1)\n\
[2026-12-03T22:00:03+0100] [ALPM] transaction completed\n",
    );
    let engine = engine(dir.path());
    engine.recover();
    let op = engine.status(ID).unwrap();
    assert_eq!(op.state, OperationState::Succeeded, "{op:?}");
    assert_eq!(op.changes.upgraded, 1);
}

#[test]
#[ignore = "Befund (neu durch PR #6): fremde Transaktion im rotierten Log wird als eigener Erfolg gewertet"]
fn foreign_transaction_in_rotated_log_is_no_evidence_of_success() {
    // Ablauf: Helper stirbt mitten in `Installing` (Stromausfall), nach dem Neustart
    // rotiert logrotate das Log, der Nutzer repariert per Hand (`pacman -S fremd`),
    // danach startet der Helper und rekonstruiert. Die einzige Transaktion im neuen
    // Log gehört nicht zu diesem Vorgang.
    let dir = tempfile::tempdir().unwrap();
    crashed_while_installing(dir.path(), OLD_OFFSET, MANUAL_TX);
    let engine = engine(dir.path());
    engine.recover();
    let op = engine.status(ID).unwrap();
    assert_ne!(
        op.state,
        OperationState::Succeeded,
        "success without evidence: {:?} / {:?}",
        op.summary,
        op.changes
    );
}

#[test]
#[ignore = "Befund (vorbestehend): bei abgebrochener eigener und folgender fremder Transaktion gewinnt die fremde"]
fn interrupted_own_transaction_followed_by_a_manual_one_is_not_a_success() {
    // Ohne Rotation: nach dem Versatz steht die eigene, unvollständige Transaktion, dann
    // eine vollständige, manuelle. `finish_from_log` nimmt die letzte.
    let dir = tempfile::tempdir().unwrap();
    let prefix = "[2026-12-03T21:00:00+0100] [PACMAN] earlier run\n";
    let log = format!(
        "{prefix}[2026-12-03T22:00:00+0100] [PACMAN] Running 'pacman -S -y -u --noconfirm'\n\
[2026-12-03T22:00:01+0100] [ALPM] transaction started\n\
[2026-12-03T22:00:02+0100] [ALPM] upgraded foo (1-1 -> 2-1)\n{MANUAL_TX}"
    );
    crashed_while_installing(dir.path(), prefix.len() as u64, &log);
    let engine = engine(dir.path());
    engine.recover();
    let op = engine.status(ID).unwrap();
    assert_ne!(op.state, OperationState::Succeeded, "{:?}", op.summary);
}

#[test]
#[ignore = "Befund (vorbestehend, vom PR nicht behoben): Rotation mitten in der Transaktion ergibt „nichts geändert“"]
fn rotation_during_the_transaction_is_not_reported_as_nothing_changed() {
    // Die erste Hälfte der eigenen Transaktion (Start) steht im rotierten Log, die zweite
    // Hälfte in der neuen Datei. Es wurde nachweislich etwas geändert.
    let dir = tempfile::tempdir().unwrap();
    crashed_while_installing(
        dir.path(),
        OLD_OFFSET,
        "[2026-12-03T22:00:02+0100] [ALPM] upgraded foo (1-1 -> 2-1)\n\
[2026-12-03T22:00:03+0100] [ALPM] transaction completed\n",
    );
    let engine = engine(dir.path());
    engine.recover();
    let op = engine.status(ID).unwrap();
    assert!(
        !op.summary.contains("no package was changed"),
        "claims nothing changed although the log shows an upgrade: {op:?}"
    );
}
