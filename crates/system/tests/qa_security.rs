#![allow(clippy::unwrap_used)]
//! QA (PR #10): parser robustness and counting of the security collector.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use cachyos_center_system::process;
use cachyos_center_system::security::{
    JournalEntry, Roots, accounts_from, authorized_key_types, encryption, oldest_from_boots,
    parse_journal, parse_proc_net, sshd_settings, summarize,
};

fn e(time: i64, identifier: &str, message: &str) -> JournalEntry {
    JournalEntry {
        time,
        identifier: identifier.into(),
        message: message.into(),
    }
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn roots(root: &Path) -> Roots {
    Roots {
        proc: root.join("proc"),
        sys: root.join("sys"),
        etc: root.join("etc"),
        dev: root.join("dev"),
        home: Some(root.join("home")),
    }
}

/// sudo logs refusals other than "incorrect password" and "NOT in sudoers"
/// with `COMMAND=` too (strings from sudoers.so). They must not count as run commands.
#[test]
fn sudo_refusals_with_command_are_not_counted_as_commands() {
    let entries = [
        e(
            1,
            "sudo",
            "   alice : command not allowed ; TTY=pts/1 ; PWD=/home/alice ; USER=root ; COMMAND=/usr/bin/id",
        ),
        e(
            2,
            "sudo",
            "   alice : a password is required ; TTY=pts/1 ; PWD=/home/alice ; USER=root ; COMMAND=/usr/bin/id",
        ),
        e(
            3,
            "sudo",
            "   alice : user NOT authorized on host ; TTY=pts/1 ; PWD=/home/alice ; USER=root ; COMMAND=/usr/bin/id",
        ),
        e(
            4,
            "sudo",
            "   alice : 3 incorrect password attempts ; TTY=pts/1 ; PWD=/home/alice ; USER=root ; COMMAND=/usr/bin/id",
        ),
        e(
            5,
            "sudo",
            "   alice : user NOT in sudoers ; TTY=pts/1 ; PWD=/home/alice ; USER=root ; COMMAND=/usr/bin/id",
        ),
        e(
            6,
            "sudo",
            "   alice : TTY=pts/1 ; PWD=/home/alice ; USER=root ; COMMAND=/usr/bin/true",
        ),
    ];
    let s = summarize(&entries);
    assert_eq!(s.sudo.len(), 1);
    assert_eq!(
        s.sudo[0].commands, 1,
        "refusals counted as commands: {:?}",
        s.sudo[0]
    );
    assert_eq!(s.sudo[0].refused, 5);
}

#[test]
fn ssh_failures_count_once_and_resist_injection() {
    let entries = [
        // One connection of an unknown user with three password tries.
        e(
            10,
            "sshd-session",
            "Invalid user admin from 203.0.113.5 port 4000",
        ),
        e(
            11,
            "sshd-session",
            "Failed password for invalid user admin from 203.0.113.5 port 4000 ssh2",
        ),
        e(
            12,
            "sshd-session",
            "Failed password for invalid user admin from 203.0.113.5 port 4000 ssh2",
        ),
        e(
            13,
            "sshd-session",
            "Failed none for invalid user admin from 203.0.113.5 port 4000 ssh2",
        ),
        // Injected " from " inside the user name: the real address is the last one.
        e(
            20,
            "sshd",
            "Invalid user x from 10.0.0.1 port 1 from 198.51.100.7 port 5555",
        ),
        e(
            21,
            "sshd",
            "Failed password for invalid user x from 10.0.0.1 port 1 from 198.51.100.7 port 5555 ssh2",
        ),
        // Empty user name.
        e(30, "sshd", "Invalid user  from 192.0.2.1 port 22"),
        // Existing user: every failed try counts.
        e(
            40,
            "sshd",
            "Failed password for root from 192.0.2.9 port 22 ssh2",
        ),
        e(
            41,
            "sshd",
            "Failed publickey for root from 192.0.2.9 port 22 ssh2",
        ),
        // Not sshd: ignored even with the same text.
        e(50, "logger", "Invalid user evil from 192.0.2.66 port 1"),
    ];
    let s = summarize(&entries);
    let find = |user: &str| s.ssh_failures.iter().find(|f| f.user == user).cloned();
    let admin = find("admin").unwrap();
    assert_eq!(
        (admin.count, admin.invalid_user, admin.address.as_str()),
        (1, true, "203.0.113.5")
    );
    let x = find("x from 10.0.0.1 port 1").unwrap();
    assert_eq!((x.count, x.address.as_str()), (1, "198.51.100.7"));
    assert_eq!(find("").unwrap().count, 1);
    let root = find("root").unwrap();
    assert_eq!((root.count, root.invalid_user), (2, false));
    assert!(find("evil").is_none());
    assert_eq!(s.ssh_failures.iter().map(|f| f.count).sum::<u32>(), 5);
}

#[test]
fn long_and_control_user_names_are_cleaned() {
    let long = "a".repeat(10_000);
    let entries = [
        e(
            1,
            "sshd",
            &format!("Invalid user {long} from 192.0.2.1 port 22"),
        ),
        e(
            2,
            "sshd",
            "Invalid user ad\u{1b}[2J\u{7}min\u{0} from 192.0.2.1 port 22",
        ),
    ];
    let s = summarize(&entries);
    assert!(s.ssh_failures.iter().all(|f| f.user.chars().count() <= 65));
    assert!(
        s.ssh_failures
            .iter()
            .all(|f| !f.user.chars().any(char::is_control))
    );
}

#[test]
fn journal_parser_survives_garbage() {
    let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
    let text = [
        "",
        "{}",
        "null",
        "[]",
        &deep,
        r#"{"__REALTIME_TIMESTAMP":"99999999999999999999999","MESSAGE":"x"}"#,
        r#"{"__REALTIME_TIMESTAMP":"-5","MESSAGE":"x"}"#,
        r#"{"__REALTIME_TIMESTAMP":1796000000000000,"MESSAGE":"x"}"#,
        r#"{"__REALTIME_TIMESTAMP":"1796000000000000","MESSAGE":12}"#,
        r#"{"__REALTIME_TIMESTAMP":"1796000000000000","MESSAGE":[300,-1,"a",65]}"#,
        r#"{"__REALTIME_TIMESTAMP":"1796000000000000","MESSAGE":"ok","SYSLOG_IDENTIFIER":["x"]}"#,
        "{\"__REALTIME_TIMESTAMP\":\"1796000000000000\",\"MESSAGE\":\"trunc",
    ]
    .join("\n");
    let entries = parse_journal(&text);
    assert!(entries.len() <= 4);
    assert!(entries.iter().any(|e| e.message == "A"));
    assert_eq!(oldest_from_boots("garbage"), None);
    assert_eq!(
        oldest_from_boots("[{\"first_entry\":0},{\"first_entry\":\"x\"}]"),
        None
    );
}

#[test]
fn proc_net_parser_survives_garbage() {
    let text = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
        0: 0100007F:0277 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 12345 1\n\
        1: ZZZZZZZZ:0016 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 1 1\n\
        2: 00000000:FFFFF 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 1 1\n\
        3: 00000000\n\
        4: 00000000:0016 00000000:0000 0A 0 0 0 0 0 notanumber\n\
        \n";
    let parsed = parse_proc_net(text, "tcp", false);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].1, 631);
    // IPv6 with a multibyte character at a chunk boundary must not panic.
    let v6 = "h\n 0: 0000000000000000000000000000000ä:0016 00000000000000000000000000000000:0000 0A 0 0 0 0 0 7\n";
    assert!(parse_proc_net(v6, "tcp", true).is_empty());
}

#[test]
fn accounts_parser_survives_garbage() {
    let passwd = "\n:\n::::::\nroot:x:0:0::/root:/bin/bash\nx:x:abc:0::/:/bin/sh\nalice:x:1000:1000::/home/alice:/usr/bin/fish\nsvc:x:1001:1001::/:/usr/bin/nologin\nbob:x:1002:10::/home/bob:\n";
    let group = "wheel\nwheel:x:10:alice,,\n:::\n";
    let accounts = accounts_from(passwd, group);
    let names: Vec<_> = accounts
        .iter()
        .map(|a| (a.name.as_str(), a.admin))
        .collect();
    assert_eq!(names, [("root", true), ("alice", true)]);
}

#[test]
fn sshd_match_in_include_and_repeated_options() {
    let tmp = tempfile::tempdir().unwrap();
    let etc = tmp.path().join("etc");
    write(
        &etc.join("ssh/sshd_config"),
        "Include sshd_config.d/*.conf\nPort 22\nPort 2222\nPasswordAuthentication=no\nMatch User x\n  PermitRootLogin yes\n",
    );
    // Match inside an include ends at the end of that file (as in sshd).
    write(
        &etc.join("ssh/sshd_config.d/10-a.conf"),
        "X11Forwarding yes\nMatch Address 10.0.0.0/8\n  PasswordAuthentication yes\n",
    );
    // Self-include must terminate.
    write(
        &etc.join("ssh/sshd_config.d/20-loop.conf"),
        "Include sshd_config.d/20-loop.conf\n",
    );
    let settings = sshd_settings(&etc);
    let get = |n: &str| {
        settings
            .iter()
            .find(|s| s.name == n)
            .map(|s| s.value.clone())
    };
    assert_eq!(get("X11Forwarding").as_deref(), Some("yes"));
    assert_eq!(get("PasswordAuthentication").as_deref(), Some("no"));
    assert_eq!(get("PermitRootLogin").as_deref(), Some("prohibit-password"));
    // sshd listens on both ports; the report should not hide the second one.
    assert!(
        get("Port").is_some_and(|p| p.contains("2222")),
        "only the first Port is reported: {:?}",
        get("Port")
    );
}

#[test]
fn authorized_keys_only_types_even_with_quoted_options() {
    let text = "# comment ssh-rsa\ncommand=\"echo ssh-dss\" ssh-ed25519 AAAAC3 alice@laptop\nsk-ssh-ed25519@openssh.com AAAA key\n\nno-pty ecdsa-sha2-nistp256 AAAA x\n";
    let types = authorized_key_types(text);
    assert_eq!(
        types,
        [
            "ssh-ed25519",
            "sk-ssh-ed25519@openssh.com",
            "ecdsa-sha2-nistp256"
        ],
        "option text taken as key type"
    );
    assert!(
        !types
            .iter()
            .any(|t| t.contains('@') && t.contains("laptop"))
    );
}

#[test]
fn dm_chain_with_cycle_terminates() {
    let tmp = tempfile::tempdir().unwrap();
    let r = roots(tmp.path());
    write(
        &r.proc.join("self/mountinfo"),
        "garbage line\n22 1 0:21 / / rw,relatime shared:1 - btrfs /dev/mapper/root rw\n23 1 0:22 / /home\\040x rw - ext4 /dev/sda1 rw\n",
    );
    write(&r.dev.join("dm-1"), "");
    std::os::unix::fs::symlink(r.dev.join("dm-1"), {
        std::fs::create_dir_all(r.dev.join("mapper")).unwrap();
        r.dev.join("mapper/root")
    })
    .unwrap();
    let block = r.sys.join("class/block");
    write(&block.join("dm-1/dm/uuid"), "LVM-abc\n");
    write(&block.join("dm-2/dm/uuid"), "LVM-def\n");
    std::fs::create_dir_all(block.join("dm-1/slaves/dm-2")).unwrap();
    std::fs::create_dir_all(block.join("dm-2/slaves/dm-1")).unwrap();
    std::fs::create_dir_all(block.join("dm-2/slaves/dm-2")).unwrap();
    write(
        &r.proc.join("swaps"),
        "Filename Type Size Used Priority\n/swap file 1 0 -2\n/dev/zram0 partition 1 0 100\n",
    );
    let start = Instant::now();
    let (mounts, swap) = encryption(&r);
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(mounts.len(), 1);
    assert_eq!(mounts[0].encrypted, Some(false));
    assert_eq!(swap, ["/swap"]);
}

/// The deadline of `process::run` only kills the direct child. A grandchild
/// that keeps stdout open (LaTeX helpers like mktexpk, shell pipelines) blocks
/// the reader thread until it exits, so the timeout does not hold.
#[test]
fn process_timeout_holds_when_a_grandchild_keeps_the_pipe() {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "sleep 4; true"]);
    let start = Instant::now();
    let out = process::run(cmd, Duration::from_millis(200), 1024);
    let took = start.elapsed();
    assert!(out.is_none());
    assert!(
        took < Duration::from_secs(2),
        "timeout 200 ms, returned after {took:?}"
    );
}
