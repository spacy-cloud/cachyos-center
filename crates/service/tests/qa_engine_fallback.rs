#![allow(clippy::unwrap_used)]
//! QA (PR #10): when the preferred LaTeX engine fails, the next one is used.
//! Own test binary: it replaces PATH for the whole process. Needs pdflatex.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use cachyos_center_core::security::{ExportFormat, ReportBlock, ReportDocument};
use cachyos_center_service::security_export::{export_to, support};

fn script(path: &Path, body: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn broken_lualatex_falls_back_to_pdflatex() {
    if !Path::new("/usr/bin/pdflatex").is_file() || !Path::new("/usr/bin/kpsewhich").is_file() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let marker = tmp.path().join("lualatex-was-called");
    // lualatex looks complete (format and luaotfload "found") but always fails.
    script(
        &bin.join("lualatex"),
        &format!(
            "touch '{}'; echo '! fake failure'; exit 1",
            marker.display()
        ),
    );
    script(
        &bin.join("kpsewhich"),
        "case \"$*\" in *lualatex.fmt*|*luaotfload-main.lua*) echo /fake/$1; exit 0;; esac\nexec /usr/bin/kpsewhich \"$@\"",
    );
    // PATH is process-wide: run the check in a child copy of this test binary.
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "fallback_child",
            "--include-ignored",
            "--nocapture",
        ])
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("QA_TMP", tmp.path())
        .status()
        .unwrap();
    assert!(status.success(), "fallback check failed");
}

#[test]
#[ignore = "run by broken_lualatex_falls_back_to_pdflatex with a fake PATH"]
fn fallback_child() {
    let Some(tmp) = std::env::var_os("QA_TMP").map(std::path::PathBuf::from) else {
        return;
    };
    let marker = tmp.join("lualatex-was-called");
    let s = support().unwrap();
    assert_eq!(s.pdf_engine.as_deref(), Some("lualatex"));

    let doc = ReportDocument {
        title: "Bericht".into(),
        meta: vec![],
        blocks: vec![ReportBlock::Paragraph {
            text: "Fallback".into(),
        }],
        file_stem: "fallback".into(),
    };
    let out = tmp.join("out");
    let work = tmp.join("work");
    let path = export_to(&doc, ExportFormat::Pdf, &out, &work).unwrap();
    assert!(marker.exists(), "lualatex was not tried first");
    assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF"));
    assert!(!work.exists());
}
