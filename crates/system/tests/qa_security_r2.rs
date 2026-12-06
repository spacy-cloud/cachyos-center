#![allow(clippy::unwrap_used)]
//! QA round 2 (PR #10, b138dba): process group kill, journal_readable,
//! sudo heuristic, sshd completeness.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use cachyos_center_system::process;
use cachyos_center_system::security::{JournalEntry, journal_readable, sshd_config, summarize};

fn running(marker: &str) -> bool {
    Command::new("pgrep")
        .args(["-f", marker])
        .output()
        .is_ok_and(|o| o.status.success())
}

fn kill(marker: &str) {
    let _ = Command::new("pkill").args(["-f", marker]).status();
}

#[test]
fn timeout_kills_the_whole_group() {
    let marker = "sleep 37.123";
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &format!("{marker}; true")]);
    let start = Instant::now();
    assert!(process::run(cmd, Duration::from_millis(200), 64).is_none());
    assert!(start.elapsed() < Duration::from_secs(2));
    std::thread::sleep(Duration::from_millis(100));
    let left = running(marker);
    kill(marker);
    assert!(!left, "grandchild survived the timeout");
}

#[test]
fn normal_exit_returns_output_promptly_and_completely() {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "head -c 20000000 /dev/zero; printf end >&2"]);
    let start = Instant::now();
    let out = process::run(cmd, Duration::from_secs(20), 64 * 1024 * 1024).unwrap();
    assert!(out.status.success());
    assert_eq!(out.stdout.len(), 20_000_000);
    assert!(!out.truncated);
    assert_eq!(out.stderr, b"end");
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn failing_child_keeps_status_and_output() {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "echo out; echo err >&2; exit 3"]);
    let out = process::run(cmd, Duration::from_secs(5), 1024).unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(out.stdout, b"out\n");
    assert_eq!(out.stderr, b"err\n");
}

/// The child exits normally, but a background grandchild keeps stdout open past
/// the deadline: the output the child wrote must not be lost, and the
/// grandchild should not stay behind.
#[test]
fn background_grandchild_after_normal_exit() {
    let marker = "sleep 38.321";
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &format!("echo hello; {marker} & exit 0")]);
    let start = Instant::now();
    let out = process::run(cmd, Duration::from_millis(500), 1024);
    let took = start.elapsed();
    let left = running(marker);
    kill(marker);
    assert!(took < Duration::from_secs(3), "returned after {took:?}");
    let out = out.expect("normal exit must give Some");
    assert!(out.status.success());
    assert_eq!(out.stdout, b"hello\n", "output of a successful child lost");
    assert!(!left, "background grandchild left running");
}

#[test]
fn setsid_escape_does_not_block_forever() {
    let marker = "sleep 39.456";
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &format!("setsid {marker} & sleep 5")]);
    let start = Instant::now();
    assert!(process::run(cmd, Duration::from_millis(200), 64).is_none());
    let took = start.elapsed();
    kill(marker);
    assert!(took < Duration::from_secs(3), "returned after {took:?}");
}

#[test]
fn many_parallel_runs_do_not_kill_each_other() {
    let results: Vec<_> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..12)
            .map(|i| {
                s.spawn(move || {
                    let mut cmd = Command::new("sh");
                    if i % 2 == 0 {
                        cmd.args(["-c", "sleep 2; true"]);
                        process::run(cmd, Duration::from_millis(100), 64).is_none()
                    } else {
                        cmd.args(["-c", "sleep 0.5; echo ok"]);
                        process::run(cmd, Duration::from_secs(5), 64)
                            .is_some_and(|o| o.status.success() && o.stdout == b"ok\n")
                    }
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert!(results.iter().all(|ok| *ok), "{results:?}");
}

const GROUP: &str =
    "root:x:0:\nwheel:x:998:alice\nadm:x:4:\nsystemd-journal:x:190:\nwheel2:x:999:\nusers:x:984:\n";

fn status(uid: &str, gid: &str, groups: &str) -> String {
    format!(
        "Name:\tx\nUmask:\t0022\nState:\tR\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\nGid:\t{gid}\t{gid}\t{gid}\t{gid}\nFDSize:\t64\nGroups:\t{groups}\n"
    )
}

#[test]
fn journal_readable_by_root_and_group_members_only() {
    assert!(journal_readable(&status("0", "0", ""), ""));
    assert!(journal_readable(&status("1000", "1000", "984 998 "), GROUP));
    assert!(
        journal_readable(&status("1000", "4", ""), GROUP),
        "primary group adm"
    );
    assert!(journal_readable(&status("1000", "1000", "190"), GROUP));
    assert!(!journal_readable(
        &status("1000", "1000", "984 999 9980 99"),
        GROUP
    ));
    assert!(!journal_readable(&status("1000", "1000", ""), GROUP));
    // Effective uid 0 but real uid not (setuid): the real uid decides here.
    assert!(!journal_readable(&status("1000", "1000", ""), ""));
    // Garbage must not panic or grant access.
    assert!(!journal_readable("", GROUP));
    assert!(!journal_readable(
        "Uid:\nGid:\nGroups:",
        ":::\nwheel\nwheel:x\n"
    ));
    assert!(!journal_readable(
        &status("1000", "1000", "998"),
        "wheel:x:\n"
    ));
}

fn sudo(line: &str) -> JournalEntry {
    JournalEntry {
        time: 1,
        identifier: "sudo".into(),
        message: line.into(),
    }
}

#[test]
fn sudo_heuristic_edge_cases() {
    let cases: [(&str, u32, u32); 10] = [
        (
            "alice : TTY=pts/1 ; PWD=/home/a ; USER=root ; COMMAND=/usr/bin/id",
            1,
            0,
        ),
        // No TTY (GUI, cron, systemd-run): still an executed command.
        (
            "alice : PWD=/home/a ; USER=root ; COMMAND=/usr/bin/id",
            1,
            0,
        ),
        (
            "alice : TTY=unknown ; PWD=/ ; USER=root ; ENV=A=b ; COMMAND=/usr/bin/id x;y",
            1,
            0,
        ),
        // PWD with ';' and '=' before COMMAND.
        (
            "alice : PWD=/tmp/a;b=c ; USER=root ; COMMAND=/usr/bin/id",
            1,
            0,
        ),
        (
            "alice : command not allowed ; TTY=pts/1 ; PWD=/ ; USER=root ; COMMAND=/usr/bin/id",
            0,
            1,
        ),
        (
            "alice : 1 incorrect password attempt ; TTY=pts/1 ; PWD=/ ; USER=root ; COMMAND=/usr/bin/id",
            0,
            1,
        ),
        (
            "alice : a password is required ; TTY=pts/1 ; PWD=/ ; USER=root ; COMMAND=/usr/bin/true",
            0,
            1,
        ),
        (
            "alice : user NOT in sudoers ; TTY=pts/1 ; PWD=/ ; USER=root ; COMMAND=/usr/bin/id",
            0,
            1,
        ),
        // Long commands: sudo continues in a second line without fields.
        ("alice : (command continued) --opt=x ; y", 0, 0),
        // Not a sudo log line at all.
        ("alice : unable to resolve host foo", 0, 0),
    ];
    for (line, commands, refused) in cases {
        let s = summarize(&[sudo(line)]);
        let got = s
            .sudo
            .first()
            .map(|u| (u.commands, u.refused))
            .unwrap_or((0, 0));
        assert_eq!(got, (commands, refused), "{line}");
    }
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn sshd_unreadable_include_directory_marks_config_incomplete() {
    let tmp = tempfile::tempdir().unwrap();
    let etc = tmp.path().join("etc");
    write(
        &etc.join("ssh/sshd_config"),
        "Include /ETC/ssh/sshd_config.d/*.conf\n"
            .replace("/ETC", &etc.to_string_lossy())
            .as_str(),
    );
    write(
        &etc.join("ssh/sshd_config.d/50-x.conf"),
        "PasswordAuthentication no\n",
    );
    let d = etc.join("ssh/sshd_config.d");
    std::fs::set_permissions(&d, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
    let (settings, complete) = sshd_config(&etc);
    std::fs::set_permissions(&d, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let pw = settings
        .iter()
        .find(|s| s.name == "PasswordAuthentication")
        .unwrap();
    assert!(
        !complete,
        "unreadable include directory not noticed; PasswordAuthentication shown as {} ({})",
        pw.value,
        if pw.explicit { "set" } else { "default" }
    );
}

#[test]
fn sshd_unreadable_main_file_and_file_include() {
    let tmp = tempfile::tempdir().unwrap();
    let etc = tmp.path().join("etc");
    write(
        &etc.join("ssh/sshd_config"),
        "Include sshd_config.d/secret.conf\nPort 22\nPort 22\nPort 2222\nAllowUsers a b\nAllowUsers c a\n",
    );
    write(
        &etc.join("ssh/sshd_config.d/secret.conf"),
        "PasswordAuthentication no\n",
    );
    let f = etc.join("ssh/sshd_config.d/secret.conf");
    std::fs::set_permissions(&f, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
    let (settings, complete) = sshd_config(&etc);
    let get = |n: &str| {
        settings
            .iter()
            .find(|s| s.name == n)
            .map(|s| s.value.clone())
    };
    assert!(!complete);
    assert_eq!(get("Port").as_deref(), Some("22 2222"));
    assert_eq!(get("AllowUsers").as_deref(), Some("a b c"));
    let main = etc.join("ssh/sshd_config");
    std::fs::set_permissions(&main, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
    let (settings, complete) = sshd_config(&etc);
    std::fs::set_permissions(&f, std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();
    std::fs::set_permissions(&main, std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();
    assert!(settings.is_empty() && !complete);
}
