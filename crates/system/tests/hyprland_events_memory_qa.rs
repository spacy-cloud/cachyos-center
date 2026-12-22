//! QA zu PR #7: Eine riesige Zeile ohne Zeilenende darf den Speicher nicht wachsen lassen.
//!
//! Eigene Testdatei, damit der Spitzenwert (`VmHWM`) nur diesen Prozess misst.

// Hilfsfunktionen außerhalb von `#[test]` fallen nicht unter `allow-unwrap-in-tests`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::os::unix::net::UnixListener;
use std::thread;

use cachyos_center_system::hyprland::HyprIpc;

fn peak_rss_kib() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    status
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        .unwrap()
}

#[test]
fn qa_huge_line_without_newline_keeps_memory_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let hypr = dir.path().join("hypr").join("qa_mem");
    std::fs::create_dir_all(&hypr).unwrap();
    let _control = UnixListener::bind(hypr.join(".socket.sock")).unwrap();
    let listener = UnixListener::bind(hypr.join(".socket2.sock")).unwrap();
    let runtime = dir.path().display().to_string();
    let ipc = HyprIpc::discover_with(|k| match k {
        "HYPRLAND_INSTANCE_SIGNATURE" => Some("qa_mem".into()),
        "XDG_RUNTIME_DIR" => Some(runtime.clone()),
        _ => None,
    })
    .unwrap();

    const TOTAL: usize = 512 * 1024 * 1024;
    let server = thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        let chunk = vec![b'x'; 1024 * 1024];
        for _ in 0..TOTAL / chunk.len() {
            conn.write_all(&chunk).unwrap();
        }
        // Zeilenende erst ganz am Ende, danach ein normales Ereignis.
        conn.write_all(b"\nworkspace>>1\n").unwrap();
    });
    // Erst nach dem Start des Servers messen; der Server-Puffer ist 1 MiB.
    let before = peak_rss_kib();
    let lines: Vec<String> = ipc.events().unwrap().collect();
    server.join().unwrap();
    let after = peak_rss_kib();
    eprintln!("VmHWM vorher {before} KiB, nachher {after} KiB, 512 MiB ohne Zeilenende gelesen");
    assert_eq!(lines, vec!["workspace>>1"]);
    // Erlaubt: Puffer bis 64 KiB plus Lesepuffer und Rauschen; 512 MiB wären sofort sichtbar.
    assert!(
        after.saturating_sub(before) < 16 * 1024,
        "Speicher um {} KiB gewachsen",
        after - before
    );
}
