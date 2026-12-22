//! Unabhängige QA-Tests zur Schlussprüfung von PR #7 (Stand 10a8d5a).
//!
//! Nur eigene Unix-Sockets im Temp-Verzeichnis, nie das echte Hyprland. Geprüft wird die
//! neue Regel „`connected_before` nach jedem Durchlauf“: genau ein `Reconnected` nach einer
//! Reihe von Fehlversuchen, keines vor der allerersten erfolgreichen Verbindung, und die
//! Reihenfolge der Ereignisse.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::ops::ControlFlow;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use cachyos_center_system::hyprland::{HyprEvent, HyprIpc};

struct FakeHypr {
    _dir: tempfile::TempDir,
    hypr: PathBuf,
    _control: UnixListener,
    ipc: HyprIpc,
}

impl FakeHypr {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let hypr = dir.path().join("hypr").join("qa3_test");
        std::fs::create_dir_all(&hypr).unwrap();
        let control = UnixListener::bind(hypr.join(".socket.sock")).unwrap();
        let runtime = dir.path().display().to_string();
        let ipc = HyprIpc::discover_with(|k| match k {
            "HYPRLAND_INSTANCE_SIGNATURE" => Some("qa3_test".into()),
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

/// Mehrere Fehlversuche (Socket fehlt etwa 1,2 s: Versuche bei 0; 0,5; 0,9; 1,3 s), dann
/// eine Verbindung mit einem Ereignis: Folge `D, D, …, D, Reconnected, Line`, also genau ein
/// `Reconnected`, und zwar direkt vor der ersten Zeile.
#[test]
fn qa3_several_failures_then_exactly_one_reconnected_before_the_first_line() {
    let hypr = FakeHypr::new();
    let path = hypr.event_path();
    let server = thread::spawn(move || {
        thread::sleep(Duration::from_millis(1200));
        let listener = UnixListener::bind(&path).unwrap();
        let (mut conn, _) = listener.accept().unwrap();
        conn.write_all(b"workspace>>1\n").unwrap();
    });
    let mut seen = Vec::new();
    hypr.ipc.follow_events(Duration::from_millis(400), |event| {
        let stop = matches!(event, HyprEvent::Line(_));
        seen.push(event);
        if stop || seen.len() > 50 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
    server.join().unwrap();
    eprintln!("Folge: {seen:?}");
    let n = seen.len();
    assert!(n >= 4, "{seen:?}");
    assert_eq!(seen[n - 1], HyprEvent::Line("workspace>>1".into()));
    assert_eq!(seen[n - 2], HyprEvent::Reconnected, "{seen:?}");
    assert!(
        seen[..n - 2].iter().all(|e| *e == HyprEvent::Disconnected),
        "vor dem Reconnected nur Disconnected erwartet: {seen:?}"
    );
    assert_eq!(
        seen.iter()
            .filter(|e| **e == HyprEvent::Reconnected)
            .count(),
        1
    );
}

/// Erste Verbindung gelingt sofort: kein `Reconnected` vor der ersten Zeile (die App liest
/// den Anfangszustand ohnehin). Nach einem Abriss folgt genau ein `Reconnected`.
#[test]
fn qa3_immediate_first_connection_has_no_reconnected() {
    let hypr = FakeHypr::new();
    let listener = UnixListener::bind(hypr.event_path()).unwrap();
    let server = thread::spawn(move || {
        for i in 0..2 {
            let (mut conn, _) = listener.accept().unwrap();
            conn.write_all(format!("workspace>>{i}\n").as_bytes())
                .unwrap();
        }
    });
    let mut seen = Vec::new();
    hypr.ipc.follow_events(Duration::from_millis(100), |event| {
        let stop = event == HyprEvent::Line("workspace>>1".into());
        seen.push(event);
        if stop || seen.len() > 20 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
    server.join().unwrap();
    assert_eq!(
        seen,
        vec![
            HyprEvent::Line("workspace>>0".into()),
            HyprEvent::Disconnected,
            HyprEvent::Reconnected,
            HyprEvent::Line("workspace>>1".into()),
        ]
    );
}

/// Break bei `Reconnected` beendet sofort (auch beim ersten Kontakt nach einem Fehlversuch),
/// ohne eine Zeile zu lesen.
#[test]
fn qa3_break_on_reconnected_after_failed_first_attempt_returns() {
    let hypr = FakeHypr::new();
    let path = hypr.event_path();
    let server = thread::spawn(move || {
        thread::sleep(Duration::from_millis(150));
        let listener = UnixListener::bind(&path).unwrap();
        let (mut conn, _) = listener.accept().unwrap();
        let _ = conn.write_all(b"workspace>>1\n");
    });
    let mut seen = Vec::new();
    hypr.ipc.follow_events(Duration::from_millis(100), |event| {
        let stop = event == HyprEvent::Reconnected;
        seen.push(event);
        if stop || seen.len() > 20 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
    server.join().unwrap();
    assert_eq!(seen.last(), Some(&HyprEvent::Reconnected), "{seen:?}");
    assert!(
        !seen.iter().any(|e| matches!(e, HyprEvent::Line(_))),
        "{seen:?}"
    );
}
