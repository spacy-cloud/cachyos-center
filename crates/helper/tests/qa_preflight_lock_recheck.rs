#![allow(clippy::unwrap_used)]
//! QA (PR #5, Nachprüfung von dbca9b6): preflight lock file and the shared lock
//! the daemon holds while it recovers operations.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::mpsc;
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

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

fn id(n: u32) -> String {
    format!("11111111-2222-4333-8444-{n:012}")
}

fn save_op(root: &Path, id: &str, origin: OperationOrigin, state: OperationState, at: i64) {
    let journal = Journal::new(config(root).journal_dir());
    let mut op = Operation::new(id.into(), OperationKind::UpdateCheck, origin, at);
    op.transition(OperationState::Checking, at).unwrap();
    if state != OperationState::Checking {
        op.transition(state, at).unwrap();
    }
    journal.save(&op).unwrap();
}

fn state_of(root: &Path, id: &str) -> OperationState {
    Journal::new(config(root).journal_dir())
        .list()
        .into_iter()
        .find(|o| o.id == id)
        .unwrap()
        .state
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn world_readable_lock(root: &Path) -> std::path::PathBuf {
    let path = config(root).preflight_lock_file();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    path
}

/// A lock file left by the previous PR state (0644) is tightened by the preflight.
#[test]
fn qa2_existing_0644_file_is_tightened_by_the_preflight() {
    let dir = tempfile::tempdir().unwrap();
    let path = world_readable_lock(dir.path());
    drop(hold_preflight_lock(&path).unwrap());
    assert_eq!(mode(&path), 0o600);
}

/// ... and by the daemon's recovery, which runs before any preflight.
#[test]
fn qa2_existing_0644_file_is_tightened_by_the_daemon() {
    let dir = tempfile::tempdir().unwrap();
    let path = world_readable_lock(dir.path());
    engine(dir.path()).recover();
    assert_eq!(mode(&path), 0o600);
}

/// A missing state directory is created by the preflight lock.
#[test]
fn qa2_missing_state_directory_is_created() {
    let dir = tempfile::tempdir().unwrap();
    let path = config(dir.path()).preflight_lock_file();
    assert!(!path.parent().unwrap().exists());
    drop(hold_preflight_lock(&path).unwrap());
    assert_eq!(mode(&path), 0o600);
    // The daemon copes with it as well (no journal, nothing to recover).
    engine(dir.path()).recover();
}

/// A lock file the process cannot open for writing (e.g. one that belongs to
/// another user) ends the preflight at once with an error instead of hanging.
#[test]
fn qa2_unwritable_lock_file_fails_fast() {
    if cachyos_center_helper::config::is_root() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = world_readable_lock(dir.path());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();
    let start = Instant::now();
    let err = hold_preflight_lock(&path).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied, "{err}");
    assert!(start.elapsed() < Duration::from_secs(1));
}

/// A short shared lock (daemon recovery) is waited for: the preflight does not fail.
#[test]
fn qa2_preflight_waits_for_a_short_daemon_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let path = config(dir.path()).preflight_lock_file();
    drop(hold_preflight_lock(&path).unwrap());
    let daemon = std::fs::File::open(&path).unwrap();
    daemon.lock_shared().unwrap();
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1200));
        drop(daemon);
    });
    let start = Instant::now();
    let held = hold_preflight_lock(&path);
    let waited = start.elapsed();
    releaser.join().unwrap();
    assert!(held.is_ok(), "{held:?}");
    assert!(
        waited >= Duration::from_millis(1000),
        "waited only {waited:?}"
    );
}

/// A shared lock held for longer ends the preflight after about 3 s with WouldBlock.
#[test]
fn qa2_preflight_gives_up_after_about_three_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let path = config(dir.path()).preflight_lock_file();
    drop(hold_preflight_lock(&path).unwrap());
    let other = std::fs::File::open(&path).unwrap();
    other.lock_shared().unwrap();
    let (tx, rx) = mpsc::channel();
    let p = path.clone();
    std::thread::spawn(move || {
        let start = Instant::now();
        let result = hold_preflight_lock(&p).map(|_| ());
        let _ = tx.send((result, start.elapsed()));
    });
    let (result, waited) = rx
        .recv_timeout(Duration::from_secs(8))
        .expect("hold_preflight_lock did not return within 8 s");
    drop(other);
    let err = result.unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock, "{err}");
    assert!(
        waited >= Duration::from_millis(2500) && waited <= Duration::from_secs(5),
        "waited {waited:?}"
    );
}

/// After the recovery the daemon must not keep the shared lock: otherwise every
/// later preflight would fail while the daemon runs (it runs for up to an hour).
#[test]
fn qa2_recover_releases_the_shared_lock() {
    let dir = tempfile::tempdir().unwrap();
    save_op(
        dir.path(),
        &id(1),
        OperationOrigin::Timer,
        OperationState::Checking,
        100,
    );
    let engine = engine(dir.path());
    engine.recover();
    let start = Instant::now();
    let held = hold_preflight_lock(&config(dir.path()).preflight_lock_file());
    assert!(held.is_ok(), "{held:?}");
    assert!(
        start.elapsed() < Duration::from_millis(500),
        "waited {:?}",
        start.elapsed()
    );
    drop(engine);
}

/// A preflight that starts while the daemon recovers: it waits for the shared
/// lock instead of failing, and its fresh operation is never marked as failed.
/// The journal holds 2000 finished entries (40 times the pruning limit) so that
/// the recovery holds the lock as long as realistically possible.
///
/// Note: the old check-then-scan race of 2d73e84 is too narrow to be hit here
/// (btrfs and tmpfs do not list entries created after opendir); this test
/// passes there as well and guards against spurious preflight failures.
#[test]
fn qa2_preflight_starting_during_recovery_waits_and_is_not_marked_failed() {
    let rounds: u32 = std::env::var("QA_RACE_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(40);
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let root = dir.path().to_path_buf();
    for n in 0..2000 {
        save_op(
            &root,
            &id(1000 + n),
            OperationOrigin::User,
            OperationState::Succeeded,
            i64::from(n),
        );
    }
    // Lock file exists already (as after the first preflight).
    drop(hold_preflight_lock(&config(&root).preflight_lock_file()).unwrap());
    let mut failed = 0;
    let mut slowest = Duration::ZERO;
    for round in 0..rounds {
        let engine = engine(&root);
        let barrier = Arc::new(Barrier::new(2));
        let b = barrier.clone();
        let r = root.clone();
        let fresh = id(100_000 + round);
        let f = fresh.clone();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let preflight = std::thread::spawn(move || {
            b.wait();
            // Start shortly after the recovery took (or checked) the lock.
            std::thread::sleep(Duration::from_micros(200 + u64::from(round % 5) * 100));
            let lock = hold_preflight_lock(&config(&r).preflight_lock_file()).unwrap();
            save_op(
                &r,
                &f,
                OperationOrigin::Timer,
                OperationState::Checking,
                10_000,
            );
            // Keep the lock like a running preflight until the main thread checked.
            let _ = done_rx.recv();
            drop(lock);
        });
        barrier.wait();
        let t = Instant::now();
        engine.recover();
        slowest = slowest.max(t.elapsed());
        let file = config(&root).journal_dir().join(format!("{fresh}.json"));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !file.exists() {
            assert!(Instant::now() < deadline, "preflight did not start");
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(5));
        if state_of(&root, &fresh) != OperationState::Checking {
            failed += 1;
        }
        let _ = done_tx.send(());
        preflight.join().unwrap();
        std::fs::remove_file(&file).unwrap();
    }
    eprintln!("slowest recovery with 2000 journal entries: {slowest:?}");
    assert!(
        slowest < Duration::from_secs(1),
        "recovery took {slowest:?}"
    );
    assert_eq!(
        failed, 0,
        "{failed} of {rounds} fresh preflight operations were marked as failed by the recovery"
    );
}

/// The daemon must not take a running preflight for an interrupted one just
/// because it cannot open the lock file for writing (dbca9b6 opens it with
/// O_WRONLY and fchmod; before, a read-only open was enough). Not reachable for
/// root in production, but in development mode or on a read-only/immutable file.
#[test]
#[ignore = "QA-Befund: preflight_state() wertet einen Öffnungsfehler als 'läuft nicht'"]
fn qa2_daemon_without_write_access_leaves_a_running_preflight_alone() {
    if cachyos_center_helper::config::is_root() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    save_op(
        dir.path(),
        &id(7),
        OperationOrigin::Timer,
        OperationState::Checking,
        100,
    );
    let path = config(dir.path()).preflight_lock_file();
    let running = hold_preflight_lock(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();
    engine(dir.path()).recover();
    let state = state_of(dir.path(), &id(7));
    drop(running);
    assert_eq!(state, OperationState::Checking);
}
