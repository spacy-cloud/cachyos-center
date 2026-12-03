#![allow(clippy::unwrap_used)]
//! QA (PR #5): the preflight lock file `<state_dir>/preflight.lock` and the
//! daemon's recovery of timer operations.
//!
//! Tests marked `#[ignore = "QA-Befund ..."]` describe the desired behaviour
//! and fail on the reviewed state; run them with `cargo test -- --ignored`.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cachyos_center_core::bridge::AlpmConfig;
use cachyos_center_core::operation::{Operation, OperationKind, OperationOrigin, OperationState};
use cachyos_center_helper::config::HelperConfig;
use cachyos_center_helper::engine::Engine;
use cachyos_center_helper::journal::Journal;
use cachyos_center_helper::preflight::hold_preflight_lock;
use cachyos_center_packages::PackageService;

const ID: &str = "11111111-2222-4333-8444-555555555555";

fn engine(root: &Path) -> Arc<Engine> {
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

fn config(root: &Path) -> HelperConfig {
    HelperConfig::development(root.to_path_buf())
}

fn timer_op(root: &Path, id: &str, state: OperationState) -> Operation {
    let journal = Journal::new(config(root).journal_dir());
    let mut op = Operation::new(
        id.into(),
        OperationKind::UpdateCheck,
        OperationOrigin::Timer,
        100,
    );
    op.transition(state, 100).unwrap();
    journal.save(&op).unwrap();
    op
}

/// Without any lock file an unfinished timer operation is an interrupted one.
#[test]
fn qa_missing_lock_file_means_not_running() {
    let dir = tempfile::tempdir().unwrap();
    timer_op(dir.path(), ID, OperationState::Checking);
    assert!(!config(dir.path()).preflight_lock_file().exists());
    let engine = engine(dir.path());
    engine.recover();
    assert_eq!(engine.status(ID).unwrap().state, OperationState::Failed);
}

/// User operations are always recovered, even while a preflight runs.
#[test]
fn qa_user_operations_are_recovered_while_a_preflight_runs() {
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal::new(config(dir.path()).journal_dir());
    let mut op = Operation::new(
        ID.into(),
        OperationKind::SystemUpgrade,
        OperationOrigin::User,
        100,
    );
    op.transition(OperationState::AwaitingAuthorization, 100)
        .unwrap();
    op.transition(OperationState::Preparing, 101).unwrap();
    journal.save(&op).unwrap();
    let _running = hold_preflight_lock(&config(dir.path()).preflight_lock_file()).unwrap();
    let engine = engine(dir.path());
    engine.recover();
    assert_eq!(engine.status(ID).unwrap().state, OperationState::Failed);
}

/// The lock is not inherited by child processes (O_CLOEXEC): a surviving child
/// (e.g. pacman-offline) does not keep the preflight "running".
#[test]
fn qa_lock_is_not_inherited_by_children() {
    let dir = tempfile::tempdir().unwrap();
    timer_op(dir.path(), ID, OperationState::Checking);
    let path = config(dir.path()).preflight_lock_file();
    let held = hold_preflight_lock(&path).unwrap();
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    drop(held);
    let engine = engine(dir.path());
    engine.recover();
    let state = engine.status(ID).unwrap().state;
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(state, OperationState::Failed);
}

/// The lock file must not be usable by unprivileged users. With mode 0644 in a
/// 0755 state directory any local user can open it read-only and take an
/// exclusive flock (flock ignores the open mode). That makes the daemon skip
/// the recovery of timer operations and blocks the next preflight without a
/// time limit.
#[test]
#[ignore = "QA-Befund: preflight.lock ist 0644, jeder lokale Nutzer kann die Sperre halten"]
fn qa_lock_file_is_not_readable_by_others() {
    let dir = tempfile::tempdir().unwrap();
    let path = config(dir.path()).preflight_lock_file();
    drop(hold_preflight_lock(&path).unwrap());
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode & 0o077, 0, "mode {mode:o}");
}

/// Evidence for the finding above (passes on the reviewed state): a read-only
/// handle is enough to fake a running preflight; the interrupted operation
/// stays "Checking" after the recovery.
#[test]
fn qa_a_read_only_handle_fakes_a_running_preflight() {
    let dir = tempfile::tempdir().unwrap();
    timer_op(dir.path(), ID, OperationState::Checking);
    let path = config(dir.path()).preflight_lock_file();
    drop(hold_preflight_lock(&path).unwrap());
    // What an unprivileged user can do with a 0644 file.
    let reader = std::fs::File::open(&path).unwrap();
    reader.lock().unwrap();
    let engine = engine(dir.path());
    engine.recover();
    assert_eq!(
        engine.status(ID).unwrap().state,
        OperationState::Checking,
        "the interrupted operation is left alone while anybody holds the lock"
    );
}

/// The preflight must not wait without limit for the lock.
#[test]
#[ignore = "QA-Befund: hold_preflight_lock wartet unbegrenzt (TimeoutStartSec=2h)"]
fn qa_preflight_lock_wait_is_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let path = config(dir.path()).preflight_lock_file();
    drop(hold_preflight_lock(&path).unwrap());
    let reader = std::fs::File::open(&path).unwrap();
    reader.lock_shared().unwrap();
    let done = Arc::new(AtomicBool::new(false));
    let flag = done.clone();
    let p = path.clone();
    std::thread::spawn(move || {
        let _ = hold_preflight_lock(&p);
        flag.store(true, Ordering::SeqCst);
    });
    std::thread::sleep(Duration::from_secs(5));
    let finished = done.load(Ordering::SeqCst);
    drop(reader);
    assert!(finished, "hold_preflight_lock still blocked after 5 s");
}

/// The lock file must not follow a symlink planted in the state directory.
#[test]
#[ignore = "QA-Befund: hold_preflight_lock folgt Symlinks (kein O_NOFOLLOW)"]
fn qa_preflight_lock_does_not_follow_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let path = config(dir.path()).preflight_lock_file();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let target = dir.path().join("elsewhere");
    std::os::unix::fs::symlink(&target, &path).unwrap();
    let result = hold_preflight_lock(&path);
    assert!(
        result.is_err() && !target.exists(),
        "followed the symlink and created {}",
        target.display()
    );
}
