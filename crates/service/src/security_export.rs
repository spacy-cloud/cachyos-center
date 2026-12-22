//! Markdown and PDF (LaTeX) export of the security report.
//!
//! The UI sends a [`ReportDocument`] in its language. Every string in it is plain
//! text and may contain attacker-controlled parts (user names of failed SSH
//! logins), so both renderers escape everything. LaTeX runs without shell
//! escape, with paranoid file access and a deadline, in a private temporary
//! directory.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use cachyos_center_core::security::{
    CalloutTone, ExportFormat, ExportSupport, ReportBlock, ReportDocument,
};
use cachyos_center_core::{AppError, AppResult};
use cachyos_center_system::process;

/// LaTeX engines in order of preference.
const ENGINES: [&str; 3] = ["lualatex", "xelatex", "pdflatex"];
const PDF_TIMEOUT: Duration = Duration::from_secs(120);

// ---- Markdown ------------------------------------------------------------------------

/// Escapes Markdown syntax in plain text (one line). Besides CommonMark this
/// covers Obsidian comments (`%%`) and autolinks (`https://`, `www.`), since
/// user names from failed SSH logins are chosen by the attacker.
pub fn md(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let next = |k: usize| chars.get(i + k).copied();
        let autolink = (c == ':' && next(1) == Some('/') && next(2) == Some('/'))
            || (c == '.'
                && i >= 3
                && chars[i - 3..i]
                    .iter()
                    .collect::<String>()
                    .eq_ignore_ascii_case("www"));
        match c {
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '|' | '~' | '!' | '$' | '%'
            | '&' | '=' | '@' => {
                out.push('\\');
                out.push(c);
            }
            ':' | '.' if autolink => {
                out.push('\\');
                out.push(c);
            }
            '\r' | '\n' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

pub fn render_markdown(doc: &ReportDocument) -> String {
    let mut out = format!("# {}\n\n", md(&doc.title));
    for line in &doc.meta {
        out.push_str(&format!("{}  \n", md(line)));
    }
    if !doc.meta.is_empty() {
        out.push('\n');
    }
    for block in &doc.blocks {
        match block {
            ReportBlock::Heading { level, text } => {
                let hashes = "#".repeat(usize::from((*level).clamp(1, 3)) + 1);
                out.push_str(&format!("{hashes} {}\n\n", md(text)));
            }
            ReportBlock::Paragraph { text } => out.push_str(&format!("{}\n\n", md(text))),
            ReportBlock::Bullets { items } => {
                for item in items {
                    out.push_str(&format!("- {}\n", md(item)));
                }
                out.push('\n');
            }
            ReportBlock::Callout { tone, title, items } => {
                let kind = match tone {
                    CalloutTone::Info => "info",
                    CalloutTone::Success => "success",
                    CalloutTone::Warning => "warning",
                };
                out.push_str(&format!("> [!{kind}] {}\n", md(title)));
                for item in items {
                    out.push_str(&format!("> - {}\n", md(item)));
                }
                out.push('\n');
            }
            ReportBlock::Table { headers, rows } => {
                let line = |cells: &[String]| {
                    format!(
                        "| {} |\n",
                        cells.iter().map(|c| md(c)).collect::<Vec<_>>().join(" | ")
                    )
                };
                out.push_str(&line(headers));
                out.push_str(&format!("|{}\n", "---|".repeat(headers.len())));
                for row in rows {
                    out.push_str(&line(row));
                }
                out.push('\n');
            }
        }
    }
    out.trim_end().to_string() + "\n"
}

// ---- LaTeX ---------------------------------------------------------------------------

/// Escapes plain text for LaTeX. With `latin1_only` (pdflatex) characters
/// outside Latin-1 become `?`, since pdflatex aborts on unknown characters.
pub fn tex(text: &str, latin1_only: bool) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\textbackslash{}"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '$' => out.push_str("\\$"),
            '&' => out.push_str("\\&"),
            '#' => out.push_str("\\#"),
            '%' => out.push_str("\\%"),
            '_' => out.push_str("\\_"),
            '^' => out.push_str("\\textasciicircum{}"),
            '~' => out.push_str("\\textasciitilde{}"),
            '<' => out.push_str("\\textless{}"),
            '>' => out.push_str("\\textgreater{}"),
            '|' => out.push_str("\\textbar{}"),
            '"' => out.push_str("\\textquotedbl{}"),
            // Keep `--`, `''` and `` ` `` from turning into ligatures or quotes.
            '-' => out.push_str("-{}"),
            '\'' => out.push_str("\\textquotesingle{}"),
            '`' => out.push_str("\\textasciigrave{}"),
            '…' => out.push_str("\\ldots{}"),
            '–' => out.push_str("--"),
            '—' => out.push_str("---"),
            '·' => out.push_str("\\textperiodcentered{}"),
            '×' => out.push_str("$\\times$"),
            '≈' => out.push_str("$\\approx$"),
            '≥' => out.push_str("$\\geq$"),
            '≤' => out.push_str("$\\leq$"),
            '→' => out.push_str("$\\rightarrow$"),
            '″' => out.push_str("\\textquotedbl{}"),
            '\u{a0}' => out.push('~'),
            '\r' | '\n' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c if latin1_only && u32::from(c) > 0xff => out.push('?'),
            c => out.push(c),
        }
    }
    out
}

fn preamble(engine: &str) -> String {
    let fonts = if engine == "pdflatex" {
        "\\usepackage[T1]{fontenc}\n\\usepackage[utf8]{inputenc}\n\\usepackage{textcomp}\n"
    } else {
        "\\usepackage{fontspec}\n"
    };
    format!(
        "\\documentclass[a4paper,10pt]{{article}}\n\
         {fonts}\
         \\usepackage[margin=2cm]{{geometry}}\n\
         \\usepackage{{array,longtable}}\n\
         \\usepackage{{xcolor}}\n\
         \\definecolor{{accent}}{{HTML}}{{6D4AFF}}\n\
         \\definecolor{{warn}}{{HTML}}{{B45309}}\n\
         \\definecolor{{good}}{{HTML}}{{15803D}}\n\
         \\definecolor{{info}}{{HTML}}{{2563EB}}\n\
         \\setlength{{\\parindent}}{{0pt}}\n\
         \\setlength{{\\parskip}}{{4pt}}\n\
         \\setlength{{\\LTleft}}{{0pt}}\n\
         \\setlength{{\\LTright}}{{0pt}}\n\
         \\renewcommand{{\\arraystretch}}{{1.25}}\n\
         \\pagestyle{{plain}}\n\
         \\begin{{document}}\n"
    )
}

/// Packages the template needs (checked with kpsewhich).
pub fn required_packages(engine: &str) -> Vec<&'static str> {
    let mut list = vec!["geometry", "array", "longtable", "xcolor"];
    if engine == "pdflatex" {
        list.push("textcomp");
    } else {
        list.push("fontspec");
    }
    list
}

/// Like [`tex`], but allows line breaks inside long words (addresses, user
/// names) so they never run into the next table column.
pub fn tex_cell(text: &str, latin1_only: bool) -> String {
    let mut out = String::new();
    let mut run = 0usize;
    for c in text.chars() {
        out.push_str(&tex(&c.to_string(), latin1_only));
        if c.is_whitespace() {
            run = 0;
            continue;
        }
        run += 1;
        // A break point after separators and every 10 characters of a long word;
        // `\discretionary` breaks without a hyphen and only when needed.
        if matches!(c, ':' | '.' | '/' | '-' | '_' | '@' | ',') {
            out.push_str("\\discretionary{}{}{}");
            run = 0;
        } else if run.is_multiple_of(10) {
            out.push_str("\\discretionary{}{}{}");
        }
    }
    out
}

pub fn render_latex(doc: &ReportDocument, engine: &str) -> String {
    let latin1 = engine == "pdflatex";
    let t = |s: &str| tex(s, latin1);
    let mut out = preamble(engine);
    out.push_str(&format!(
        "{{\\LARGE\\bfseries {}\\par}}\n\\vspace{{2pt}}{{\\color{{accent}}\\rule{{\\linewidth}}{{1.5pt}}}}\n",
        t(&doc.title)
    ));
    if !doc.meta.is_empty() {
        out.push_str("{\\small\\color{darkgray}\n");
        for line in &doc.meta {
            out.push_str(&format!("{}\\par\n", t(line)));
        }
        out.push_str("}\n");
    }
    for block in &doc.blocks {
        match block {
            ReportBlock::Heading { level, text } => {
                let cmd = match level {
                    1 => "\\section*",
                    2 => "\\subsection*",
                    _ => "\\subsubsection*",
                };
                out.push_str(&format!("{cmd}{{{}}}\n", t(text)));
            }
            ReportBlock::Paragraph { text } => out.push_str(&format!("{}\\par\n", t(text))),
            ReportBlock::Bullets { items } => {
                out.push_str("\\begin{itemize}\n");
                for item in items {
                    // `{}` keeps a leading `[` from becoming an optional argument.
                    out.push_str(&format!("\\item{{}} {}\n", t(item)));
                }
                out.push_str("\\end{itemize}\n");
            }
            ReportBlock::Callout { tone, title, items } => {
                let color = match tone {
                    CalloutTone::Info => "info",
                    CalloutTone::Success => "good",
                    CalloutTone::Warning => "warn",
                };
                out.push_str(&format!(
                    "\\par\\noindent\\fcolorbox{{{color}}}{{{color}!6}}{{\\parbox{{\\dimexpr\\linewidth-2\\fboxsep-2\\fboxrule\\relax}}{{\
                     \\textbf{{\\color{{{color}}}{}}}",
                    t(title)
                ));
                if !items.is_empty() {
                    out.push_str("\\begin{itemize}\n");
                    for item in items {
                        out.push_str(&format!("\\item{{}} {}\n", t(item)));
                    }
                    out.push_str("\\end{itemize}");
                }
                out.push_str("}}\\par\n");
            }
            ReportBlock::Table { headers, rows } => {
                let n = headers.len().max(1);
                let col = format!(
                    ">{{\\raggedright\\arraybackslash}}p{{\\dimexpr\\linewidth/{n}-2\\tabcolsep\\relax}}"
                );
                out.push_str(&format!(
                    "{{\\small\\begin{{longtable}}{{{}}}\n\\hline\n",
                    col.repeat(n)
                ));
                // Every cell starts with `{}`: after `\\tabularnewline` a leading `[`
                // or `*` (attacker-chosen user names) would otherwise be read as
                // an optional argument or the star form.
                let row = |cells: &[String], bold: bool| {
                    cells
                        .iter()
                        .map(|c| {
                            let text = tex_cell(c, latin1);
                            if bold {
                                format!("{{}}\\textbf{{{text}}}")
                            } else {
                                format!("{{}}{text}")
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" & ")
                };
                out.push_str(&format!(
                    "{}\\tabularnewline\\hline\n\\endhead\n",
                    row(headers, true)
                ));
                for r in rows {
                    out.push_str(&format!("{}\\tabularnewline\n", row(r, false)));
                }
                out.push_str("\\hline\n\\end{longtable}}\n");
            }
        }
    }
    out.push_str("\\end{document}\n");
    out
}

// ---- Environment ---------------------------------------------------------------------

fn which(program: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_string_lossy()
        .split(':')
        .map(|dir| Path::new(dir).join(program))
        .find(|p| p.is_file())
}

fn kpsewhich(args: &[&str]) -> bool {
    let mut cmd = Command::new("kpsewhich");
    cmd.args(args);
    process::run(cmd, Duration::from_secs(10), 64 * 1024)
        .is_some_and(|o| o.status.success() && !o.stdout.trim_ascii().is_empty())
}

/// An engine is usable when its binary, its format and (LuaLaTeX) the font
/// loader are installed. Arch ships `lualatex` in `texlive-bin` even without
/// `luaotfload` (`texlive-luatex`), and `xelatex` without its format.
fn engine_usable(engine: &str) -> bool {
    which(engine).is_some()
        && match engine {
            "lualatex" => {
                kpsewhich(&["-engine=luahbtex", "lualatex.fmt"])
                    && kpsewhich(&["luaotfload-main.lua"])
            }
            "xelatex" => kpsewhich(&["-engine=xetex", "xelatex.fmt"]),
            _ => kpsewhich(&["-engine=pdftex", "pdflatex.fmt"]),
        }
}

/// Usable engines with all packages of the template, best first.
fn usable_engines() -> Vec<&'static str> {
    ENGINES
        .into_iter()
        .filter(|e| engine_usable(e) && missing_packages(e).is_empty())
        .collect()
}

fn missing_packages(engine: &str) -> Vec<String> {
    let packages = required_packages(engine);
    let mut cmd = Command::new("kpsewhich");
    for p in &packages {
        cmd.arg(format!("{p}.sty"));
    }
    let Some(out) = process::run(cmd, Duration::from_secs(10), 64 * 1024) else {
        return packages.iter().map(|p| p.to_string()).collect();
    };
    let found = String::from_utf8_lossy(&out.stdout).to_string();
    packages
        .into_iter()
        .filter(|p| !found.lines().any(|l| l.ends_with(&format!("/{p}.sty"))))
        .map(str::to_string)
        .collect()
}

/// `XDG_DOCUMENTS_DIR` from `user-dirs.dirs`, else `$HOME`; `cachyos-center` below it.
pub fn export_dir_from(home: &Path, config_home: Option<&Path>) -> PathBuf {
    let config = config_home
        .map(Path::to_path_buf)
        .unwrap_or_else(|| home.join(".config"));
    let documents = std::fs::read_to_string(config.join("user-dirs.dirs"))
        .ok()
        .and_then(|text| {
            text.lines().find_map(|l| {
                let value = l
                    .trim()
                    .strip_prefix("XDG_DOCUMENTS_DIR=")?
                    .trim_matches('"');
                let path = match value.strip_prefix("$HOME") {
                    Some(rest) => home.join(rest.trim_start_matches('/')),
                    None => PathBuf::from(value),
                };
                (path.is_absolute() && path != home).then_some(path)
            })
        })
        .unwrap_or_else(|| home.to_path_buf());
    documents.join("cachyos-center")
}

pub fn export_dir() -> AppResult<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
        .ok_or_else(|| AppError::unavailable("HOME is not set"))?;
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    Ok(export_dir_from(&home, config.as_deref()))
}

pub fn support() -> AppResult<ExportSupport> {
    let usable = usable_engines();
    // Without a complete engine: name the missing packages of the best installed one.
    let missing = if usable.is_empty() {
        ENGINES
            .into_iter()
            .find(|e| engine_usable(e))
            .map(missing_packages)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    Ok(ExportSupport {
        missing_packages: missing,
        pdf_engine: usable.first().map(|e| e.to_string()),
        directory: export_dir()?.to_string_lossy().into_owned(),
    })
}

/// Writes `bytes` to the first free `<stem>.<ext>`, `<stem>-2.<ext>`, ….
/// `create_new` never follows a symlink (not even a dangling one) and never
/// overwrites an existing report.
fn write_new(dir: &Path, stem: &str, ext: &str, bytes: &[u8]) -> AppResult<PathBuf> {
    use std::io::Write;
    for i in 1..10_000 {
        let path = if i == 1 {
            dir.join(format!("{stem}.{ext}"))
        } else {
            dir.join(format!("{stem}-{i}.{ext}"))
        };
        use std::os::unix::fs::OpenOptionsExt;
        // Reports name users and addresses: readable for the owner only.
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(mut file) => {
                file.write_all(bytes).map_err(|e| {
                    AppError::internal(format!("cannot write {}: {e}", path.display()))
                })?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(AppError::internal(format!(
                    "cannot write {}: {e}",
                    path.display()
                )));
            }
        }
    }
    Err(AppError::unavailable("too many reports with the same name"))
}

fn compile_pdf(doc: &ReportDocument, work: &Path) -> AppResult<PathBuf> {
    let engines = usable_engines();
    if engines.is_empty() {
        return Err(AppError::unavailable(
            "no complete LaTeX installation (lualatex, xelatex or pdflatex with geometry, longtable and xcolor)",
        ));
    }
    let mut last = None;
    for engine in engines {
        let _ = std::fs::remove_dir_all(work);
        match compile_with(doc, work, engine) {
            Ok(pdf) => return Ok(pdf),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| AppError::internal("LaTeX failed")))
}

fn compile_with(doc: &ReportDocument, work: &Path, engine: &str) -> AppResult<PathBuf> {
    std::fs::create_dir_all(work)
        .map_err(|e| AppError::internal(format!("cannot create {}: {e}", work.display())))?;
    std::fs::write(work.join("report.tex"), render_latex(doc, engine))
        .map_err(|e| AppError::internal(format!("cannot write the LaTeX file: {e}")))?;
    let mut cmd = Command::new(engine);
    cmd.current_dir(work)
        .args([
            "-no-shell-escape",
            "-interaction=nonstopmode",
            "-halt-on-error",
            "-file-line-error",
            "report.tex",
        ])
        // kpathsea: no reading or writing outside the working directory.
        .env("openin_any", "p")
        .env("openout_any", "p")
        .env("shell_escape", "f")
        .env("LC_ALL", "C");
    let out = process::run(cmd, PDF_TIMEOUT, 4 * 1024 * 1024)
        .ok_or_else(|| AppError::unavailable(format!("{engine} did not finish in time")))?;
    let pdf = work.join("report.pdf");
    if !out.status.success() || !pdf.is_file() {
        let log = std::fs::read_to_string(work.join("report.log")).unwrap_or_default();
        let reason = log
            .lines()
            .find(|l| l.starts_with('!') || l.contains(".tex:"))
            .unwrap_or("unknown error")
            .chars()
            .take(200)
            .collect::<String>();
        return Err(AppError::internal(format!("{engine} failed: {reason}")));
    }
    Ok(pdf)
}

/// Writes the export into `dir` and returns its path. `work` is a private
/// scratch directory for LaTeX; it is removed afterwards.
pub fn export_to(
    doc: &ReportDocument,
    format: ExportFormat,
    dir: &Path,
    work: &Path,
) -> AppResult<PathBuf> {
    doc.validate()?;
    std::fs::create_dir_all(dir)
        .map_err(|e| AppError::internal(format!("cannot create {}: {e}", dir.display())))?;
    match format {
        ExportFormat::Markdown => {
            write_new(dir, &doc.file_stem, "md", render_markdown(doc).as_bytes())
        }
        ExportFormat::Pdf => {
            let _ = std::fs::remove_dir_all(work);
            let result = compile_pdf(doc, work).and_then(|pdf| {
                let bytes = std::fs::read(&pdf)
                    .map_err(|e| AppError::internal(format!("cannot read the PDF: {e}")))?;
                write_new(dir, &doc.file_stem, "pdf", &bytes)
            });
            let _ = std::fs::remove_dir_all(work);
            result
        }
    }
}

/// Whether `path` is an export of this app (for opening it).
pub fn is_export(path: &Path, dir: &Path) -> bool {
    path.parent() == Some(dir)
        && path
            .extension()
            .is_some_and(|e| e == "md" || e == "pdf")
        // No symlinks: only files this app wrote itself.
        && std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ReportDocument {
        ReportDocument {
            title: "Sicherheitsbericht".into(),
            meta: vec!["Zeitraum: 7 Tage".into()],
            blocks: vec![
                ReportBlock::Heading {
                    level: 1,
                    text: "SSH".into(),
                },
                ReportBlock::Callout {
                    tone: CalloutTone::Warning,
                    title: "Auffällig".into(),
                    items: vec!["Passwort-Login erlaubt".into()],
                },
                ReportBlock::Table {
                    headers: vec!["Benutzer".into(), "Versuche".into()],
                    rows: vec![vec!["a|b\\c".into(), "3".into()]],
                },
                ReportBlock::Bullets {
                    items: vec!["[x] erledigt".into()],
                },
            ],
            file_stem: "Sicherheitsbericht-2026-12-06".into(),
        }
    }

    #[test]
    fn markdown_escapes_table_cells_and_uses_callouts() {
        let text = render_markdown(&sample());
        assert!(text.starts_with("# Sicherheitsbericht\n"));
        assert!(text.contains("> [!warning] Auffällig\n> - Passwort-Login erlaubt\n"));
        assert!(text.contains("| a\\|b\\\\c | 3 |"));
        assert!(text.contains("- \\[x\\] erledigt"));
    }

    #[test]
    fn latex_escapes_everything_dangerous() {
        let evil = "\\input{/etc/passwd} $x$ & # % ^ _ ~ { } \\write18{rm -rf ~}";
        let out = tex(evil, false);
        assert!(!out.contains("\\input"));
        assert!(!out.contains("\\write18"));
        for c in ['$', '&', '#', '%', '_'] {
            // Every special character is preceded by a backslash.
            for (i, _) in out.match_indices(c) {
                assert_eq!(&out[i - 1..i], "\\", "unescaped {c} in {out}");
            }
        }
        assert_eq!(tex("ж", true), "?");
        assert_eq!(tex("ä", true), "ä");
        assert_eq!(tex("a\nb\u{7}", false), "a b");
    }

    #[test]
    fn latex_document_is_balanced() {
        let mut doc = sample();
        doc.blocks.push(ReportBlock::Paragraph {
            text: "}{ \\end{document} {".into(),
        });
        let out = render_latex(&doc, "lualatex");
        assert_eq!(out.matches("\\end{document}").count(), 1);
        let body = out.replace("\\{", "").replace("\\}", "");
        assert_eq!(body.matches('{').count(), body.matches('}').count());
        assert!(out.contains("\\item{} [x] erledigt"));
        assert!(out.contains("\\usepackage{fontspec}"));
        assert!(render_latex(&doc, "pdflatex").contains("\\usepackage[T1]{fontenc}"));
    }

    #[test]
    fn export_dir_follows_user_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let config = home.join(".config");
        std::fs::create_dir_all(&config).unwrap();
        assert_eq!(export_dir_from(&home, None), home.join("cachyos-center"));
        std::fs::write(
            config.join("user-dirs.dirs"),
            "XDG_DESKTOP_DIR=\"$HOME/Schreibtisch\"\nXDG_DOCUMENTS_DIR=\"$HOME/Dokumente\"\n",
        )
        .unwrap();
        assert_eq!(
            export_dir_from(&home, None),
            home.join("Dokumente/cachyos-center")
        );
    }

    #[test]
    fn markdown_export_writes_a_new_file_each_time() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        let work = tmp.path().join("work");
        let a = export_to(&sample(), ExportFormat::Markdown, &dir, &work).unwrap();
        let b = export_to(&sample(), ExportFormat::Markdown, &dir, &work).unwrap();
        assert_eq!(a, dir.join("Sicherheitsbericht-2026-12-06.md"));
        assert_eq!(b, dir.join("Sicherheitsbericht-2026-12-06-2.md"));
        assert!(is_export(&a, &dir));
        assert!(!is_export(&tmp.path().join("x.md"), &dir));
        let mut bad = sample();
        bad.file_stem = "../x".into();
        assert!(export_to(&bad, ExportFormat::Markdown, &dir, &work).is_err());
    }

    /// Builds a real PDF when a LaTeX engine is installed (skipped otherwise).
    #[test]
    fn pdf_export_when_latex_is_available() {
        if usable_engines().is_empty() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let mut doc = sample();
        doc.blocks.push(ReportBlock::Paragraph {
            text: "Böse: \\input{/etc/hostname} $ & % # _ ^ ~ { } < > | \" ' ` – … ≈ ×".into(),
        });
        let path = export_to(
            &doc,
            ExportFormat::Pdf,
            &tmp.path().join("out"),
            &tmp.path().join("work"),
        )
        .unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(b"%PDF"));
        assert!(!tmp.path().join("work").exists());
    }
}
