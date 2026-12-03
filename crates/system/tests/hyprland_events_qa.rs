//! Unabhängige QA-Tests zu PR #7 (Hyprland-Ereignisstrom).
//!
//! Alles läuft gegen eigene Unix-Sockets in einem Temp-Verzeichnis, nie gegen das echte
//! Hyprland. Die Tests nutzen nur die öffentliche Schnittstelle (`discover_with`, `events`,
//! `follow_events`).

// Hilfsfunktionen außerhalb von `#[test]` fallen nicht unter `allow-unwrap-in-tests`.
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

/// Grenze aus dem PR (64 KiB); hier bewusst hart kodiert, damit eine Änderung auffällt.
const LIMIT: usize = 64 * 1024;

struct FakeHypr {
    _dir: tempfile::TempDir,
    hypr: PathBuf,
    _control: UnixListener,
    ipc: HyprIpc,
}

impl FakeHypr {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let hypr = dir.path().join("hypr").join("qa_test");
        std::fs::create_dir_all(&hypr).unwrap();
        let control = UnixListener::bind(hypr.join(".socket.sock")).unwrap();
        let runtime = dir.path().display().to_string();
        let ipc = HyprIpc::discover_with(|k| match k {
            "HYPRLAND_INSTANCE_SIGNATURE" => Some("qa_test".into()),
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

    /// Server, der genau einmal annimmt, `data` schreibt und schließt.
    fn serve_once(&self, data: Vec<u8>) -> thread::JoinHandle<()> {
        let listener = UnixListener::bind(self.event_path()).unwrap();
        thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            // Der Leser darf vorzeitig aufhören; Schreibfehler sind dann egal.
            let _ = conn.write_all(&data);
        })
    }
}

fn collect_once(data: Vec<u8>) -> Vec<String> {
    let hypr = FakeHypr::new();
    let server = hypr.serve_once(data);
    let lines: Vec<String> = hypr.ipc.events().unwrap().collect();
    server.join().unwrap();
    lines
}

#[test]
fn qa_non_utf8_title_does_not_end_the_stream_over_a_real_socket() {
    let data = [
        b"workspace>>1\n".as_slice(),
        b"activewindow>>firefox,\xc3\x28 \xf0\x28\x8c\x28 \xff\n",
        b"workspace>>2\n",
    ]
    .concat();
    let lines = collect_once(data);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(lines[2], "workspace>>2");
    assert!(lines[1].contains('\u{FFFD}'));
}

#[test]
fn qa_line_exactly_at_the_limit_is_kept_one_more_byte_is_skipped() {
    let prefix = b"activewindow>>".len();
    let mut at_limit = b"activewindow>>".to_vec();
    at_limit.extend(std::iter::repeat_n(b'a', LIMIT - prefix));
    assert_eq!(at_limit.len(), LIMIT);
    let mut over_limit = b"activewindow>>".to_vec();
    over_limit.extend(std::iter::repeat_n(b'b', LIMIT - prefix + 1));

    let mut data = b"workspace>>1\n".to_vec();
    data.extend_from_slice(&at_limit);
    data.push(b'\n');
    data.extend_from_slice(&over_limit);
    data.push(b'\n');
    data.extend_from_slice(b"workspace>>2\n");
    let lines = collect_once(data);
    assert_eq!(
        lines.len(),
        3,
        "Zeilenlängen: {:?}",
        lines.iter().map(String::len).collect::<Vec<_>>()
    );
    assert_eq!(lines[0], "workspace>>1");
    assert_eq!(lines[1].len(), LIMIT);
    assert_eq!(lines[2], "workspace>>2");
}

#[test]
fn qa_several_overlong_lines_in_a_row_and_an_empty_line() {
    let mut data = Vec::new();
    for _ in 0..5 {
        data.extend(std::iter::repeat_n(b'z', 3 * LIMIT));
        data.push(b'\n');
    }
    data.extend_from_slice(b"\nworkspace>>9\n");
    let lines = collect_once(data);
    assert_eq!(lines, vec!["".to_string(), "workspace>>9".to_string()]);
}

#[test]
fn qa_crlf_and_nul_bytes() {
    let data = b"workspace>>1\r\nfocusedmon>>DP-1,\x00\x00\nworkspace>>2\n".to_vec();
    let lines = collect_once(data);
    assert_eq!(lines.len(), 3, "{lines:?}");
    // Anders als `lines()` bleibt `\r` erhalten; der Relevanzfilter ist davon unberührt.
    assert_eq!(lines[0], "workspace>>1\r");
    assert!(is_relevant_event(&lines[0]));
    assert_eq!(lines[1], "focusedmon>>DP-1,\0\0");
    assert!(is_relevant_event(&lines[1]));
    assert_eq!(lines[2], "workspace>>2");
}

#[test]
fn qa_many_short_events_arrive_completely_and_in_order() {
    const N: usize = 200_000;
    let mut data = Vec::with_capacity(N * 16);
    for i in 0..N {
        data.extend_from_slice(format!("workspace>>{i}\n").as_bytes());
    }
    let start = Instant::now();
    let lines = collect_once(data);
    let elapsed = start.elapsed();
    assert_eq!(lines.len(), N);
    assert_eq!(lines[N - 1], format!("workspace>>{}", N - 1));
    assert!(
        lines
            .iter()
            .enumerate()
            .all(|(i, l)| *l == format!("workspace>>{i}"))
    );
    assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
}

#[test]
fn qa_connection_closed_in_the_middle_of_a_line_drops_the_fragment_and_reconnects() {
    let hypr = FakeHypr::new();
    let listener = UnixListener::bind(hypr.event_path()).unwrap();
    let server = thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        conn.write_all(b"workspace>>1\nworkspace>>halb").unwrap();
        drop(conn);
        let (mut conn, _) = listener.accept().unwrap();
        conn.write_all(b"workspace>>2\n").unwrap();
    });
    let mut seen = Vec::new();
    hypr.ipc.follow_events(Duration::from_millis(100), |event| {
        let stop = event == HyprEvent::Line("workspace>>2".into());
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
            HyprEvent::Line("workspace>>1".into()),
            HyprEvent::Disconnected,
            HyprEvent::Reconnected,
            HyprEvent::Line("workspace>>2".into()),
        ]
    );
}

/// Zählt `Disconnected`, bis `duration` vorbei ist.
fn count_disconnects(ipc: &HyprIpc, max_pause: Duration, duration: Duration) -> (usize, usize) {
    let start = Instant::now();
    let mut disconnected = 0;
    let mut reconnected = 0;
    ipc.follow_events(max_pause, |event| {
        match event {
            HyprEvent::Disconnected => disconnected += 1,
            HyprEvent::Reconnected => reconnected += 1,
            HyprEvent::Line(_) => {}
        }
        if start.elapsed() >= duration {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
    (disconnected, reconnected)
}

#[test]
fn qa_missing_socket_backs_off_instead_of_spinning() {
    let hypr = FakeHypr::new();
    // Kein .socket2.sock: Pausen 0,5 s, 1 s, 2 s, 2 s ... in 4 s also höchstens etwa 5 Versuche.
    let (disconnected, reconnected) =
        count_disconnects(&hypr.ipc, Duration::from_secs(2), Duration::from_secs(4));
    assert!(
        (3..=6).contains(&disconnected),
        "{disconnected} Versuche in 4 s"
    );
    assert_eq!(reconnected, 0);
}

#[test]
fn qa_stale_socket_file_without_listener_backs_off() {
    let hypr = FakeHypr::new();
    // Hyprland abgestürzt: Socket-Datei bleibt liegen, niemand hört mehr zu.
    drop(UnixListener::bind(hypr.event_path()).unwrap());
    assert!(hypr.event_path().exists());
    let (disconnected, _) =
        count_disconnects(&hypr.ipc, Duration::from_secs(2), Duration::from_secs(4));
    assert!(
        (3..=6).contains(&disconnected),
        "{disconnected} Versuche in 4 s"
    );
}

/// Befund: Eine Gegenstelle, die annimmt und sofort schließt, setzt die Pause jedes Mal auf
/// 0,5 s zurück. Es gibt keinen Busy-Loop, aber auch kein Wachstum der Pause; jeder Zyklus
/// meldet `Reconnected` (in der App: ein Neuladen der Hyprland-Ansicht je Zyklus).
#[test]
fn qa_accept_and_close_peer_reconnects_at_a_fixed_rate() {
    let hypr = FakeHypr::new();
    let listener = UnixListener::bind(hypr.event_path()).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_server = Arc::clone(&stop);
    listener.set_nonblocking(true).unwrap();
    let server = thread::spawn(move || {
        while !stop_server.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((conn, _)) => drop(conn),
                Err(_) => thread::sleep(Duration::from_millis(5)),
            }
        }
    });
    let (disconnected, reconnected) =
        count_disconnects(&hypr.ipc, Duration::from_secs(30), Duration::from_secs(4));
    stop.store(true, Ordering::Relaxed);
    server.join().unwrap();
    eprintln!("accept+close: {disconnected} Disconnected, {reconnected} Reconnected in 4 s");
    // Kein Busy-Loop ...
    assert!(disconnected <= 10, "{disconnected}");
    // ... aber die Pause wächst nicht (bei wachsender Pause wären es höchstens 3).
    assert!(reconnected >= 6, "{reconnected}");
}

/// Befund (Sicherheit, gering): `.socket2.sock` wird weder bei `discover` noch beim Neuverbinden
/// mit `is_own_socket` geprüft; ein Symlink auf einen fremden Socket wird angenommen.
#[test]
fn qa_symlinked_event_socket_is_followed() {
    let hypr = FakeHypr::new();
    let elsewhere = tempfile::tempdir().unwrap();
    let foreign = elsewhere.path().join("foreign.sock");
    let listener = UnixListener::bind(&foreign).unwrap();
    std::os::unix::fs::symlink(&foreign, hypr.event_path()).unwrap();
    let server = thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        conn.write_all(b"workspace>>untergeschoben\n").unwrap();
    });
    let lines: Vec<String> = hypr.ipc.events().unwrap().collect();
    server.join().unwrap();
    assert_eq!(lines, vec!["workspace>>untergeschoben"]);
}

/// Die Schleife endet sofort, wenn der Aufrufer bei `Disconnected` abbricht, auch wenn der
/// Socket fehlt.
#[test]
fn qa_break_on_disconnected_returns_immediately() {
    let hypr = FakeHypr::new();
    let start = Instant::now();
    hypr.ipc
        .follow_events(Duration::from_secs(30), |_| ControlFlow::Break(()));
    assert!(start.elapsed() < Duration::from_millis(200));
}

/// Nachbildung des Callbacks aus `background.rs`: Ist das Fenster (der Empfänger) weg, während
/// Hyprland weg ist, endet der Thread nie, weil bei `Disconnected` nichts gesendet wird.
/// Erwartet wäre ein Ende spätestens nach einer Pause.
#[test]
#[ignore = "Befund: Thread aus background.rs endet nicht, solange Hyprland weg ist"]
fn qa_background_callback_ends_when_receiver_is_gone_while_hyprland_is_away() {
    let hypr = FakeHypr::new();
    let ipc = hypr.ipc.clone();
    let (tx, rx) = tokio_like_channel();
    drop(rx);
    let (done_tx, done_rx) = mpsc::channel();
    thread::spawn(move || {
        ipc.follow_events(Duration::from_secs(30), |event| {
            let changed = match event {
                HyprEvent::Line(line) => is_relevant_event(&line),
                HyprEvent::Reconnected => true,
                HyprEvent::Disconnected => false,
            };
            if changed && tx.send(()).is_err() {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        });
        let _ = done_tx.send(());
    });
    assert!(
        done_rx.recv_timeout(Duration::from_secs(5)).is_ok(),
        "Thread läuft nach 5 s noch"
    );
    drop(hypr);
}

/// Ein `std`-Kanal verhält sich hier wie der `tokio`-Kanal der App (`send` scheitert, sobald
/// der Empfänger weg ist).
fn tokio_like_channel() -> (mpsc::Sender<()>, mpsc::Receiver<()>) {
    mpsc::channel()
}
