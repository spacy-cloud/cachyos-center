//! Unabhängige QA-Tests zur Nachprüfung von PR #7 (Stand fdc319a).
//!
//! Alles läuft gegen eigene Unix-Sockets in einem Temp-Verzeichnis, nie gegen das echte
//! Hyprland. Geprüft werden die neuen Zusagen: Eigentümerprüfung des Ereignis-Sockets,
//! Pause erst nach einem Ereignis zurücksetzen, Neuladen bei jedem `Disconnected` (Rate).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::ops::ControlFlow;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use cachyos_center_system::hyprland::{HyprEvent, HyprIpc, is_relevant_event};

struct FakeHypr {
    _dir: tempfile::TempDir,
    hypr: PathBuf,
    _control: UnixListener,
    ipc: HyprIpc,
}

impl FakeHypr {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let hypr = dir.path().join("hypr").join("qa2_test");
        std::fs::create_dir_all(&hypr).unwrap();
        let control = UnixListener::bind(hypr.join(".socket.sock")).unwrap();
        let runtime = dir.path().display().to_string();
        let ipc = HyprIpc::discover_with(|k| match k {
            "HYPRLAND_INSTANCE_SIGNATURE" => Some("qa2_test".into()),
            "XDG_RUNTIME_DIR" => Some(runtime.clone()),
            _ => None,
        })
        .unwrap();
        Self {
            _dir: dir,
            hypr,
            _control: control,
            ipc,
        }
    }

    fn event_path(&self) -> PathBuf {
        self.hypr.join(".socket2.sock")
    }
}

/// Nachbildung des Callbacks aus `background.rs` (Stand fdc319a) samt Entprellung der
/// Empfängerseite (300 ms schlafen, dann leeren). Zählt Sendungen und tatsächliche Neuladungen
/// (`emit`) in `duration`.
fn app_refreshes(ipc: &HyprIpc, max_pause: Duration, duration: Duration) -> (usize, usize) {
    let (tx, rx) = mpsc::channel::<()>();
    let start = Instant::now();
    let ipc = ipc.clone();
    let sender = thread::spawn(move || {
        let mut sent = 0usize;
        ipc.follow_events(max_pause, |event| {
            if start.elapsed() >= duration {
                return ControlFlow::Break(());
            }
            let changed = match event {
                HyprEvent::Line(line) => is_relevant_event(&line),
                HyprEvent::Reconnected | HyprEvent::Disconnected => true,
            };
            if changed {
                sent += 1;
                if tx.send(()).is_err() {
                    return ControlFlow::Break(());
                }
            }
            ControlFlow::Continue(())
        });
        sent
    });
    let mut emits = 0usize;
    while rx.recv().is_ok() {
        thread::sleep(Duration::from_millis(300));
        while rx.try_recv().is_ok() {}
        emits += 1;
    }
    (sender.join().unwrap(), emits)
}

/// Hyprland weg (kein Ereignis-Socket): Neuladen bei jedem `Disconnected` darf keine Flut sein.
/// Bei 30 s Höchstpause: Versuche bei 0; 0,5; 1,5; 3,5; 7,5 s, in 10 s also höchstens 5.
#[test]
fn qa2_refreshes_while_hyprland_is_away_back_off() {
    let hypr = FakeHypr::new();
    let (sent, emits) = app_refreshes(&hypr.ipc, Duration::from_secs(30), Duration::from_secs(10));
    eprintln!("Hyprland weg: {sent} Sendungen, {emits} Neuladungen in 10 s");
    assert!((3..=6).contains(&sent), "{sent}");
    assert!(emits <= sent);
}

/// Gegenstelle nimmt an und schließt sofort (kaputtes Hyprland): Die Rate fällt mit der Zeit.
#[test]
fn qa2_accept_and_close_refreshes_back_off() {
    let hypr = FakeHypr::new();
    let listener = UnixListener::bind(hypr.event_path()).unwrap();
    listener.set_nonblocking(true).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_server = Arc::clone(&stop);
    let accepted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let accepted_server = Arc::clone(&accepted);
    let server = thread::spawn(move || {
        while !stop_server.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((conn, _)) => {
                    accepted_server.fetch_add(1, Ordering::Relaxed);
                    drop(conn);
                }
                Err(_) => thread::sleep(Duration::from_millis(5)),
            }
        }
    });
    let (sent, emits) = app_refreshes(&hypr.ipc, Duration::from_secs(30), Duration::from_secs(10));
    stop.store(true, Ordering::Relaxed);
    server.join().unwrap();
    let accepted = accepted.load(Ordering::Relaxed);
    eprintln!(
        "accept+close: {accepted} Verbindungen, {sent} Sendungen, {emits} Neuladungen in 10 s"
    );
    // Verbindungen bei 0; 0,5; 1,5; 3,5; 7,5 s => 5 (Untergrenze: es wird weiter versucht).
    assert!((4..=6).contains(&accepted), "{accepted}");
}

/// Schlimmster Fall für die neue Rücksetzregel: Gegenstelle schickt je Verbindung genau ein
/// Ereignis und schließt. Die Pause wird jedes Mal auf 0,5 s zurückgesetzt. Gemessen wird die
/// Neuladerate (nur ein Messwert; kein Busy-Loop erlaubt).
#[test]
fn qa2_one_event_per_connection_peer_rate() {
    let hypr = FakeHypr::new();
    let listener = UnixListener::bind(hypr.event_path()).unwrap();
    listener.set_nonblocking(true).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_server = Arc::clone(&stop);
    let server = thread::spawn(move || {
        let mut n = 0usize;
        while !stop_server.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut conn, _)) => {
                    n += 1;
                    let _ = conn.write_all(b"workspace>>1\n");
                }
                Err(_) => thread::sleep(Duration::from_millis(5)),
            }
        }
        n
    });
    let (sent, emits) = app_refreshes(&hypr.ipc, Duration::from_secs(30), Duration::from_secs(5));
    stop.store(true, Ordering::Relaxed);
    let accepted = server.join().unwrap();
    eprintln!(
        "ein Ereignis je Verbindung: {accepted} Verbindungen, {sent} Sendungen, {emits} Neuladungen in 5 s"
    );
    // Höchstens alle 0,5 s eine Verbindung: in 5 s also höchstens etwa 11.
    assert!(accepted <= 12, "{accepted}");
}

/// Erste Verbindung gelingt erst nach einem Fehlversuch (Ereignis-Socket kommt später als der
/// Befehls-Socket). Wird danach `Reconnected` gemeldet, damit die Ansicht neu liest?
#[test]
#[ignore = "Befund (Kleinigkeit): erster erfolgreicher Kontakt nach Fehlversuch meldet kein Reconnected"]
fn qa2_late_first_connection_reports_reconnected() {
    let hypr = FakeHypr::new();
    let path = hypr.event_path();
    let server = thread::spawn(move || {
        thread::sleep(Duration::from_millis(200));
        let listener = UnixListener::bind(&path).unwrap();
        let (mut conn, _) = listener.accept().unwrap();
        conn.write_all(b"workspace>>1\n").unwrap();
    });
    let mut seen = Vec::new();
    hypr.ipc.follow_events(Duration::from_millis(100), |event| {
        let stop = matches!(event, HyprEvent::Line(_));
        seen.push(event);
        if stop || seen.len() > 20 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
    server.join().unwrap();
    eprintln!("später erster Kontakt: {seen:?}");
    assert!(
        seen.contains(&HyprEvent::Reconnected),
        "kein Reconnected nach spätem erstem Kontakt: {seen:?}"
    );
}

/// Eigentümerprüfung: eine normale Datei oder ein Verzeichnis an Stelle des Sockets wird
/// abgelehnt, ohne zu verbinden.
#[test]
fn qa2_non_socket_at_event_path_is_rejected() {
    let hypr = FakeHypr::new();
    std::fs::write(hypr.event_path(), b"kein socket").unwrap();
    let err = hypr
        .ipc
        .events()
        .err()
        .expect("Datei muss abgelehnt werden");
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
    std::fs::remove_file(hypr.event_path()).unwrap();
    std::fs::create_dir(hypr.event_path()).unwrap();
    let err = hypr
        .ipc
        .events()
        .err()
        .expect("Verzeichnis muss abgelehnt werden");
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
}

/// Ein Symlink, der auf einen eigenen Socket im selben Verzeichnis zeigt, wird ebenfalls
/// abgelehnt (strikt wie beim Befehls-Socket); ein echter eigener Socket wird angenommen.
#[test]
fn qa2_own_socket_accepted_symlink_to_own_socket_rejected() {
    let hypr = FakeHypr::new();
    let real = hypr.hypr.join("real.sock");
    let listener = UnixListener::bind(&real).unwrap();
    std::os::unix::fs::symlink(&real, hypr.event_path()).unwrap();
    assert_eq!(
        hypr.ipc.events().err().map(|e| e.kind()),
        Some(std::io::ErrorKind::PermissionDenied)
    );
    std::fs::remove_file(hypr.event_path()).unwrap();
    drop(listener);
    let listener = UnixListener::bind(hypr.event_path()).unwrap();
    let server = thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        conn.write_all(b"workspace>>ok\n").unwrap();
    });
    let lines: Vec<String> = hypr.ipc.events().unwrap().collect();
    server.join().unwrap();
    assert_eq!(lines, vec!["workspace>>ok"]);
}

/// Nach einem Ereignis wird die Pause zurückgesetzt: Zuerst wächst sie (Socket fehlt), dann
/// liefert eine Verbindung ein Ereignis und schließt; der nächste Versuch folgt nach 0,5 s,
/// nicht nach der gewachsenen Pause.
#[test]
fn qa2_pause_resets_after_an_event() {
    let hypr = FakeHypr::new();
    let path = hypr.event_path();
    let start = Instant::now();
    let (conn_tx, conn_rx) = mpsc::channel::<Instant>();
    let server = thread::spawn(move || {
        // Zwei Fehlversuche abwarten (0 s und 0,5 s), dann erst binden.
        thread::sleep(Duration::from_millis(700));
        let listener = UnixListener::bind(&path).unwrap();
        for i in 0..2 {
            let (mut conn, _) = listener.accept().unwrap();
            conn_tx.send(Instant::now()).unwrap();
            conn.write_all(format!("workspace>>{i}\n").as_bytes())
                .unwrap();
        }
    });
    hypr.ipc.follow_events(Duration::from_secs(30), |event| {
        if event == HyprEvent::Line("workspace>>1".into())
            || start.elapsed() > Duration::from_secs(15)
        {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
    server.join().unwrap();
    let first = conn_rx.recv().unwrap();
    let second = conn_rx.recv().unwrap();
    let gap = second - first;
    eprintln!("Abstand der Verbindungen nach einem Ereignis: {gap:?}");
    assert!(gap >= Duration::from_millis(450), "{gap:?}");
    assert!(
        gap < Duration::from_millis(900),
        "Pause nicht zurückgesetzt: {gap:?}"
    );
}
