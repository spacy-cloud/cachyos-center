#![allow(clippy::unwrap_used)]
//! QA zu PR #6: `config::read` und `PackageService::new` bei ungewöhnlichen
//! pacman-Konfigurationen. Alle Fälle laufen in einem Test, weil einer davon
//! `PATH` des Prozesses ändert.

use std::path::{Path, PathBuf};

use cachyos_center_packages::PackageService;
use cachyos_center_packages::config::{self, DEFAULT_LOG_FILE};

fn conf(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("pacman.conf");
    std::fs::write(&path, body).unwrap();
    path
}

#[test]
fn log_file_edge_cases() {
    if !Path::new("/usr/bin/pacman-conf").exists() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();

    // Leeres `LogFile =`: Standard.
    let (_, log) = config::read(Some(&conf(dir.path(), "[options]\nLogFile =\n"))).unwrap();
    assert_eq!(log, PathBuf::from(DEFAULT_LOG_FILE));

    // Mehrfach gesetzt: pacman nimmt den ersten Wert, `read` auch.
    let (_, log) = config::read(Some(&conf(
        dir.path(),
        "[options]\nLogFile = /a/erstes.log\nLogFile = /b/zweites.log\n",
    )))
    .unwrap();
    assert_eq!(log, PathBuf::from("/a/erstes.log"));

    // Leerzeichen und Umlaute bleiben erhalten.
    let (_, log) = config::read(Some(&conf(
        dir.path(),
        "[options]\nLogFile = /var/log/mit leer zeichen/pacmän.log\n",
    )))
    .unwrap();
    assert_eq!(log, PathBuf::from("/var/log/mit leer zeichen/pacmän.log"));

    // Relativer Wert: wird unverändert übernommen (Hinweis im Bericht: hängt vom
    // Arbeitsverzeichnis des lesenden Prozesses ab).
    let (_, log) = config::read(Some(&conf(
        dir.path(),
        "[options]\nLogFile = rel/pacman.log\n",
    )))
    .unwrap();
    assert!(log.is_relative(), "{log:?}");

    // Unlesbare Datei: Fehler, keine Panik.
    let missing = dir.path().join("fehlt.conf");
    assert!(config::read(Some(&missing)).is_err());

    // Kaputte Syntax.
    assert!(config::read(Some(&conf(dir.path(), "[options\nLogFile = /x\n"))).is_err());

    // Ohne `pacman-conf` im PATH: `read` scheitert, `PackageService::new` fällt auf den
    // Standardpfad zurück und meldet den Konfigurationsfehler, statt zu paniken.
    let old_path = std::env::var_os("PATH");
    // SAFETY (Rust 2024): einziger Test dieses Binaries, keine anderen Threads lesen PATH.
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var("PATH", dir.path().join("leer"));
    }
    let res = config::read(None);
    let service = PackageService::new(dir.path().join("db"), dir.path().join("state.json"));
    #[allow(unsafe_code)]
    unsafe {
        match old_path {
            Some(p) => std::env::set_var("PATH", p),
            None => std::env::remove_var("PATH"),
        }
    }
    assert!(res.is_err(), "pacman-conf missing must be an error");
    assert_eq!(service.log_path(), Path::new(DEFAULT_LOG_FILE));
    assert!(service.config().is_err());
}
