//! Security overview for the "Sicherheit" page and its Markdown/PDF export.
//!
//! Everything is collected without root: the system journal (readable for the
//! groups `wheel`, `adm` and `systemd-journal`), `/proc`, `/sys`, `/etc` and
//! systemd unit states. Values the user cannot read stay `None` instead of
//! failing the whole report.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::Timestamp;

/// Selectable report periods in days.
pub const SECURITY_PERIODS: [u32; 3] = [1, 7, 30];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SecurityReport {
    pub host: Option<String>,
    #[ts(type = "number")]
    pub since: Timestamp,
    #[ts(type = "number")]
    pub until: Timestamp,
    pub journal: JournalCoverage,
    pub ssh: SshOverview,
    pub sudo: Vec<SudoUsage>,
    /// Failed PAM authentications (login, sudo, su, screen lockers, …).
    pub auth_failures: Vec<AuthFailure>,
    /// New login sessions from systemd-logind.
    pub sessions: Vec<SessionCount>,
    pub listening: Vec<ListeningSocket>,
    pub firewall: Vec<FirewallService>,
    pub hardening: Hardening,
    pub accounts: Vec<Account>,
    /// Pending updates of the last check; `None` when no check ran yet.
    pub pending_updates: Option<u32>,
    #[ts(type = "number")]
    pub collected_at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum JournalAccess {
    /// System journal readable.
    Full,
    /// Only the user's own journal (not in `wheel`, `adm` or `systemd-journal`).
    Limited,
    /// journalctl missing or failed.
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct JournalCoverage {
    pub access: JournalAccess,
    /// Oldest entry in the journal; events before it are unknown.
    #[ts(type = "number | null")]
    pub oldest_entry: Option<Timestamp>,
    /// The entry limit was reached; older events of the period are missing.
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SshOverview {
    /// `sshd.service` is installed.
    pub installed: bool,
    pub enabled: bool,
    pub active: bool,
    pub settings: Vec<SshSetting>,
    /// Every sshd configuration file was readable. Otherwise values shown as
    /// default may be overridden in a file the user cannot read.
    pub config_complete: bool,
    /// Key types in `~/.ssh/authorized_keys` (`ssh-ed25519`, …); comments are not read.
    pub authorized_keys: Vec<String>,
    pub logins: Vec<SshLogin>,
    pub failures: Vec<SshFailure>,
}

/// Effective value of one sshd option.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SshSetting {
    /// Option name as in `sshd_config` (`PasswordAuthentication`).
    pub name: String,
    pub value: String,
    /// `false` when the value is the OpenSSH default (not set in a readable file).
    pub explicit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SshLogin {
    pub user: String,
    pub method: String,
    pub address: String,
    pub count: u32,
    #[ts(type = "number")]
    pub last: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SshFailure {
    /// The user name the client tried (attacker controlled).
    pub user: String,
    pub address: String,
    /// The user does not exist on this system.
    pub invalid_user: bool,
    pub count: u32,
    #[ts(type = "number")]
    pub last: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SudoUsage {
    pub user: String,
    /// Commands run via sudo.
    pub commands: u32,
    /// Wrong passwords and "not in sudoers" refusals.
    pub refused: u32,
    #[ts(type = "number")]
    pub last: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuthFailure {
    /// PAM service (`sudo`, `login`, `su`, `hyprlock`, …).
    pub service: String,
    /// Target user; empty when PAM did not log it.
    pub user: String,
    pub count: u32,
    #[ts(type = "number")]
    pub last: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SessionCount {
    pub user: String,
    pub count: u32,
    #[ts(type = "number")]
    pub last: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Exposure {
    /// Loopback only.
    Local,
    /// Bound to one address of this machine (usually the LAN).
    Address,
    /// Bound to every interface (`0.0.0.0` / `::`).
    All,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ListeningSocket {
    /// `tcp` or `udp`.
    pub protocol: String,
    pub address: String,
    pub port: u16,
    pub exposure: Exposure,
    /// Well-known service of the port (`SSH`, `mDNS`, …).
    pub service: Option<String>,
    /// Process name; only known for the user's own processes.
    pub process: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FirewallService {
    /// `ufw`, `firewalld`, `nftables` or `iptables`.
    pub name: String,
    pub enabled: bool,
    pub active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SecureBoot {
    Enabled,
    Disabled,
    /// Firmware is in setup mode (keys not enrolled).
    SetupMode,
    /// Booted without UEFI.
    Legacy,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MountEncryption {
    pub mount: String,
    /// `None` when the backing device could not be resolved.
    pub encrypted: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CpuVulnerability {
    pub name: String,
    /// Text of the kernel (`Not affected`, `Mitigation: …`, `Vulnerable: …`).
    pub status: String,
    pub vulnerable: bool,
}

/// A kernel setting from `/proc/sys` with the value the hardening guides recommend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct KernelSetting {
    /// sysctl name (`kernel.kptr_restrict`).
    pub name: String,
    pub value: String,
    pub recommended: String,
    pub ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Hardening {
    pub secure_boot: SecureBoot,
    pub encryption: Vec<MountEncryption>,
    /// Swap on disk without encryption (zram does not count).
    pub unencrypted_swap: Vec<String>,
    pub vulnerabilities: Vec<CpuVulnerability>,
    pub kernel: Vec<KernelSetting>,
    /// Active Linux security modules (`landlock`, `apparmor`, …).
    pub lsm: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Account {
    pub name: String,
    pub uid: u32,
    pub shell: String,
    /// Member of `wheel`, `sudo` or `admin`, or uid 0.
    pub admin: bool,
}

// ---- Export ----------------------------------------------------------------------

/// Format of a report export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ExportFormat {
    Markdown,
    Pdf,
}

/// Language-neutral document the UI builds in its language; the backend renders
/// it as Markdown or LaTeX. All strings are plain text and escaped on rendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ReportDocument {
    pub title: String,
    /// Short lines under the title (host, period, creation time).
    pub meta: Vec<String>,
    pub blocks: Vec<ReportBlock>,
    /// Base of the file name, without extension (`Sicherheitsbericht-2026-12-06`).
    pub file_stem: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "kind")]
#[ts(export)]
pub enum ReportBlock {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph {
        text: String,
    },
    Bullets {
        items: Vec<String>,
    },
    /// Highlighted list (Obsidian callout in Markdown, a framed box in the PDF).
    Callout {
        tone: CalloutTone,
        title: String,
        items: Vec<String>,
    },
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CalloutTone {
    Info,
    Success,
    Warning,
}

/// What PDF export needs on this system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ExportSupport {
    /// LaTeX engine found (`lualatex`, `xelatex`, `pdflatex`).
    pub pdf_engine: Option<String>,
    /// LaTeX packages the report needs but the installation lacks.
    pub missing_packages: Vec<String>,
    /// Folder the exports are written to.
    pub directory: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ExportResult {
    pub path: String,
}

impl ReportDocument {
    /// Upper bounds against oversized input from the UI.
    pub const MAX_BLOCKS: usize = 400;
    pub const MAX_ROWS: usize = 2_000;
    pub const MAX_COLUMNS: usize = 8;
    pub const MAX_TEXT: usize = 2_000;

    /// Checks the size limits and the file name.
    pub fn validate(&self) -> Result<(), crate::AppError> {
        let too_long = |s: &String| s.chars().count() > Self::MAX_TEXT;
        let invalid = |m: &str| Err(crate::AppError::invalid(m.to_string()));
        if self.blocks.len() > Self::MAX_BLOCKS || self.meta.len() > 20 {
            return invalid("report has too many blocks");
        }
        if too_long(&self.title) || self.meta.iter().any(too_long) {
            return invalid("report title is too long");
        }
        if self.file_stem.is_empty()
            || self.file_stem.len() > 80
            || !self
                .file_stem
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            return invalid("invalid file name");
        }
        let mut rows = 0;
        for block in &self.blocks {
            let ok = match block {
                ReportBlock::Heading { level, text } => (1..=3).contains(level) && !too_long(text),
                ReportBlock::Paragraph { text } => !too_long(text),
                ReportBlock::Bullets { items } => items.len() <= 200 && !items.iter().any(too_long),
                ReportBlock::Callout { title, items, .. } => {
                    !too_long(title) && items.len() <= 200 && !items.iter().any(too_long)
                }
                ReportBlock::Table { headers, rows: r } => {
                    rows += r.len();
                    !headers.is_empty()
                        && headers.len() <= Self::MAX_COLUMNS
                        && !headers.iter().any(too_long)
                        && r.iter()
                            .all(|row| row.len() == headers.len() && !row.iter().any(too_long))
                }
            };
            if !ok {
                return invalid("report block is invalid");
            }
        }
        if rows > Self::MAX_ROWS {
            return invalid("report has too many table rows");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(blocks: Vec<ReportBlock>) -> ReportDocument {
        ReportDocument {
            title: "Bericht".into(),
            meta: vec![],
            blocks,
            file_stem: "Sicherheitsbericht-2026-12-06".into(),
        }
    }

    #[test]
    fn blocks_serialize_with_kind() {
        let json = serde_json::to_value(ReportBlock::Heading {
            level: 2,
            text: "SSH".into(),
        })
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({"kind": "heading", "level": 2, "text": "SSH"})
        );
    }

    #[test]
    fn validation_rejects_bad_input() {
        assert!(doc(vec![]).validate().is_ok());
        let mut d = doc(vec![]);
        d.file_stem = "../etc/passwd".into();
        assert!(d.validate().is_err());
        d.file_stem = String::new();
        assert!(d.validate().is_err());
        let table = ReportBlock::Table {
            headers: vec!["a".into(), "b".into()],
            rows: vec![vec!["1".into()]],
        };
        assert!(doc(vec![table]).validate().is_err());
        let heading = ReportBlock::Heading {
            level: 7,
            text: "x".into(),
        };
        assert!(doc(vec![heading]).validate().is_err());
        let long = ReportBlock::Paragraph {
            text: "x".repeat(ReportDocument::MAX_TEXT + 1),
        };
        assert!(doc(vec![long]).validate().is_err());
    }
}
