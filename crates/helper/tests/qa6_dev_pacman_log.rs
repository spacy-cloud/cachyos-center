#![allow(clippy::unwrap_used)]
//! QA zu PR #6: Entwicklungsmodus ohne `--pacman-conf`. `serve` ersetzt dann
//! `config.pacman_log` durch `LogFile` aus `/etc/pacman.conf`, auch wenn
//! `--pacman-log` ausdrücklich gesetzt ist. Der Helper liest dabei das echte
//! System-Log (nur lesend) statt des angegebenen.
//!
//! Läuft auf einem privaten Session-Bus (`dbus-run-session`), nie als root.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use cachyos_center_core::operation::{Operation, OperationKind, OperationOrigin, OperationState};
use cachyos_center_helper::config::HelperConfig;
use cachyos_center_helper::journal::{Journal, RecoveryState};

const ID: &str = "12345678-1234-4234-8234-123456789abc";

fn running_as_root() -> bool {
    #[allow(unsafe_code)]
    // SAFETY: plain getter without preconditions.
    let euid = unsafe { libc::geteuid() };
    euid == 0
}

#[test]
#[ignore = "Befund: --pacman-log wird im Entwicklungsmodus ohne --pacman-conf stillschweigend ersetzt"]
fn explicit_pacman_log_is_used_in_development_mode() {
    if running_as_root() || !Path::new("/usr/bin/dbus-run-session").exists() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("dev");
    let journal = Journal::new(HelperConfig::development(root.clone()).journal_dir());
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
    journal
        .save_recovery(
            ID,
            &RecoveryState {
                pacman_log_offset: Some(0),
                unit: None,
                initiator_uid: Some(1000),
            },
        )
        .unwrap();
    let log = dir.path().join("eigenes-pacman.log");
    std::fs::write(
        &log,
        "[2026-12-03T22:00:01+0100] [ALPM] transaction started\n\
[2026-12-03T22:00:02+0100] [ALPM] upgraded qa6-marker (1-1 -> 2-1)\n\
[2026-12-03T22:00:03+0100] [ALPM] transaction completed\n",
    )
    .unwrap();

    let status = Command::new("timeout")
        .arg("60")
        .arg("dbus-run-session")
        .arg("--")
        .arg(env!("CARGO_BIN_EXE_cachyos-center-helper"))
        .args(["daemon", "--idle-secs", "1", "--dev-root"])
        .arg(&root)
        .arg("--pacman-log")
        .arg(&log)
        .status()
        .unwrap();
    assert!(status.success(), "helper exit: {status:?}");
    std::thread::sleep(Duration::from_millis(100));

    let op: Operation =
        serde_json::from_str(&std::fs::read_to_string(journal_file(&root)).unwrap()).unwrap();
    assert_eq!(op.state, OperationState::Succeeded, "{op:?}");
    assert_eq!(
        op.changes.packages.first().map(String::as_str),
        Some("qa6-marker")
    );
}

fn journal_file(root: &Path) -> std::path::PathBuf {
    HelperConfig::development(root.to_path_buf())
        .journal_dir()
        .join(format!("{ID}.json"))
}
