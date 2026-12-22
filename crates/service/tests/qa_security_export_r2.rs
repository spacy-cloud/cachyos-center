#![allow(clippy::unwrap_used)]
//! QA round 2 (PR #10, b138dba): `tex_cell` with `\discretionary`, `write_new`.

use std::path::Path;
use std::process::Command;

use cachyos_center_core::security::{ExportFormat, ReportBlock, ReportDocument};
use cachyos_center_service::security_export::{export_to, md, render_latex, tex_cell};

const SENTINEL: &str = "QAENDSENTINEL";

fn have(program: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {program}")])
        .output()
        .is_ok_and(|o| o.status.success())
}

fn table_doc(headers: Vec<String>, rows: Vec<Vec<String>>) -> ReportDocument {
    ReportDocument {
        title: "QA".into(),
        meta: vec![],
        blocks: vec![
            ReportBlock::Table { headers, rows },
            ReportBlock::Paragraph {
                text: SENTINEL.into(),
            },
        ],
        file_stem: "qa".into(),
    }
}

/// Compiles with the app's flags; returns the text of the PDF or `None`.
fn compile(doc: &ReportDocument, work: &Path) -> Option<String> {
    std::fs::create_dir_all(work).unwrap();
    std::fs::write(work.join("report.tex"), render_latex(doc, "pdflatex")).unwrap();
    let ok = Command::new("timeout")
        .args(["60", "pdflatex"])
        .args([
            "-no-shell-escape",
            "-interaction=nonstopmode",
            "-halt-on-error",
            "report.tex",
        ])
        .current_dir(work)
        .env("openin_any", "p")
        .env("openout_any", "p")
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success();
    if !ok {
        return None;
    }
    let out = Command::new("pdftotext")
        .args(["-enc", "UTF-8"])
        .arg(work.join("report.pdf"))
        .arg("-")
        .output()
        .unwrap();
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn squash(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Every backslash in `tex_cell` output starts an escape of `tex` or the break point.
#[test]
fn tex_cell_emits_only_known_control_sequences() {
    let allowed = [
        "\\discretionary{}{}{}",
        "\\textbackslash{}",
        "\\{",
        "\\}",
        "\\$",
        "\\&",
        "\\#",
        "\\%",
        "\\_",
        "\\textasciicircum{}",
        "\\textasciitilde{}",
        "\\textless{}",
        "\\textgreater{}",
        "\\textbar{}",
        "\\textquotedbl{}",
        "\\textquotesingle{}",
        "\\textasciigrave{}",
        "\\ldots{}",
        "\\textperiodcentered{}",
        "\\times",
        "\\approx",
        "\\geq",
        "\\leq",
        "\\rightarrow",
    ];
    let inputs = [
        "123456789\\input{x}".to_string(),
        "aaaaaaaaa{bbbbbbbbb}cccccccc%".into(),
        "::::////....----____@@@@,,,,".into(),
        "\\\\\\\\\\\\\\\\\\\\\\\\\\\\\\\\\\\\\\\\".into(),
        "^^5c^^5c^^5c^^5c^^5c".into(),
        "x".repeat(2000),
        "ä\u{a0}×≈→…–—·″".repeat(5),
    ];
    for latin1 in [true, false] {
        for input in &inputs {
            let out = tex_cell(input, latin1);
            let mut rest = out.as_str();
            while let Some(i) = rest.find('\\') {
                rest = &rest[i..];
                let a = allowed
                    .iter()
                    .find(|a| rest.starts_with(**a))
                    .unwrap_or_else(|| panic!("foreign control sequence in {out:?}"));
                rest = &rest[a.len()..];
            }
            // Braces stay balanced (escaped braces aside).
            let body = out.replace("\\{", "").replace("\\}", "");
            assert_eq!(body.matches('{').count(), body.matches('}').count());
        }
    }
}

/// Escapes on a break position (10th character, after separators), every
/// Latin-1 character there, T1 ligature candidates: all must compile with
/// pdflatex/T1 and show up literally, without inserted hyphens.
#[test]
fn tex_cell_compiles_with_pdflatex_and_keeps_text() {
    if !have("pdflatex") || !have("pdftotext") {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut rows: Vec<Vec<String>> = vec![
        vec!["123456789\\abc".into(), "x".into()],
        vec!["123456789{abc".into(), "x".into()],
        vec!["123456789}abc".into(), "x".into()],
        vec!["123456789%abc".into(), "x".into()],
        vec!["123456789#abc".into(), "x".into()],
        vec!["123456789&abc".into(), "x".into()],
        vec!["123456789$abc".into(), "x".into()],
        vec!["123456789_abc".into(), "x".into()],
        vec!["123456789^abc".into(), "x".into()],
        vec!["123456789~abc".into(), "x".into()],
        vec!["[a:b]--c''d``e<<f>>g!`h?`".into(), "*x".into()],
        vec!["fe80::1c1b:fba6:9841:795a%enp5s0".into(), "x".into()],
        vec!["2001:0db8:85a3:0000:0000:8a2e:0370:7334".into(), "x".into()],
        vec!["a".repeat(64), "b".repeat(64)],
    ];
    for c in (0xa0u32..=0xff).filter_map(char::from_u32) {
        rows.push(vec![format!("123456789{c}x"), format!("{c}")]);
    }
    let headers = vec!["[Benutzer]".to_string(), "*Anzahl".into()];
    let mut narrow = headers.clone();
    narrow.extend((0..6).map(|i| format!("Spalte{i}")));
    let wide_rows: Vec<Vec<String>> = rows
        .iter()
        .map(|r| {
            let mut r = r.clone();
            r.extend((0..6).map(|_| "y".to_string()));
            r
        })
        .collect();
    for (name, doc) in [
        ("two", table_doc(headers, rows.clone())),
        ("eight", table_doc(narrow, wide_rows)),
    ] {
        let text = compile(&doc, &tmp.path().join(name))
            .unwrap_or_else(|| panic!("pdflatex failed ({name} columns)"));
        let hay = squash(&text);
        assert!(hay.contains(SENTINEL));
        let mut missing = Vec::new();
        for row in &rows {
            let cell = &row[0];
            if cell.contains('\u{ad}') {
                continue; // soft hyphen is invisible by design
            }
            // pdftotext renders the no-break space as a space; '~' and "''" etc. stay.
            let needle = squash(&cell.replace('\u{a0}', " "));
            if !hay.contains(&needle) {
                missing.push(cell.clone());
            }
        }
        if name == "two" {
            assert!(
                missing.is_empty(),
                "{name}: not shown literally: {missing:?}"
            );
        } else {
            // Narrow columns wrap; pdftotext then interleaves the columns, so only
            // check that no hyphen was inserted at a break.
            let hyphenated: Vec<_> = text
                .split_whitespace()
                .filter(|w| w.ends_with('-') && !w.contains("--"))
                .collect();
            assert!(
                hyphenated.is_empty(),
                "{name}: hyphen inserted: {hyphenated:?}"
            );
        }
    }
}

#[test]
fn md_neutralises_url_and_obsidian_syntax_but_keeps_text() {
    for (input, bad) in [
        ("https://evil.example/x", "https://"),
        ("HTTPS://evil.example", "HTTPS://"),
        ("ftp://evil.example", "ftp://"),
        ("www.evil.example", "www."),
        ("WwW.evil.example", "WwW."),
        ("%%", "%%"),
        ("==mark==", "=="),
        ("&#124;", "&#"),
    ] {
        let out = md(input);
        assert!(!out.contains(bad), "{input:?} -> {out:?}");
        // Removing the escapes gives the input back.
        assert_eq!(out.replace('\\', ""), input.replace('\\', ""));
    }
    // GFM also autolinks e-mail addresses ("extended email autolink").
    let mail = md("root@evil.example");
    assert!(
        mail.contains('\\'),
        "e-mail address stays an autolink: {mail}"
    );
}

#[test]
fn write_new_skips_every_existing_entry_type() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let doc = table_doc(vec!["a".into()], vec![vec!["1".into()]]);
    // qa.md: directory, qa-2.md: dangling symlink, qa-3.md: symlink to a file,
    // qa-4.md: FIFO, qa-5.md: read-only file.
    std::fs::create_dir(dir.join("qa.md")).unwrap();
    std::os::unix::fs::symlink(tmp.path().join("nowhere"), dir.join("qa-2.md")).unwrap();
    std::fs::write(tmp.path().join("victim"), "VICTIM").unwrap();
    std::os::unix::fs::symlink(tmp.path().join("victim"), dir.join("qa-3.md")).unwrap();
    assert!(
        Command::new("mkfifo")
            .arg(dir.join("qa-4.md"))
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(dir.join("qa-5.md"), "OLD").unwrap();
    let mut perm = std::fs::metadata(dir.join("qa-5.md"))
        .unwrap()
        .permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(dir.join("qa-5.md"), perm).unwrap();

    let path = export_to(&doc, ExportFormat::Markdown, &dir, &tmp.path().join("w")).unwrap();
    assert_eq!(path, dir.join("qa-6.md"));
    assert!(!tmp.path().join("nowhere").exists());
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("victim")).unwrap(),
        "VICTIM"
    );
    assert_eq!(std::fs::read_to_string(dir.join("qa-5.md")).unwrap(), "OLD");
}

#[test]
fn write_new_reports_errors_instead_of_looping() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("ro");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o555)).unwrap();
    let doc = table_doc(vec!["a".into()], vec![vec!["1".into()]]);
    let start = std::time::Instant::now();
    let result = export_to(&doc, ExportFormat::Markdown, &dir, &tmp.path().join("w"));
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    assert!(result.is_err());
    assert!(start.elapsed().as_secs() < 2);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
}

#[test]
fn write_new_is_safe_under_concurrent_exports() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("out");
    let doc = table_doc(vec!["a".into()], vec![vec!["1".into()]]);
    let paths: Vec<_> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..16)
            .map(|i| {
                let (doc, dir, work) = (&doc, &dir, tmp.path().join(format!("w{i}")));
                s.spawn(move || export_to(doc, ExportFormat::Markdown, dir, &work).unwrap())
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let unique: std::collections::BTreeSet<_> = paths.iter().collect();
    assert_eq!(unique.len(), 16, "two exports got the same file");
    for p in &paths {
        assert!(std::fs::read_to_string(p).unwrap().contains(SENTINEL));
    }
}

/// The report lists failed logins, accounts and open ports; other local users
/// should not be able to read it.
#[test]
fn export_is_not_world_readable() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("out");
    let doc = table_doc(vec!["a".into()], vec![vec!["1".into()]]);
    let path = export_to(&doc, ExportFormat::Markdown, &dir, &tmp.path().join("w")).unwrap();
    let mode =
        std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions());
    assert_eq!(mode & 0o004, 0, "report is world-readable: {mode:o}");
}
