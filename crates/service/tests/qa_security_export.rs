#![allow(clippy::unwrap_used, clippy::expect_used)]
//! QA (PR #10): hostile strings in the security export, path safety.
//!
//! The PDF tests run only when `pdflatex` and `pdftotext` exist; otherwise they
//! return early. They never touch the real documents folder.

use std::path::Path;
use std::process::Command;
use std::time::Instant;

use cachyos_center_core::security::{CalloutTone, ExportFormat, ReportBlock, ReportDocument};
use cachyos_center_service::security_export::{
    export_to, is_export, md, render_latex, render_markdown, tex,
};

const SENTINEL: &str = "QAENDSENTINEL";

/// Payloads an attacker could place in an SSH user name or address.
fn payloads() -> Vec<String> {
    vec![
        r"\input{/etc/hostname}".into(),
        r"\openin5=/etc/passwd \read5 to\x \x".into(),
        r"\immediate\write18{touch qa-pwned}".into(),
        r#"\directlua{os.execute("touch qa-pwned")}"#.into(),
        r"\end{document}".into(),
        r"}}\end{longtable}}\end{document}".into(),
        r"\def\x{\x}\x".into(),
        r"\loop\iftrue\repeat".into(),
        r"\catcode`\{=12 {".into(),
        "^^5cinput{/etc/hostname} ^^M ^^^^005c".into(),
        "% hide the rest".into(),
        "a & b \\\\ c \\hline #1 ## $x$ $$ _ ~ < > | \" ' ` -- --- ''".into(),
        "[option] \\item[x] \\section{y}".into(),
        "*[2cm] star".into(),
        "Unicode: \u{202e}gnp.exe \u{feff}\u{200b} İ ж 漢 \u{1f600} e\u{301}".into(),
        "controls: \u{0}\u{7}\u{1b}[31m\u{7f}\u{85}\u{9b}".into(),
        "x".repeat(1999),
    ]
}

fn doc_with(payload: &str) -> ReportDocument {
    let p = payload.to_string();
    ReportDocument {
        title: p.clone(),
        meta: vec![p.clone()],
        blocks: vec![
            ReportBlock::Heading {
                level: 1,
                text: p.clone(),
            },
            ReportBlock::Heading {
                level: 3,
                text: p.clone(),
            },
            ReportBlock::Paragraph { text: p.clone() },
            ReportBlock::Bullets {
                items: vec![p.clone(), p.clone()],
            },
            ReportBlock::Callout {
                tone: CalloutTone::Warning,
                title: p.clone(),
                items: vec![p.clone()],
            },
            ReportBlock::Table {
                headers: vec![p.clone(), "Anzahl".into()],
                rows: vec![vec![p.clone(), "3".into()], vec![p, "4".into()]],
            },
            ReportBlock::Paragraph {
                text: SENTINEL.into(),
            },
        ],
        file_stem: "qa-report".into(),
    }
}

fn have(program: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {program}")])
        .output()
        .is_ok_and(|o| o.status.success())
}

fn pdf_text(path: &Path) -> String {
    let out = Command::new("pdftotext")
        .args(["-enc", "UTF-8"])
        .arg(path)
        .arg("-")
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Compiles `render_latex(doc, "pdflatex")` with the same flags as the app and
/// returns (success, files in the work dir).
fn compile_pdflatex(doc: &ReportDocument, work: &Path) -> (bool, Vec<String>) {
    std::fs::create_dir_all(work).unwrap();
    std::fs::write(work.join("report.tex"), render_latex(doc, "pdflatex")).unwrap();
    let status = Command::new("timeout")
        .args(["60", "pdflatex"])
        .args([
            "-no-shell-escape",
            "-interaction=nonstopmode",
            "-halt-on-error",
            "-file-line-error",
            "report.tex",
        ])
        .current_dir(work)
        .env("openin_any", "p")
        .env("openout_any", "p")
        .env("shell_escape", "f")
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    let files = std::fs::read_dir(work)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    (status.success(), files)
}

#[test]
fn tex_never_emits_a_control_word_from_input() {
    // After escaping, every backslash must start one of the escaper's own commands.
    let allowed = [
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
    for latin1 in [true, false] {
        for p in payloads() {
            let out = tex(&p, latin1);
            let mut rest = out.as_str();
            while let Some(i) = rest.find('\\') {
                rest = &rest[i..];
                let ok = allowed.iter().find(|a| rest.starts_with(**a));
                let a = ok.unwrap_or_else(|| panic!("foreign control sequence in {out:?}"));
                rest = &rest[a.len()..];
            }
            assert!(!out.contains('\n') && !out.contains('\r'));
            assert!(!out.contains('%') || out.matches("\\%").count() == out.matches('%').count());
        }
    }
}

#[test]
fn hostile_strings_compile_with_pdflatex_and_show_literally() {
    if !have("pdflatex") || !have("pdftotext") {
        eprintln!("pdflatex/pdftotext missing, skipped");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut failed = Vec::new();
    for (i, p) in payloads().into_iter().enumerate() {
        let work = tmp.path().join(format!("w{i}"));
        let start = Instant::now();
        let (ok, files) = compile_pdflatex(&doc_with(&p), &work);
        if !ok {
            failed.push(p);
            continue;
        }
        assert!(start.elapsed().as_secs() < 30, "payload {i} took too long");
        assert!(
            !files.iter().any(|f| f.contains("pwned")),
            "payload {i} wrote a file: {files:?}"
        );
        let text = pdf_text(&work.join("report.pdf"));
        assert!(
            text.contains(SENTINEL),
            "document ended early for payload {i}"
        );
        // ASCII payloads must survive literally (pdftotext may break long lines).
        if p.is_ascii() && !p.contains("--") && !p.contains("''") && p.len() < 200 {
            let needle: String = p.chars().filter(|c| !c.is_whitespace()).collect();
            let hay: String = text.chars().filter(|c| !c.is_whitespace()).collect();
            assert!(
                hay.contains(&needle),
                "payload {i} not shown literally: {needle} / {hay}"
            );
        }
    }
    assert!(failed.is_empty(), "pdflatex failed for: {failed:?}");
}

/// A table row whose first cell starts with `[` follows `\tabularnewline`,
/// which reads it as an optional argument: the PDF build aborts. A user name
/// like `[admin]` in the SSH failure table (not the first row) is enough.
#[test]
fn table_row_starting_with_bracket_or_star_compiles_and_keeps_text() {
    if !have("pdflatex") || !have("pdftotext") {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    for user in ["*star", "[admin]"] {
        let work = tmp.path().join(user.replace(['[', ']', '*'], "_"));
        let mut doc = doc_with("x");
        doc.blocks.push(ReportBlock::Table {
            headers: vec!["Benutzer".into(), "Anzahl".into()],
            rows: vec![
                vec!["root".into(), "12".into()],
                vec![user.into(), "3".into()],
            ],
        });
        let (ok, _) = compile_pdflatex(&doc, &work);
        assert!(ok, "pdflatex aborts on a table row starting with {user:?}");
        assert!(
            pdf_text(&work.join("report.pdf")).contains(user),
            "{user:?} not shown literally"
        );
    }
}

/// Every printable Latin-1 character reaches pdflatex unchanged (`latin1_only`).
/// If one of them is not set up in inputenc/T1, `-halt-on-error` aborts the PDF.
#[test]
fn every_latin1_character_compiles_with_pdflatex() {
    if !have("pdflatex") {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut failing = Vec::new();
    for c in (0xa0u32..=0xff).filter_map(char::from_u32) {
        let work = tmp.path().join(format!("c{:x}", u32::from(c)));
        let mut doc = doc_with("x");
        doc.blocks.push(ReportBlock::Paragraph {
            text: format!("user{c}name"),
        });
        if !compile_pdflatex(&doc, &work).0 {
            failing.push(format!("U+{:04X} {c}", u32::from(c)));
        }
    }
    assert!(
        failing.is_empty(),
        "pdflatex aborts on these characters: {failing:?}"
    );
}

#[test]
fn pdf_export_end_to_end_with_hostile_user_name() {
    if !have("pdflatex") {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("out");
    let work = tmp.path().join("work");
    let doc = doc_with(r"x}\end{document}\input{/etc/hostname}%");
    let path = export_to(&doc, ExportFormat::Pdf, &dir, &work).unwrap();
    assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF"));
    assert!(!work.exists(), "work dir left behind");
    if have("pdftotext") {
        assert!(pdf_text(&path).contains(SENTINEL));
    }
}

#[test]
fn markdown_cannot_break_out_of_tables_or_callouts() {
    for p in payloads() {
        let out = render_markdown(&doc_with(&p));
        for line in out.lines().filter(|l| l.starts_with('|')) {
            // Unescaped pipes = column separators: header and rows have 2 columns -> 3 pipes.
            let unescaped = line
                .char_indices()
                .filter(|(i, c)| *c == '|' && (*i == 0 || &line[i - 1..*i] != "\\"))
                .count();
            assert_eq!(unescaped, 3, "table broken by {p:?}: {line}");
        }
        assert!(out.contains(SENTINEL));
    }
    let out = render_markdown(&doc_with("line1\nline2\r\n> [!danger] fake\n# fake"));
    assert!(!out.contains("\n> [!danger]"));
    assert!(!out.contains("\n# fake"));
}

/// Obsidian hides everything between two `%%` (comments). A user name
/// with `%%` in a failed SSH login hides the rest of the exported report.
#[test]
fn markdown_escapes_obsidian_comment_markers() {
    let out = md("%%");
    assert_ne!(
        out, "%%",
        "%% is not escaped: Obsidian treats it as comment start"
    );
}

/// GFM and Obsidian turn bare URLs into clickable links; an attacker-chosen
/// user name like this becomes a link in the saved report.
#[test]
fn markdown_does_not_autolink_attacker_urls() {
    let out = md("https://evil.example/login");
    assert!(
        !out.contains("https://"),
        "bare URL stays clickable in the export: {out}"
    );
}

/// HTML entities are not escaped: `&#124;` displays as `|`, `&lt;` as `<`.
#[test]
fn markdown_escapes_entities() {
    assert_ne!(md("&#124;"), "&#124;");
}

#[test]
fn export_does_not_follow_a_dangling_symlink() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("out");
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&dir).unwrap();
    let outside = tmp.path().join("outside.md");
    std::os::unix::fs::symlink(&outside, dir.join("qa-report.md")).unwrap();
    let path = export_to(&doc_with("x"), ExportFormat::Markdown, &dir, &work).unwrap();
    assert!(
        !outside.exists(),
        "export wrote through a symlink to {} (returned {})",
        outside.display(),
        path.display()
    );
}

#[test]
fn export_never_overwrites_an_existing_report() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("out");
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("qa-report.md"), "OLD").unwrap();
    for i in 2..1000 {
        std::fs::write(dir.join(format!("qa-report-{i}.md")), "OLD").unwrap();
    }
    let result = export_to(&doc_with("x"), ExportFormat::Markdown, &dir, &work);
    assert_eq!(
        std::fs::read_to_string(dir.join("qa-report.md")).unwrap(),
        "OLD",
        "existing report overwritten (result {result:?})"
    );
}

#[test]
fn is_export_rejects_foreign_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("cachyos-center");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(tmp.path().join("secret.md"), "x").unwrap();
    std::fs::write(dir.join("ok.md"), "x").unwrap();
    std::fs::write(dir.join("ok.txt"), "x").unwrap();
    std::fs::write(dir.join(".hidden.md"), "x").unwrap();
    std::fs::create_dir_all(dir.join("sub.md")).unwrap();
    std::os::unix::fs::symlink(tmp.path().join("secret.md"), dir.join("link.md")).unwrap();
    assert!(is_export(&dir.join("ok.md"), &dir));
    assert!(!is_export(&dir.join("ok.txt"), &dir));
    assert!(!is_export(&dir.join("link.md"), &dir));
    assert!(!is_export(&dir.join("sub.md"), &dir));
    assert!(!is_export(&dir.join("../secret.md"), &dir));
    assert!(!is_export(&dir.join("sub.md/../../secret.md"), &dir));
    assert!(!is_export(&tmp.path().join("secret.md"), &dir));
    assert!(!is_export(Path::new("ok.md"), &dir));
    assert!(!is_export(Path::new(""), &dir));
    // Symlinked parent directory: dir/linkdir/x.md has parent dir/linkdir != dir.
    std::os::unix::fs::symlink(tmp.path(), dir.join("linkdir")).unwrap();
    assert!(!is_export(&dir.join("linkdir/secret.md"), &dir));
}

#[test]
fn oversized_documents_are_rejected_before_rendering() {
    let tmp = tempfile::tempdir().unwrap();
    let mut doc = doc_with("x");
    doc.blocks.push(ReportBlock::Table {
        headers: vec!["a".into()],
        rows: (0..2001).map(|i| vec![i.to_string()]).collect(),
    });
    assert!(
        export_to(
            &doc,
            ExportFormat::Markdown,
            tmp.path(),
            &tmp.path().join("w")
        )
        .is_err()
    );
    let mut doc = doc_with("x");
    doc.blocks.push(ReportBlock::Table {
        headers: vec!["a".into(); 9],
        rows: vec![],
    });
    assert!(
        export_to(
            &doc,
            ExportFormat::Markdown,
            tmp.path(),
            &tmp.path().join("w")
        )
        .is_err()
    );
    let mut doc = doc_with("x");
    doc.file_stem = "a/b".into();
    assert!(
        export_to(
            &doc,
            ExportFormat::Markdown,
            tmp.path(),
            &tmp.path().join("w")
        )
        .is_err()
    );
    doc.file_stem = "ä".repeat(41); // 82 bytes, 41 chars
    assert!(
        export_to(
            &doc,
            ExportFormat::Markdown,
            tmp.path(),
            &tmp.path().join("w")
        )
        .is_err()
    );
}
