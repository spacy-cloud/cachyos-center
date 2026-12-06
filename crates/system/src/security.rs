//! Collector for the security overview ([`SecurityReport`]).
//!
//! Sources: the system journal via `journalctl` (SSH, sudo, PAM, logind), sshd
//! configuration, `/proc/net`, systemd units of the firewalls, EFI variables,
//! block device mapping, CPU vulnerability files, `/proc/sys` and the account
//! databases. Nothing needs root; unreadable sources are left empty.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use cachyos_center_core::Timestamp;
use cachyos_center_core::security::{
    Account, AuthFailure, CpuVulnerability, Exposure, FirewallService, Hardening, JournalAccess,
    JournalCoverage, KernelSetting, ListeningSocket, MountEncryption, SecureBoot, SecurityReport,
    SessionCount, SshFailure, SshLogin, SshOverview, SshSetting, SudoUsage,
};

use crate::process;
use crate::units::{self, Scope};

/// Upper bound of journal entries read per report.
pub const JOURNAL_LIMIT: usize = 50_000;
/// Longest list shown per table (the rest is summed up in the UI).
const LIST_LIMIT: usize = 50;
/// Attacker-controlled strings (user names from SSH) are cut to this length.
const NAME_LIMIT: usize = 64;

/// Filesystem roots, replaceable in tests.
#[derive(Debug, Clone)]
pub struct Roots {
    pub proc: PathBuf,
    pub sys: PathBuf,
    pub etc: PathBuf,
    pub dev: PathBuf,
    pub home: Option<PathBuf>,
}

impl Roots {
    pub fn system() -> Self {
        Self {
            proc: "/proc".into(),
            sys: "/sys".into(),
            etc: "/etc".into(),
            dev: "/dev".into(),
            home: std::env::var_os("HOME").map(PathBuf::from),
        }
    }
}

fn read(path: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// Removes control characters and cuts overly long strings from log lines.
pub fn clean(s: &str) -> String {
    let mut out: String = s
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_LIMIT)
        .collect();
    if s.chars().filter(|c| !c.is_control()).count() > NAME_LIMIT {
        out.push('…');
    }
    out
}

// ---- Journal -------------------------------------------------------------------------

/// One relevant journal entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalEntry {
    pub time: Timestamp,
    pub identifier: String,
    pub message: String,
}

/// Messages the report evaluates (journalctl `--grep`, case-sensitive).
const JOURNAL_PATTERN: &str = "Accepted |Failed (password|publickey|none|keyboard-interactive) for |Invalid user |authentication failure|COMMAND=|incorrect password attempt|NOT in sudoers|New session ";
/// Fallback without pattern support: the programs that write those messages.
const JOURNAL_IDENTIFIERS: [&str; 7] = [
    "sshd",
    "sshd-session",
    "sudo",
    "su",
    "login",
    "systemd-logind",
    "polkit-agent-helper-1",
];

fn field_text(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(s) => Some(s.clone()),
        // Non-UTF-8 messages come as an array of bytes.
        serde_json::Value::Array(bytes) => {
            let raw: Vec<u8> = bytes
                .iter()
                .filter_map(|b| b.as_u64().and_then(|b| u8::try_from(b).ok()))
                .collect();
            Some(String::from_utf8_lossy(&raw).into_owned())
        }
        _ => None,
    }
}

/// Parses `journalctl -o json` output (one object per line).
pub fn parse_journal(text: &str) -> Vec<JournalEntry> {
    text.lines()
        .filter_map(|line| {
            let v: serde_json::Value = serde_json::from_str(line).ok()?;
            let usec: i64 = v.get("__REALTIME_TIMESTAMP")?.as_str()?.parse().ok()?;
            let identifier = v
                .get("SYSLOG_IDENTIFIER")
                .or_else(|| v.get("_COMM"))
                .and_then(field_text)
                .unwrap_or_default();
            let message = v.get("MESSAGE").and_then(field_text)?;
            Some(JournalEntry {
                time: usec / 1_000_000,
                identifier,
                message,
            })
        })
        .collect()
}

/// Oldest entry from `journalctl --list-boots -o json`.
pub fn oldest_from_boots(text: &str) -> Option<Timestamp> {
    let boots: Vec<serde_json::Value> = serde_json::from_str(text.trim()).ok()?;
    boots
        .iter()
        .filter_map(|b| b.get("first_entry")?.as_i64())
        .filter(|&usec| usec > 0)
        .min()
        .map(|usec| usec / 1_000_000)
}

fn journalctl(args: &[String]) -> Option<process::Output> {
    let mut cmd = Command::new("journalctl");
    cmd.args(args).env("LC_ALL", "C").env("SYSTEMD_COLORS", "0");
    process::run(cmd, Duration::from_secs(20), 64 * 1024 * 1024)
}

/// Groups whose members may read the whole system journal (systemd's ACL).
const JOURNAL_GROUPS: [&str; 3] = ["wheel", "adm", "systemd-journal"];

/// Whether the process may read the system journal: root, or a member of
/// `wheel`, `adm` or `systemd-journal` (`/proc/self/status` + `/etc/group`).
pub fn journal_readable(status: &str, group: &str) -> bool {
    let field = |name: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(name))
            .map(|v| v.split_whitespace().map(str::to_string).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    if field("Uid:").first().map(String::as_str) == Some("0") {
        return true;
    }
    let mut gids = field("Groups:");
    gids.extend(field("Gid:").into_iter().take(1));
    group.lines().any(|line| {
        let f: Vec<&str> = line.split(':').collect();
        f.len() >= 3 && JOURNAL_GROUPS.contains(&f[0]) && gids.iter().any(|g| g == f[2])
    })
}

/// Reads the relevant entries of the period from the system journal.
pub fn read_journal(
    roots: &Roots,
    since: Timestamp,
    until: Timestamp,
) -> (JournalCoverage, Vec<JournalEntry>) {
    // No `--quiet`: it suppresses the warning about inaccessible system journals.
    let base = vec![
        "--no-pager".to_string(),
        "--output=json".to_string(),
        "--output-fields=MESSAGE,SYSLOG_IDENTIFIER,_COMM".to_string(),
        format!("--since=@{since}"),
        format!("--until=@{until}"),
        format!("--lines={JOURNAL_LIMIT}"),
    ];
    let mut args = base.clone();
    args.push("--case-sensitive=true".into());
    args.push(format!("--grep={JOURNAL_PATTERN}"));
    let mut out = journalctl(&args);
    if out.as_ref().is_some_and(|o| !o.status.success()) {
        // journalctl without PCRE2: filter by the writing programs instead.
        let mut args = base;
        for id in JOURNAL_IDENTIFIERS {
            args.push(format!("--identifier={id}"));
        }
        out = journalctl(&args);
    }
    let Some(out) = out.filter(|o| o.status.success()) else {
        return (
            JournalCoverage {
                access: JournalAccess::Unavailable,
                oldest_entry: None,
                truncated: false,
            },
            Vec::new(),
        );
    };
    let stderr = String::from_utf8_lossy(&out.stderr);
    let groups_ok = journal_readable(
        &read(roots.proc.join("self/status")).unwrap_or_default(),
        &read(roots.etc.join("group")).unwrap_or_default(),
    );
    let access = if !groups_ok
        || stderr.contains("not seeing messages from other users and the system")
        || stderr.contains("insufficient permissions")
    {
        JournalAccess::Limited
    } else {
        JournalAccess::Full
    };
    let entries = parse_journal(&String::from_utf8_lossy(&out.stdout));
    let oldest = journalctl(&[
        "--no-pager".into(),
        "--quiet".into(),
        "--list-boots".into(),
        "--output=json".into(),
    ])
    .filter(|o| o.status.success())
    .and_then(|o| oldest_from_boots(&String::from_utf8_lossy(&o.stdout)));
    (
        JournalCoverage {
            access,
            oldest_entry: oldest,
            truncated: out.truncated || entries.len() >= JOURNAL_LIMIT,
        },
        entries,
    )
}

/// Events evaluated from the journal.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct JournalSummary {
    pub ssh_logins: Vec<SshLogin>,
    pub ssh_failures: Vec<SshFailure>,
    pub sudo: Vec<SudoUsage>,
    pub auth_failures: Vec<AuthFailure>,
    pub sessions: Vec<SessionCount>,
}

/// `<user> from <address> port <n>…` → (user, address).
fn user_from(rest: &str) -> Option<(String, String)> {
    let (user, tail) = rest.rsplit_once(" from ")?;
    let address = tail.split_whitespace().next()?;
    Some((clean(user), clean(address)))
}

/// `key=value` of a PAM message (`… user=demo`).
fn pam_field<'a>(message: &'a str, key: &str) -> Option<&'a str> {
    message
        .split(|c: char| c.is_whitespace() || c == ';')
        .find_map(|part| part.strip_prefix(key)?.strip_prefix('='))
}

fn bump<K: Ord>(map: &mut BTreeMap<K, (u32, Timestamp)>, key: K, time: Timestamp) {
    let entry = map.entry(key).or_insert((0, time));
    entry.0 += 1;
    entry.1 = entry.1.max(time);
}

fn top<T>(mut list: Vec<T>, count: impl Fn(&T) -> u32) -> Vec<T> {
    list.sort_by_key(|item| std::cmp::Reverse(count(item)));
    list.truncate(LIST_LIMIT);
    list
}

pub fn summarize(entries: &[JournalEntry]) -> JournalSummary {
    let mut logins: BTreeMap<(String, String, String), (u32, Timestamp)> = BTreeMap::new();
    let mut failures: BTreeMap<(String, String, bool), (u32, Timestamp)> = BTreeMap::new();
    let mut sudo: BTreeMap<String, (u32, u32, Timestamp)> = BTreeMap::new();
    let mut pam: BTreeMap<(String, String), (u32, Timestamp)> = BTreeMap::new();
    let mut sessions: BTreeMap<String, (u32, Timestamp)> = BTreeMap::new();

    for e in entries {
        let m = e.message.as_str();
        let id = e.identifier.as_str();
        if id.starts_with("sshd") {
            if let Some(rest) = m.strip_prefix("Accepted ") {
                if let Some((method, rest)) = rest.split_once(" for ")
                    && let Some((user, address)) = user_from(rest)
                {
                    bump(&mut logins, (user, clean(method), address), e.time);
                }
            } else if let Some(rest) = m.strip_prefix("Invalid user ") {
                if let Some((user, address)) = user_from(rest) {
                    bump(&mut failures, (user, address, true), e.time);
                }
            } else if let Some(rest) = m.strip_prefix("Failed ")
                && let Some((_, rest)) = rest.split_once(" for ")
                // "for invalid user" was already counted by its "Invalid user" line.
                && !rest.starts_with("invalid user ")
                && let Some((user, address)) = user_from(rest)
            {
                bump(&mut failures, (user, address, false), e.time);
            }
        }
        if id == "sudo"
            && !m.starts_with("pam_")
            && let Some((user, rest)) = m.split_once(" : ")
        {
            let entry = sudo.entry(clean(user.trim())).or_insert((0, 0, e.time));
            // An executed command starts with its fields (`TTY=…`, `PWD=…`); a
            // refusal starts with the reason ("command not allowed", "3 incorrect
            // password attempts", "user NOT in sudoers", …).
            let first = rest.split(';').next().unwrap_or("").trim();
            if rest.contains("COMMAND=") {
                if first.contains('=') {
                    entry.0 += 1;
                } else {
                    entry.1 += 1;
                }
            }
            entry.2 = entry.2.max(e.time);
        }
        if let Some(rest) = m.strip_prefix("pam_")
            && m.contains(":auth): authentication failure")
            && let Some((_, service)) = rest.split_once('(')
            && let Some((service, _)) = service.split_once(':')
        {
            let user = pam_field(m, "user").unwrap_or("");
            bump(&mut pam, (clean(service), clean(user)), e.time);
        }
        if id == "systemd-logind"
            && let Some(rest) = m.strip_prefix("New session ")
            && let Some((_, user)) = rest.split_once(" of user ")
        {
            bump(&mut sessions, clean(user.trim_end_matches('.')), e.time);
        }
    }

    JournalSummary {
        ssh_logins: top(
            logins
                .into_iter()
                .map(|((user, method, address), (count, last))| SshLogin {
                    user,
                    method,
                    address,
                    count,
                    last,
                })
                .collect(),
            |l| l.count,
        ),
        ssh_failures: top(
            failures
                .into_iter()
                .map(
                    |((user, address, invalid_user), (count, last))| SshFailure {
                        user,
                        address,
                        invalid_user,
                        count,
                        last,
                    },
                )
                .collect(),
            |f| f.count,
        ),
        sudo: top(
            sudo.into_iter()
                .map(|(user, (commands, refused, last))| SudoUsage {
                    user,
                    commands,
                    refused,
                    last,
                })
                .collect(),
            |s| s.commands + s.refused,
        ),
        auth_failures: top(
            pam.into_iter()
                .map(|((service, user), (count, last))| AuthFailure {
                    service,
                    user,
                    count,
                    last,
                })
                .collect(),
            |a| a.count,
        ),
        sessions: top(
            sessions
                .into_iter()
                .map(|(user, (count, last))| SessionCount { user, count, last })
                .collect(),
            |s| s.count,
        ),
    }
}

// ---- sshd ----------------------------------------------------------------------------

/// Options shown in the report with the OpenSSH default.
const SSH_OPTIONS: [(&str, Option<&str>); 10] = [
    ("Port", Some("22")),
    ("ListenAddress", None),
    ("PermitRootLogin", Some("prohibit-password")),
    ("PasswordAuthentication", Some("yes")),
    ("KbdInteractiveAuthentication", Some("yes")),
    ("PubkeyAuthentication", Some("yes")),
    ("PermitEmptyPasswords", Some("no")),
    ("X11Forwarding", Some("no")),
    ("AllowUsers", None),
    ("AllowGroups", None),
];

/// Files of an `Include` pattern; an unreadable directory sets `incomplete`.
fn expand_include(pattern: &str, ssh_dir: &Path, incomplete: &mut bool) -> Vec<PathBuf> {
    let path = if Path::new(pattern).is_absolute() {
        PathBuf::from(pattern)
    } else {
        ssh_dir.join(pattern)
    };
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return Vec::new();
    };
    let Some((prefix, suffix)) = name.split_once('*') else {
        return vec![path];
    };
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                *incomplete = true;
            }
            return Vec::new();
        }
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(prefix) && n.ends_with(suffix))
        })
        .collect();
    files.sort();
    files
}

/// Options sshd collects from every line instead of taking the first value.
const SSH_MULTI: [&str; 4] = ["port", "listenaddress", "allowusers", "allowgroups"];

#[derive(Default)]
struct SshdValues {
    values: HashMap<String, String>,
    /// An existing (included) file could not be read; defaults may be wrong.
    incomplete: bool,
}

/// Collects global options (first value wins, like sshd; `Port`, `ListenAddress`,
/// `AllowUsers` and `AllowGroups` accumulate). `Match` blocks end the global
/// part of a file.
fn read_sshd(path: &Path, ssh_dir: &Path, depth: u8, out: &mut SshdValues) -> bool {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                out.incomplete = true;
            }
            return false;
        }
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line
            .split_once(|c: char| c.is_whitespace() || c == '=')
            .map(|(k, v)| {
                (
                    k,
                    v.trim_start_matches(|c: char| c.is_whitespace() || c == '=')
                        .trim(),
                )
            })
            .unwrap_or((line, ""));
        let key = key.to_ascii_lowercase();
        if key == "match" {
            break;
        }
        if key == "include" {
            if depth < 4 {
                for pattern in value.split_whitespace() {
                    let files = expand_include(pattern, ssh_dir, &mut out.incomplete);
                    for file in files {
                        read_sshd(&file, ssh_dir, depth + 1, out);
                    }
                }
            }
            continue;
        }
        let key = if key == "challengeresponseauthentication" {
            "kbdinteractiveauthentication".to_string()
        } else {
            key
        };
        if SSH_MULTI.contains(&key.as_str()) {
            let entry = out.values.entry(key).or_default();
            for v in value.split_whitespace() {
                if !entry.split(' ').any(|e| e == v) {
                    if !entry.is_empty() {
                        entry.push(' ');
                    }
                    entry.push_str(v);
                }
            }
        } else {
            out.values.entry(key).or_insert_with(|| value.to_string());
        }
    }
    true
}

pub fn sshd_settings(etc: &Path) -> Vec<SshSetting> {
    sshd_config(etc).0
}

/// Effective options and whether every configuration file was readable.
pub fn sshd_config(etc: &Path) -> (Vec<SshSetting>, bool) {
    let ssh_dir = etc.join("ssh");
    let mut read_values = SshdValues::default();
    if !read_sshd(&ssh_dir.join("sshd_config"), &ssh_dir, 0, &mut read_values) {
        return (Vec::new(), !read_values.incomplete);
    }
    let complete = !read_values.incomplete;
    let values = read_values.values;
    let settings = SSH_OPTIONS
        .iter()
        .filter_map(
            |(name, default)| match values.get(&name.to_ascii_lowercase()) {
                Some(v) => Some(SshSetting {
                    name: (*name).into(),
                    value: clean(v),
                    explicit: true,
                }),
                None => default.map(|d| SshSetting {
                    name: (*name).into(),
                    value: d.into(),
                    explicit: false,
                }),
            },
        )
        .collect();
    (settings, complete)
}

/// Whitespace-separated tokens; quoted option values (`command="…"`) stay inside
/// their token, so text in them is never taken for a key type.
fn key_tokens(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for c in line.chars() {
        if escaped {
            current.push(c);
            escaped = false;
        } else if c == '\\' && quoted {
            current.push(c);
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
            current.push(c);
        } else if c.is_whitespace() && !quoted {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        } else {
            current.push(c);
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// Key types of `authorized_keys`; options and comments are skipped.
pub fn authorized_key_types(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            key_tokens(l)
                .into_iter()
                .find(|t| t.starts_with("ssh-") || t.starts_with("ecdsa-") || t.starts_with("sk-"))
                .map(|t| clean(&t))
        })
        .collect()
}

// ---- Listening sockets ---------------------------------------------------------------

fn ipv4_from_hex(hex: &str) -> Option<std::net::Ipv4Addr> {
    let n = u32::from_str_radix(hex, 16).ok()?;
    Some(std::net::Ipv4Addr::from(n.to_le_bytes()))
}

fn ipv6_from_hex(hex: &str) -> Option<std::net::Ipv6Addr> {
    if hex.len() != 32 {
        return None;
    }
    let mut bytes = [0u8; 16];
    for (i, chunk) in bytes.chunks_mut(4).enumerate() {
        let word = u32::from_str_radix(hex.get(i * 8..i * 8 + 8)?, 16).ok()?;
        chunk.copy_from_slice(&word.to_le_bytes());
    }
    Some(std::net::Ipv6Addr::from(bytes))
}

fn exposure(ip: &std::net::IpAddr) -> Exposure {
    if ip.is_loopback() {
        Exposure::Local
    } else if ip.is_unspecified() {
        Exposure::All
    } else {
        Exposure::Address
    }
}

pub fn service_name(protocol: &str, port: u16) -> Option<&'static str> {
    Some(match (protocol, port) {
        (_, 22) => "SSH",
        (_, 53) => "DNS",
        ("udp", 67 | 68) => "DHCP",
        ("udp", 546 | 547) => "DHCPv6",
        ("tcp", 80 | 8080) => "HTTP",
        ("tcp", 443) => "HTTPS",
        (_, 111) => "rpcbind",
        (_, 137..=139) => "NetBIOS",
        ("tcp", 445) => "SMB",
        (_, 631) => "IPP (Drucken)",
        ("udp", 1900) => "SSDP",
        (_, 1716) => "KDE Connect",
        ("tcp", 2375 | 2376) => "Docker",
        ("tcp", 3306) => "MySQL",
        ("tcp", 3389) => "RDP",
        ("tcp", 5432) => "PostgreSQL",
        ("udp", 5353) => "mDNS",
        (_, 5355) => "LLMNR",
        ("tcp", 5900..=5909) => "VNC",
        ("tcp", 6379) => "Redis",
        ("tcp", 8384) | (_, 22000) | ("udp", 21027) => "Syncthing",
        ("tcp", 11434) => "Ollama",
        (_, 27036) => "Steam",
        ("udp", 51820) => "WireGuard",
        _ => return None,
    })
}

/// Parses one `/proc/net/{tcp,udp}{,6}` table: (address, port, inode).
pub fn parse_proc_net(text: &str, protocol: &str, v6: bool) -> Vec<(std::net::IpAddr, u16, u64)> {
    text.lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let (local, remote, state, inode) = (f.get(1)?, f.get(2)?, f.get(3)?, f.get(9)?);
            // TCP: LISTEN. UDP: unconnected sockets (no remote address).
            let listening = match protocol {
                "tcp" => *state == "0A",
                _ => *state == "07" && remote.split(':').next()?.bytes().all(|b| b == b'0'),
            };
            if !listening {
                return None;
            }
            let (addr, port) = local.split_once(':')?;
            let ip = if v6 {
                std::net::IpAddr::V6(ipv6_from_hex(addr)?)
            } else {
                std::net::IpAddr::V4(ipv4_from_hex(addr)?)
            };
            let port = u16::from_str_radix(port, 16).ok()?;
            Some((ip, port, inode.parse().ok()?))
        })
        .collect()
}

/// Socket inode → process name, for the processes the user may inspect.
fn socket_owners(proc: &Path) -> HashMap<u64, String> {
    let mut owners = HashMap::new();
    for entry in std::fs::read_dir(proc).into_iter().flatten().flatten() {
        let pid_dir = entry.path();
        if !entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        let Ok(fds) = std::fs::read_dir(pid_dir.join("fd")) else {
            continue;
        };
        let mut name = None;
        for fd in fds.flatten() {
            let Ok(target) = std::fs::read_link(fd.path()) else {
                continue;
            };
            let Some(inode) = target
                .to_str()
                .and_then(|t| t.strip_prefix("socket:["))
                .and_then(|t| t.strip_suffix(']'))
                .and_then(|t| t.parse::<u64>().ok())
            else {
                continue;
            };
            let name = name.get_or_insert_with(|| {
                read(pid_dir.join("comm"))
                    .map(|c| clean(c.trim()))
                    .unwrap_or_default()
            });
            owners.entry(inode).or_insert_with(|| name.clone());
        }
    }
    owners
}

pub fn listening(proc: &Path) -> Vec<ListeningSocket> {
    let owners = socket_owners(proc);
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for (file, protocol, v6) in [
        ("tcp", "tcp", false),
        ("tcp6", "tcp", true),
        ("udp", "udp", false),
        ("udp6", "udp", true),
    ] {
        let Some(text) = read(proc.join("net").join(file)) else {
            continue;
        };
        for (ip, port, inode) in parse_proc_net(&text, protocol, v6) {
            if !seen.insert((protocol, ip, port)) {
                continue;
            }
            out.push(ListeningSocket {
                protocol: protocol.into(),
                address: ip.to_string(),
                port,
                exposure: exposure(&ip),
                service: service_name(protocol, port).map(str::to_string),
                process: owners.get(&inode).filter(|n| !n.is_empty()).cloned(),
            });
        }
    }
    // Reachable from outside first, then by port.
    out.sort_by_key(|s| {
        (
            match s.exposure {
                Exposure::All => 0,
                Exposure::Address => 1,
                Exposure::Local => 2,
            },
            s.port,
            s.protocol.clone(),
        )
    });
    out
}

// ---- Firewall ------------------------------------------------------------------------

pub fn firewall() -> Vec<FirewallService> {
    ["ufw", "firewalld", "nftables", "iptables"]
        .into_iter()
        .filter_map(|name| {
            let state = units::show(Scope::System, &format!("{name}.service"))?;
            state.exists().then(|| FirewallService {
                name: name.into(),
                enabled: state.enabled(),
                active: state.active(),
            })
        })
        .collect()
}

// ---- Hardening -----------------------------------------------------------------------

const EFI_GLOBAL: &str = "8be4df61-93ca-11d2-aa0d-00e098032b8c";

fn efi_flag(sys: &Path, name: &str) -> Option<bool> {
    let raw = std::fs::read(
        sys.join("firmware/efi/efivars")
            .join(format!("{name}-{EFI_GLOBAL}")),
    )
    .ok()?;
    // 4 bytes of attributes, then the value.
    raw.get(4).map(|&b| b == 1)
}

pub fn secure_boot(sys: &Path) -> SecureBoot {
    if !sys.join("firmware/efi").is_dir() {
        return SecureBoot::Legacy;
    }
    match (efi_flag(sys, "SecureBoot"), efi_flag(sys, "SetupMode")) {
        (Some(true), _) => SecureBoot::Enabled,
        (_, Some(true)) => SecureBoot::SetupMode,
        (Some(false), _) => SecureBoot::Disabled,
        _ => SecureBoot::Unknown,
    }
}

/// Whether a block device (name under `/sys/class/block`) sits on dm-crypt.
fn block_encrypted(sys: &Path, name: &str, depth: u8) -> bool {
    let dir = sys.join("class/block").join(name);
    if read(dir.join("dm/uuid")).is_some_and(|u| u.starts_with("CRYPT-")) {
        return true;
    }
    depth < 8
        && std::fs::read_dir(dir.join("slaves"))
            .into_iter()
            .flatten()
            .flatten()
            .any(|s| block_encrypted(sys, &s.file_name().to_string_lossy(), depth + 1))
}

/// `/dev/...` source of a mount → block device name.
fn block_name(roots: &Roots, source: &str) -> Option<String> {
    let rel = source.strip_prefix("/dev/")?;
    let path = roots.dev.join(rel);
    let resolved = std::fs::canonicalize(&path).unwrap_or(path);
    resolved
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
}

/// (mount point, source) of the global mount table.
fn mounts(proc: &Path) -> Vec<(String, String)> {
    read(proc.join("self/mountinfo"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (left, right) = line.split_once(" - ")?;
            let mount = left.split_whitespace().nth(4)?;
            let source = right.split_whitespace().nth(1)?;
            Some((unescape_mount(mount), source.to_string()))
        })
        .collect()
}

fn unescape_mount(s: &str) -> String {
    s.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\134", "\\")
}

fn mount_encrypted(roots: &Roots, source: &str) -> Option<bool> {
    let name = block_name(roots, source)?;
    roots
        .sys
        .join("class/block")
        .join(&name)
        .exists()
        .then(|| block_encrypted(&roots.sys, &name, 0))
}

pub fn encryption(roots: &Roots) -> (Vec<MountEncryption>, Vec<String>) {
    let mounts = mounts(&roots.proc);
    let source_of = |target: &str| {
        mounts
            .iter()
            .rev()
            .find(|(m, _)| m == target)
            .map(|(_, s)| s.clone())
    };
    let mut out = Vec::new();
    for target in ["/", "/home"] {
        if let Some(source) = source_of(target) {
            out.push(MountEncryption {
                mount: target.into(),
                encrypted: mount_encrypted(roots, &source),
            });
        }
    }
    let root_encrypted = out.first().and_then(|m| m.encrypted);
    let swaps = read(roots.proc.join("swaps")).unwrap_or_default();
    let unencrypted_swap = swaps
        .lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            Some((f.first()?.to_string(), f.get(1)?.to_string()))
        })
        .filter(|(file, _)| !file.starts_with("/dev/zram"))
        .filter(|(file, kind)| {
            let encrypted = if kind == "partition" {
                mount_encrypted(roots, file)
            } else {
                // Swap files share the encryption of their file system (approximated by `/`).
                root_encrypted
            };
            encrypted == Some(false)
        })
        .map(|(file, _)| clean(&file))
        .collect();
    (out, unencrypted_swap)
}

pub fn vulnerabilities(sys: &Path) -> Vec<CpuVulnerability> {
    let mut list: Vec<CpuVulnerability> =
        std::fs::read_dir(sys.join("devices/system/cpu/vulnerabilities"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let status = read(e.path())?.trim().to_string();
                Some(CpuVulnerability {
                    name: e.file_name().to_string_lossy().into_owned(),
                    vulnerable: status.starts_with("Vulnerable"),
                    status,
                })
            })
            .collect();
    list.sort_by(|a, b| b.vulnerable.cmp(&a.vulnerable).then(a.name.cmp(&b.name)));
    list
}

/// sysctl settings with the value hardening guides recommend.
const KERNEL_SETTINGS: [(&str, &str, i64); 9] = [
    ("kernel.kptr_restrict", ">= 1", 1),
    ("kernel.dmesg_restrict", "1", 1),
    ("kernel.unprivileged_bpf_disabled", ">= 1", 1),
    ("kernel.yama.ptrace_scope", ">= 1", 1),
    ("kernel.randomize_va_space", "2", 2),
    ("fs.protected_symlinks", "1", 1),
    ("fs.protected_hardlinks", "1", 1),
    ("fs.protected_fifos", ">= 1", 1),
    ("net.ipv4.tcp_syncookies", "1", 1),
];

pub fn kernel_settings(proc: &Path) -> Vec<KernelSetting> {
    KERNEL_SETTINGS
        .iter()
        .filter_map(|(name, recommended, minimum)| {
            let value = read(proc.join("sys").join(name.replace('.', "/")))?
                .trim()
                .to_string();
            let ok = value.parse::<i64>().is_ok_and(|v| v >= *minimum);
            Some(KernelSetting {
                name: (*name).into(),
                value,
                recommended: (*recommended).into(),
                ok,
            })
        })
        .collect()
}

pub fn hardening(roots: &Roots) -> Hardening {
    let (encryption, unencrypted_swap) = encryption(roots);
    Hardening {
        secure_boot: secure_boot(&roots.sys),
        encryption,
        unencrypted_swap,
        vulnerabilities: vulnerabilities(&roots.sys),
        kernel: kernel_settings(&roots.proc),
        lsm: read(roots.sys.join("kernel/security/lsm"))
            .map(|l| {
                l.trim()
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
    }
}

// ---- Accounts ------------------------------------------------------------------------

const NO_LOGIN: [&str; 5] = ["nologin", "false", "sync", "halt", "shutdown"];
const ADMIN_GROUPS: [&str; 3] = ["wheel", "sudo", "admin"];

pub fn accounts_from(passwd: &str, group: &str) -> Vec<Account> {
    let mut admin_members = std::collections::BTreeSet::new();
    let mut admin_gids = std::collections::BTreeSet::new();
    for line in group.lines() {
        let f: Vec<&str> = line.split(':').collect();
        if f.len() >= 4 && ADMIN_GROUPS.contains(&f[0]) {
            admin_gids.insert(f[2].to_string());
            for member in f[3].split(',').filter(|m| !m.is_empty()) {
                admin_members.insert(member.to_string());
            }
        }
    }
    passwd
        .lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split(':').collect();
            if f.len() < 7 {
                return None;
            }
            let uid: u32 = f[2].parse().ok()?;
            let shell = f[6];
            let login =
                !shell.is_empty() && !NO_LOGIN.iter().any(|n| shell.rsplit('/').next() == Some(n));
            (login && (uid == 0 || (1000..60000).contains(&uid))).then(|| Account {
                name: clean(f[0]),
                uid,
                shell: clean(shell),
                admin: uid == 0 || admin_members.contains(f[0]) || admin_gids.contains(f[3]),
            })
        })
        .collect()
}

// ---- Report --------------------------------------------------------------------------

/// Collects the report for the last `days` days (journal part included).
pub fn collect(roots: &Roots, days: u32, now: Timestamp) -> SecurityReport {
    let since = now - i64::from(days.clamp(1, 90)) * 86_400;
    let (journal, entries) = read_journal(roots, since, now);
    collect_with(
        roots,
        since,
        now,
        journal,
        &summarize(&entries),
        firewall(),
        ssh_unit(),
    )
}

fn ssh_unit() -> (bool, bool, bool) {
    units::show(Scope::System, "sshd.service")
        .map(|s| (s.exists(), s.enabled(), s.active()))
        .unwrap_or((false, false, false))
}

/// Report from already gathered journal data, firewall and sshd unit (testable).
pub fn collect_with(
    roots: &Roots,
    since: Timestamp,
    until: Timestamp,
    journal: JournalCoverage,
    summary: &JournalSummary,
    firewall: Vec<FirewallService>,
    (installed, enabled, active): (bool, bool, bool),
) -> SecurityReport {
    let settings = if installed {
        sshd_config(&roots.etc)
    } else {
        (Vec::new(), true)
    };
    let authorized_keys = roots
        .home
        .as_ref()
        .and_then(|h| read(h.join(".ssh/authorized_keys")))
        .map(|t| authorized_key_types(&t))
        .unwrap_or_default();
    SecurityReport {
        host: read(roots.proc.join("sys/kernel/hostname")).map(|h| clean(h.trim())),
        since,
        until,
        journal,
        ssh: SshOverview {
            installed,
            enabled,
            active,
            settings: settings.0,
            config_complete: settings.1,
            authorized_keys,
            logins: summary.ssh_logins.clone(),
            failures: summary.ssh_failures.clone(),
        },
        sudo: summary.sudo.clone(),
        auth_failures: summary.auth_failures.clone(),
        sessions: summary.sessions.clone(),
        listening: listening(&roots.proc),
        firewall,
        hardening: hardening(roots),
        accounts: accounts_from(
            &read(roots.etc.join("passwd")).unwrap_or_default(),
            &read(roots.etc.join("group")).unwrap_or_default(),
        ),
        pending_updates: None,
        collected_at: until,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_addresses() {
        assert_eq!(ipv4_from_hex("0100007F").unwrap().to_string(), "127.0.0.1");
        assert_eq!(
            ipv6_from_hex("00000000000000000000000001000000")
                .unwrap()
                .to_string(),
            "::1"
        );
        assert!(ipv6_from_hex("zz").is_none());
    }

    #[test]
    fn clean_strips_controls_and_cuts() {
        assert_eq!(clean("ad\u{1b}[31mmin"), "ad[31mmin");
        assert_eq!(clean(&"a".repeat(100)).chars().count(), NAME_LIMIT + 1);
    }
}
