//! Validation of external links and revealable files.

use std::path::Path;

use cachyos_center_core::{AppError, AppResult};

/// Hosts that may be opened in the browser (official documentation and news).
const ALLOWED_HOSTS: [&str; 6] = [
    "archlinux.org",
    "wiki.archlinux.org",
    "man.archlinux.org",
    "cachyos.org",
    "wiki.cachyos.org",
    "github.com",
];

/// Path of the project repository on GitHub (lower case).
const PROJECT_REPO: &str = "spacy-cloud/cachyos-center";

/// Invisible characters that are neither control nor whitespace (zero-width, direction marks,
/// byte order mark, soft hyphen). The frontend mirror rejects the same set.
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{00ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// `..`/`.` segments, also percent-encoded or with backslashes (browsers treat `\` as `/`):
/// the browser resolves them, so a path that starts inside the repository could leave it.
fn has_dot_segments(path: &str) -> bool {
    path.contains('\\')
        || path.to_ascii_lowercase().contains("%2e")
        || path
            .split('/')
            .any(|segment| segment == "." || segment == "..")
}

/// Only `https://` URLs on the allow-listed hosts; GitHub only for the project repository.
pub fn validate_url(url: &str) -> AppResult<()> {
    if url.chars().count() > 2048
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || is_invisible(c))
    {
        return Err(AppError::invalid("invalid URL"));
    }
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| AppError::invalid("only https links can be opened"))?;
    let (authority, path) = rest.split_once('/').map_or((rest, ""), |(a, p)| (a, p));
    if authority.contains('@') || authority.contains(':') {
        return Err(AppError::invalid(
            "URL with credentials or port is not allowed",
        ));
    }
    let host = authority.to_ascii_lowercase();
    if !ALLOWED_HOSTS.contains(&host.as_str()) {
        return Err(AppError::invalid(format!("host {host} is not allowed")));
    }
    if host == "github.com" {
        let repo = path.to_ascii_lowercase();
        let inside_repo = !has_dot_segments(&repo)
            && repo
                .strip_prefix(PROJECT_REPO)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
        if !inside_repo {
            return Err(AppError::invalid(
                "only the project repository can be opened on GitHub",
            ));
        }
    }
    Ok(())
}

/// Only `.pacnew`/`.pacsave` files below `/etc` from the current health report.
pub fn validate_config_file(path: &str, known: &[String]) -> AppResult<()> {
    let p = Path::new(path);
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let kind_ok =
        name.ends_with(".pacnew") || name.ends_with(".pacsave") || name.contains(".pacsave.");
    if !kind_ok || !cachyos_center_core::paths::is_below(p, Path::new("/etc")) {
        return Err(AppError::invalid(
            "only .pacnew/.pacsave files below /etc can be shown",
        ));
    }
    if !known.iter().any(|k| k == path) {
        return Err(AppError::not_found(
            "file is not part of the current health report",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        for ok in [
            "https://archlinux.org/news/some-news/",
            "https://wiki.cachyos.org/configuration/post_install_setup/",
            "https://github.com/spacy-cloud/cachyos-center",
            "https://github.com/spacy-cloud/cachyos-center/issues",
            "https://github.com/Spacy-Cloud/cachyos-center/blob/main/README.md",
            "https://cachyos.org/blog/2608-august-release/",
        ] {
            validate_url(ok).unwrap();
        }
        for bad in [
            "http://archlinux.org/",
            "https://evil.example/",
            "https://archlinux.org.evil.example/",
            "https://user@archlinux.org/",
            "https://archlinux.org:8443/",
            "https://github.com/someone/else",
            "https://github.com/spacy-cloud/cachyos-center-evil",
            "https://github.com/Jojo252511/cachyos-center",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://archlinux.org/ news",
        ] {
            assert!(validate_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn config_files() {
        let known = vec!["/etc/pacman.conf.pacnew".to_string()];
        validate_config_file("/etc/pacman.conf.pacnew", &known).unwrap();
        assert!(validate_config_file("/etc/passwd", &known).is_err());
        assert!(validate_config_file("/etc/../root/x.pacnew", &known).is_err());
        assert!(validate_config_file("/etc/other.pacnew", &known).is_err());
        assert!(validate_config_file("/home/u/x.pacnew", &known).is_err());
    }
}

#[cfg(test)]
#[path = "links_qa_tests.rs"]
mod qa_tests;
