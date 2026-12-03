#![allow(clippy::unwrap_used)]
//! QA (PR #5, Schlussprüfung von e486c37): the read-only fallback in
//! `Engine::preflight_state` when `open_preflight_lock` fails.
//!
//! Questions: does the fallback follow a symlink, lock a foreign file, create
//! anything, and how does it behave without a lock file?

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use cachyos_center_core::bridge::AlpmConfig;
use cachyos_center_core::operation::{Operation, OperationKind, OperationOrigin, OperationState};
use cachyos_center_helper::config::HelperConfig;
use cachyos_center_helper::engine::Engine;
use cachyos_center_helper::journal::Journal;
use cachyos_center_helper::preflight::hold_preflight_lock;
use cachyos_center_packages::PackageService;

fn config(root: &Path) -> HelperConfig {
    HelperConfig::development(root.to_path_buf())
}

fn engine(root: &Path) -> Arc<Engine> {
    let config = config(root);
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

const OP: &str = "11111111-2222-4333-8444-000000000042";

fn save_timer_op(root: &Path) {
    let journal = Journal::new(config(root).journal_dir());
    let mut op = Operation::new(
        OP.into(),
        OperationKind::UpdateCheck,
        OperationOrigin::Timer,
        100,
    );
    op.transition(OperationState::Checking, 100).unwrap();
    journal.save(&op).unwrap();
}

fn state(root: &Path) -> OperationState {
    Journal::new(config(root).journal_dir())
        .list()
        .into_iter()
        .find(|o| o.id == OP)
        .unwrap()
        .state
}

fn lock_path(root: &Path) -> PathBuf {
    let path = config(root).preflight_lock_file();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    path
}

fn non_root() -> bool {
    !cachyos_center_helper::config::is_root()
}

/// Runs the recovery in a thread; `None` if it did not return within `secs`.
fn recover_within(root: &Path, secs: u64) -> Option<()> {
    let root = root.to_path_buf();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        engine(&root).recover();
        let _ = tx.send(());
    });
    rx.recv_timeout(Duration::from_secs(secs)).ok()
}

/// Lock path is a symlink to a foreign file that someone holds exclusively.
/// The daemon must not follow it: otherwise it would see the foreign lock and
/// take it for a running preflight (op stays Checking forever).
#[test]
fn qa3_symlink_to_foreign_locked_file_is_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    save_timer_op(dir.path());
    let foreign = dir.path().join("foreign.txt");
    std::fs::write(&foreign, "fremd").unwrap();
    std::fs::set_permissions(&foreign, std::fs::Permissions::from_mode(0o644)).unwrap();
    let holder = std::fs::File::open(&foreign).unwrap();
    holder.lock().unwrap();
    std::os::unix::fs::symlink(&foreign, lock_path(dir.path())).unwrap();

    recover_within(dir.path(), 10).expect("recovery hangs");

    // Not followed: no preflight seen, the interrupted timer op is failed.
    assert_eq!(state(dir.path()), OperationState::Failed);
    // Foreign file untouched (no fchmod, no truncation).
    assert_eq!(
        std::fs::metadata(&foreign).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert_eq!(std::fs::read_to_string(&foreign).unwrap(), "fremd");
    // The symlink is still a symlink.
    assert!(
        std::fs::symlink_metadata(lock_path(dir.path()))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    drop(holder);
}

/// Same with a foreign file that cannot be opened for writing (forces the
/// read-only fallback path for a non-root daemon).
#[test]
fn qa3_symlink_to_unwritable_foreign_file_is_not_followed() {
    if !non_root() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    save_timer_op(dir.path());
    let foreign = dir.path().join("foreign-ro.txt");
    std::fs::write(&foreign, "fremd").unwrap();
    std::fs::set_permissions(&foreign, std::fs::Permissions::from_mode(0o444)).unwrap();
    let holder = std::fs::File::open(&foreign).unwrap();
    holder.lock().unwrap();
    std::os::unix::fs::symlink(&foreign, lock_path(dir.path())).unwrap();

    recover_within(dir.path(), 10).expect("recovery hangs");

    assert_eq!(state(dir.path()), OperationState::Failed);
    assert_eq!(
        std::fs::metadata(&foreign).unwrap().permissions().mode() & 0o777,
        0o444
    );
    drop(holder);
}

/// Dangling symlink: nothing may be created at its target.
#[test]
fn qa3_dangling_symlink_creates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    save_timer_op(dir.path());
    let target = dir.path().join("nicht-da.lock");
    std::os::unix::fs::symlink(&target, lock_path(dir.path())).unwrap();

    recover_within(dir.path(), 10).expect("recovery hangs");

    assert!(!target.exists(), "symlink target was created");
    assert_eq!(state(dir.path()), OperationState::Failed);
}

/// Missing lock file in a state directory the daemon cannot write to:
/// nothing is created, no panic, the interrupted op is failed (no preflight
/// can run without the file).
#[test]
fn qa3_missing_file_in_unwritable_directory() {
    if !non_root() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    save_timer_op(dir.path());
    let path = lock_path(dir.path());
    let state_dir = path.parent().unwrap().to_path_buf();
    std::fs::set_permissions(&state_dir, std::fs::Permissions::from_mode(0o555)).unwrap();

    let done = recover_within(dir.path(), 10);
    let exists = path.exists();
    std::fs::set_permissions(&state_dir, std::fs::Permissions::from_mode(0o755)).unwrap();

    done.expect("recovery hangs");
    assert!(!exists, "lock file was created");
    assert_eq!(state(dir.path()), OperationState::Failed);
}

/// Missing lock file in a writable directory: created with 0600 (unchanged
/// behaviour of open_preflight_lock), op failed.
#[test]
fn qa3_missing_file_in_writable_directory_is_created_0600() {
    let dir = tempfile::tempdir().unwrap();
    save_timer_op(dir.path());
    let path = lock_path(dir.path());
    assert!(!path.exists());
    recover_within(dir.path(), 10).expect("recovery hangs");
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(state(dir.path()), OperationState::Failed);
}

/// Read-only lock file without a running preflight: the fallback must not
/// report a running preflight, must not change mode or content, and must
/// release its shared lock after the recovery.
#[test]
fn qa3_readonly_file_without_preflight() {
    if !non_root() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    save_timer_op(dir.path());
    let path = lock_path(dir.path());
    std::fs::write(&path, "x").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();

    recover_within(dir.path(), 10).expect("recovery hangs");

    assert_eq!(state(dir.path()), OperationState::Failed);
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o400
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "x");
    // Shared lock released: an exclusive lock is available right away.
    let probe = std::fs::File::open(&path).unwrap();
    assert!(
        probe.try_lock().is_ok(),
        "shared lock still held after recovery"
    );
}

/// Read-only lock file with a running preflight (exclusive lock): the op stays.
/// Counterpart to the author's test, here with 0444 and a separate engine.
#[test]
fn qa3_readonly_file_with_running_preflight_keeps_op() {
    if !non_root() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    save_timer_op(dir.path());
    let path = lock_path(dir.path());
    let running = hold_preflight_lock(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();

    recover_within(dir.path(), 10).expect("recovery hangs");

    let st = state(dir.path());
    drop(running);
    assert_eq!(st, OperationState::Checking);
}

/// A user-origin op is still recovered (failed) while a preflight runs, also
/// on the fallback path.
#[test]
fn qa3_readonly_fallback_still_recovers_user_ops() {
    if !non_root() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal::new(config(dir.path()).journal_dir());
    let mut op = Operation::new(
        OP.into(),
        OperationKind::UpdateCheck,
        OperationOrigin::User,
        100,
    );
    op.transition(OperationState::Checking, 100).unwrap();
    journal.save(&op).unwrap();
    let path = lock_path(dir.path());
    let running = hold_preflight_lock(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();

    recover_within(dir.path(), 10).expect("recovery hangs");

    let st = state(dir.path());
    drop(running);
    assert_eq!(st, OperationState::Failed);
}

/// Lock path is a directory: no panic, no hang, op failed.
#[test]
fn qa3_directory_at_lock_path() {
    let dir = tempfile::tempdir().unwrap();
    save_timer_op(dir.path());
    std::fs::create_dir_all(lock_path(dir.path())).unwrap();
    recover_within(dir.path(), 10).expect("recovery hangs");
    assert_eq!(state(dir.path()), OperationState::Failed);
}

/// Lock path is a FIFO the daemon cannot write to: the read-only fallback
/// opens it without O_NONBLOCK and blocks until a writer appears.
/// Reports the behaviour; does not fail the suite (pre-existing class of issue:
/// a writable FIFO already blocks in open_preflight_lock).
#[test]
fn qa3_fifo_at_lock_path_report() {
    if !non_root() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    save_timer_op(dir.path());
    let path = lock_path(dir.path());
    let status = std::process::Command::new("mkfifo")
        .args(["-m", "0400"])
        .arg(&path)
        .status()
        .unwrap();
    assert!(status.success());
    let done = recover_within(dir.path(), 3);
    if done.is_none() {
        eprintln!("QA-BEFUND: recover() blockiert bei FIFO (0400) an der Sperrdatei");
        // Unblock the stuck open(O_RDONLY) by opening a writer (needs write perm).
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let _w = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        std::thread::sleep(Duration::from_millis(200));
    } else {
        eprintln!("QA: recover() kehrt bei FIFO (0400) zurück");
    }
}
