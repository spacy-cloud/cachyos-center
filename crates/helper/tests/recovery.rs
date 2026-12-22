#![allow(clippy::unwrap_used)]
//! Reconstruction of operations after a crash or restart of the helper
//! (concept, scenario 10): the result is taken from the journal and the
//! pacman log; success is only reported with evidence.

use cachyos_center_core::bridge::AlpmConfig;
use cachyos_center_core::operation::{Operation, OperationKind, OperationOrigin, OperationState};
use cachyos_center_helper::config::HelperConfig;
use cachyos_center_helper::engine::Engine;
use cachyos_center_helper::journal::{Journal, RecoveryState};
use cachyos_center_packages::PackageService;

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

fn interrupted(root: &std::path::Path, id: &str, state: OperationState, log: &str) {
    let journal = Journal::new(HelperConfig::development(root.to_path_buf()).journal_dir());
    let mut op = Operation::new(
        id.into(),
        OperationKind::SystemUpgrade,
        OperationOrigin::User,
        100,
    );
    op.transition(OperationState::AwaitingAuthorization, 100)
        .unwrap();
    op.transition(OperationState::Preparing, 101).unwrap();
    if state == OperationState::Downloading || state == OperationState::Installing {
        op.transition(OperationState::Downloading, 102).unwrap();
    }
    if state == OperationState::Installing {
        op.transition(OperationState::Installing, 103).unwrap();
    }
    journal.save(&op).unwrap();
    std::fs::write(
        root.join("pacman.log"),
        format!("[2026-09-30T10:00:00+0000] [PACMAN] earlier run\n{log}"),
    )
    .unwrap();
    let offset = "[2026-09-30T10:00:00+0000] [PACMAN] earlier run\n".len() as u64;
    journal
        .save_recovery(
            id,
            &RecoveryState {
                pacman_log_offset: Some(offset),
                unit: None,
                initiator_uid: Some(1000),
            },
        )
        .unwrap();
}

const ID: &str = "12345678-1234-4234-8234-123456789abc";

#[test]
fn completed_transaction_is_reconstructed_as_success() {
    let dir = tempfile::tempdir().unwrap();
    interrupted(
        dir.path(),
        ID,
        OperationState::Installing,
        "[2026-09-30T10:00:01+0000] [ALPM] transaction started\n[2026-09-30T10:00:02+0000] [ALPM] upgraded foo (1-1 -> 2-1)\n[2026-09-30T10:00:03+0000] [ALPM] transaction completed\n",
    );
    let engine = engine(dir.path());
    engine.recover();
    let op = engine.status(ID).unwrap();
    assert_eq!(op.state, OperationState::Succeeded, "{op:?}");
    assert_eq!(op.changes.upgraded, 1);
    assert!(op.summary.contains("reconstructed"));
    assert!(!op.outcome_unknown);
}

#[test]
fn unfinished_transaction_needs_attention() {
    let dir = tempfile::tempdir().unwrap();
    interrupted(
        dir.path(),
        ID,
        OperationState::Installing,
        "[2026-09-30T10:00:01+0000] [ALPM] transaction started\n[2026-09-30T10:00:02+0000] [ALPM] upgraded foo (1-1 -> 2-1)\n",
    );
    let engine = engine(dir.path());
    engine.recover();
    let op = engine.status(ID).unwrap();
    assert_eq!(op.state, OperationState::NeedsAttention, "{op:?}");
    assert!(op.outcome_unknown, "no success without evidence");
}

#[test]
fn interruption_before_commit_changed_nothing() {
    let dir = tempfile::tempdir().unwrap();
    interrupted(dir.path(), ID, OperationState::Downloading, "");
    let engine = engine(dir.path());
    engine.recover();
    let op = engine.status(ID).unwrap();
    assert_eq!(op.state, OperationState::Failed, "{op:?}");
    assert!(!op.commit_started);
    assert!(op.summary.contains("no package was changed"));
    assert_eq!(engine.current().map(|o| o.id), Some(ID.to_string()));
}

fn interrupted_preflight(root: &std::path::Path, id: &str) {
    let journal = Journal::new(HelperConfig::development(root.to_path_buf()).journal_dir());
    let mut op = Operation::new(
        id.into(),
        OperationKind::AutoUpdatePrepare,
        OperationOrigin::Timer,
        100,
    );
    op.transition(OperationState::Checking, 100).unwrap();
    journal.save(&op).unwrap();
}

#[test]
fn a_running_preflight_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    interrupted_preflight(dir.path(), ID);
    let config = HelperConfig::development(dir.path().to_path_buf());
    // The scheduled preflight holds its lock while it runs (own process in production).
    let _running =
        cachyos_center_helper::preflight::hold_preflight_lock(&config.preflight_lock_file())
            .unwrap();
    let engine = engine(dir.path());
    engine.recover();
    let op = engine.status(ID).unwrap();
    assert_eq!(op.state, OperationState::Checking, "{op:?}");
    // Shown as the latest operation, unchanged.
    assert_eq!(
        engine.current().map(|o| (o.id, o.state)),
        Some((ID.to_string(), OperationState::Checking))
    );
}

#[test]
fn an_interrupted_preflight_is_marked_as_failed() {
    let dir = tempfile::tempdir().unwrap();
    interrupted_preflight(dir.path(), ID);
    let config = HelperConfig::development(dir.path().to_path_buf());
    // A lock file left behind by an earlier run is not a running preflight.
    drop(
        cachyos_center_helper::preflight::hold_preflight_lock(&config.preflight_lock_file())
            .unwrap(),
    );
    let engine = engine(dir.path());
    engine.recover();
    let op = engine.status(ID).unwrap();
    assert_eq!(op.state, OperationState::Failed, "{op:?}");
    assert!(
        op.summary.contains("scheduled run was interrupted"),
        "{op:?}"
    );
}

#[test]
fn a_fifo_instead_of_the_preflight_lock_does_not_block_the_recovery() {
    let dir = tempfile::tempdir().unwrap();
    interrupted_preflight(dir.path(), ID);
    let config = HelperConfig::development(dir.path().to_path_buf());
    let lock = config.preflight_lock_file();
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    // Created by a system call, not by spawning `mkfifo`: a fork while another test
    // holds its preflight lock would let the child inherit that lock until its exec,
    // and the other test would see a "running preflight".
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &lock,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )
    .unwrap();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let root = dir.path().to_path_buf();
    std::thread::spawn(move || {
        let engine = engine(&root);
        engine.recover();
        let _ = done_tx.send(engine.status(ID).unwrap().state);
    });
    let state = done_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("recover() blocked on the FIFO");
    // Not a running preflight: the interrupted operation is ended.
    assert_eq!(state, OperationState::Failed);
}
