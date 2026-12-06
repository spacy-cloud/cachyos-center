#![allow(clippy::unwrap_used)]
//! Security collector against fake journal output, configuration and sysfs.

use std::path::Path;

use cachyos_center_core::security::{Exposure, JournalAccess, JournalCoverage, SecureBoot};
use cachyos_center_system::security::{
    JournalEntry, Roots, accounts_from, authorized_key_types, collect_with, encryption,
    oldest_from_boots, parse_journal, parse_proc_net, secure_boot, sshd_settings, summarize,
};

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn link(target: &Path, at: &Path) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(target, at).unwrap();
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

fn entry(time: i64, identifier: &str, message: &str) -> JournalEntry {
    JournalEntry {
        time,
        identifier: identifier.into(),
        message: message.into(),
    }
}

#[test]
fn journal_json_is_parsed_including_byte_arrays() {
    let text = concat!(
        r#"{"__REALTIME_TIMESTAMP":"1796000000123456","SYSLOG_IDENTIFIER":"sshd-session","MESSAGE":"Accepted publickey for demo from 192.168.178.24 port 50000 ssh2: ED25519 SHA256:x"}"#,
        "\n",
        r#"{"__REALTIME_TIMESTAMP":"1796000001000000","_COMM":"sudo","MESSAGE":[100,101,109,111,32,58,32,255]}"#,
        "\n",
        "not json\n",
        r#"{"MESSAGE":"no timestamp"}"#,
        "\n",
    );
    let entries = parse_journal(text);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].time, 1_796_000_000);
    assert_eq!(entries[0].identifier, "sshd-session");
    assert_eq!(entries[1].identifier, "sudo");
    assert!(entries[1].message.starts_with("demo : "));
}

#[test]
fn oldest_entry_from_boot_list() {
    let text = r#"[{"index":-1,"boot_id":"a","first_entry":1796000000000000,"last_entry":1796100000000000},{"index":0,"boot_id":"b","first_entry":1796200000000000,"last_entry":1796300000000000}]"#;
    assert_eq!(oldest_from_boots(text), Some(1_796_000_000));
    assert_eq!(oldest_from_boots("garbage"), None);
}

#[test]
fn ssh_sudo_pam_and_sessions_are_counted() {
    let entries = vec![
        entry(
            10,
            "sshd-session",
            "Accepted publickey for demo from 192.168.178.24 port 50000 ssh2: ED25519 SHA256:x",
        ),
        entry(
            20,
            "sshd-session",
            "Accepted publickey for demo from 192.168.178.24 port 50001 ssh2: ED25519 SHA256:x",
        ),
        entry(
            30,
            "sshd",
            "Accepted password for demo from 192.168.178.31 port 50002 ssh2",
        ),
        // Unknown user: "Invalid user" counts, the following "Failed … invalid user" not again.
        entry(
            40,
            "sshd-session",
            "Invalid user admin from 203.0.113.57 port 4000",
        ),
        entry(
            41,
            "sshd-session",
            "Failed password for invalid user admin from 203.0.113.57 port 4000 ssh2",
        ),
        entry(
            50,
            "sshd-session",
            "Failed password for root from 198.51.100.9 port 4001 ssh2",
        ),
        entry(
            51,
            "sshd-session",
            "Failed password for root from 198.51.100.9 port 4002 ssh2",
        ),
        entry(
            60,
            "sudo",
            "    demo : TTY=pts/1 ; PWD=/home/demo ; USER=root ; COMMAND=/usr/bin/pacman -Syu",
        ),
        entry(
            61,
            "sudo",
            "    demo : TTY=pts/1 ; PWD=/home/demo ; USER=root ; COMMAND=/usr/bin/ls",
        ),
        entry(
            62,
            "sudo",
            "    demo : 3 incorrect password attempts ; TTY=pts/1 ; PWD=/home/demo ; USER=root ; COMMAND=/usr/bin/id",
        ),
        entry(
            63,
            "sudo",
            "     gast : user NOT in sudoers ; TTY=pts/2 ; PWD=/home/gast ; USER=root ; COMMAND=/usr/bin/id",
        ),
        entry(
            64,
            "sudo",
            "pam_unix(sudo:auth): authentication failure; logname=demo uid=1000 euid=0 tty=/dev/pts/1 ruser=demo rhost=  user=demo",
        ),
        entry(
            70,
            "hyprlock",
            "pam_unix(hyprlock:auth): authentication failure; logname= uid=1000 euid=1000 tty= ruser= rhost=  user=demo",
        ),
        entry(80, "systemd-logind", "New session 3 of user demo."),
        entry(81, "systemd-logind", "New session c1 of user greeter."),
        entry(82, "systemd-logind", "New session 4 of user demo."),
        // Unrelated messages are ignored.
        entry(90, "systemd", "Failed to start foo.service."),
        entry(91, "sshd", "Server listening on 0.0.0.0 port 22."),
    ];
    let s = summarize(&entries);

    assert_eq!(s.ssh_logins.len(), 2);
    let key = &s.ssh_logins[0];
    assert_eq!(
        (
            key.user.as_str(),
            key.method.as_str(),
            key.address.as_str(),
            key.count,
            key.last
        ),
        ("demo", "publickey", "192.168.178.24", 2, 20)
    );

    let failures: Vec<_> = s
        .ssh_failures
        .iter()
        .map(|f| (f.user.as_str(), f.address.as_str(), f.invalid_user, f.count))
        .collect();
    assert_eq!(
        failures,
        vec![
            ("root", "198.51.100.9", false, 2),
            ("admin", "203.0.113.57", true, 1)
        ]
    );

    let sudo: Vec<_> = s
        .sudo
        .iter()
        .map(|u| (u.user.as_str(), u.commands, u.refused))
        .collect();
    assert_eq!(sudo, vec![("demo", 2, 1), ("gast", 0, 1)]);

    let pam: Vec<_> = s
        .auth_failures
        .iter()
        .map(|a| (a.service.as_str(), a.user.as_str(), a.count))
        .collect();
    assert!(pam.contains(&("sudo", "demo", 1)));
    assert!(pam.contains(&("hyprlock", "demo", 1)));

    let sessions: Vec<_> = s
        .sessions
        .iter()
        .map(|x| (x.user.as_str(), x.count))
        .collect();
    assert_eq!(sessions, vec![("demo", 2), ("greeter", 1)]);
}

#[test]
fn attacker_controlled_user_names_are_cleaned() {
    let long = "x".repeat(500);
    let entries = vec![
        entry(
            1,
            "sshd-session",
            "Invalid user \u{1b}[31mevil\u{7} from 203.0.113.1 port 1",
        ),
        entry(
            2,
            "sshd-session",
            &format!("Invalid user {long} from 203.0.113.2 port 1"),
        ),
        entry(
            3,
            "sshd-session",
            "Invalid user a from b from 203.0.113.3 port 1",
        ),
    ];
    let s = summarize(&entries);
    let users: Vec<_> = s.ssh_failures.iter().map(|f| f.user.clone()).collect();
    assert!(
        users.iter().all(|u| !u.chars().any(char::is_control)),
        "{users:?}"
    );
    assert!(users.iter().all(|u| u.chars().count() <= 65), "{users:?}");
    // The address is always the last " from " part.
    assert!(
        s.ssh_failures
            .iter()
            .any(|f| f.user == "a from b" && f.address == "203.0.113.3")
    );
}

#[test]
fn sshd_config_with_include_match_and_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let etc = dir.path().join("etc");
    write(
        &etc.join("ssh/sshd_config"),
        "# comment\nInclude /ETC/ssh/sshd_config.d/*.conf\nPort 2222\nPasswordAuthentication yes\nMatch User backup\n  PermitRootLogin yes\n",
    );
    let include = etc.join("ssh/sshd_config.d");
    // Absolute include path of the fake tree.
    let main = std::fs::read_to_string(etc.join("ssh/sshd_config")).unwrap();
    write(
        &etc.join("ssh/sshd_config"),
        &main.replace("/ETC/ssh/sshd_config.d", include.to_str().unwrap()),
    );
    write(
        &include.join("10-hardening.conf"),
        "PasswordAuthentication no\nChallengeResponseAuthentication=no\n",
    );
    write(
        &include.join("20-later.conf"),
        "PasswordAuthentication yes\nX11Forwarding yes\n",
    );

    let settings = sshd_settings(&etc);
    let get = |n: &str| {
        settings
            .iter()
            .find(|s| s.name == n)
            .map(|s| (s.value.as_str(), s.explicit))
    };
    // First value wins: the include comes before the main file's own line.
    assert_eq!(get("PasswordAuthentication"), Some(("no", true)));
    assert_eq!(get("KbdInteractiveAuthentication"), Some(("no", true)));
    assert_eq!(get("X11Forwarding"), Some(("yes", true)));
    assert_eq!(get("Port"), Some(("2222", true)));
    // Inside `Match` → not global; the default applies.
    assert_eq!(get("PermitRootLogin"), Some(("prohibit-password", false)));
    assert_eq!(get("AllowUsers"), None);

    assert!(sshd_settings(&dir.path().join("missing")).is_empty());
}

#[test]
fn authorized_keys_only_types() {
    let text = "# comment\nssh-ed25519 AAAAC3Nz user@host\nfrom=\"10.0.0.1\",no-pty ssh-rsa AAAAB3 other@host\n\necdsa-sha2-nistp256 AAAAE2 x\ngarbage\n";
    assert_eq!(
        authorized_key_types(text),
        vec!["ssh-ed25519", "ssh-rsa", "ecdsa-sha2-nistp256"]
    );
}

#[test]
fn proc_net_listening_sockets() {
    let tcp = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 00000000:0016 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 1111 1\n   1: 0100007F:0277 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 2222 1\n   2: 1401A8C0:0016 0B01A8C0:C350 01 00000000:00000000 00:00000000 00000000     0        0 3333 1\n";
    let parsed = parse_proc_net(tcp, "tcp", false);
    let simple: Vec<_> = parsed
        .iter()
        .map(|(ip, port, inode)| (ip.to_string(), *port, *inode))
        .collect();
    assert_eq!(
        simple,
        vec![
            ("0.0.0.0".to_string(), 22, 1111),
            ("127.0.0.1".to_string(), 631, 2222)
        ]
    );

    let udp6 = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode ref pointer drops\n  0: 00000000000000000000000000000000:14E9 00000000000000000000000000000000:0000 07 00000000:00000000 00:00000000 00000000   1000        0 4444 2 0 0\n";
    let parsed = parse_proc_net(udp6, "udp", true);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].0.to_string(), "::");
    assert_eq!(parsed[0].1, 5353);
    assert!(parse_proc_net("garbage\n1 2 3\n", "tcp", false).is_empty());
}

#[test]
fn secure_boot_states() {
    let dir = tempfile::tempdir().unwrap();
    let sys = dir.path().join("sys");
    assert_eq!(secure_boot(&sys), SecureBoot::Legacy);
    let vars = sys.join("firmware/efi/efivars");
    std::fs::create_dir_all(&vars).unwrap();
    assert_eq!(secure_boot(&sys), SecureBoot::Unknown);
    let guid = "8be4df61-93ca-11d2-aa0d-00e098032b8c";
    std::fs::write(vars.join(format!("SecureBoot-{guid}")), [6, 0, 0, 0, 0]).unwrap();
    assert_eq!(secure_boot(&sys), SecureBoot::Disabled);
    std::fs::write(vars.join(format!("SetupMode-{guid}")), [6, 0, 0, 0, 1]).unwrap();
    assert_eq!(secure_boot(&sys), SecureBoot::SetupMode);
    std::fs::write(vars.join(format!("SecureBoot-{guid}")), [6, 0, 0, 0, 1]).unwrap();
    assert_eq!(secure_boot(&sys), SecureBoot::Enabled);
}

#[test]
fn encryption_follows_device_mapper_to_luks() {
    let dir = tempfile::tempdir().unwrap();
    let r = roots(dir.path());
    // / on LVM on LUKS, /home on a plain partition, swap on a plain partition and zram.
    write(
        &r.proc.join("self/mountinfo"),
        "22 1 0:25 / / rw - btrfs /dev/mapper/vg-root rw\n30 22 259:3 / /home rw - ext4 /dev/nvme0n1p3 rw\n",
    );
    write(
        &r.proc.join("swaps"),
        "Filename\tType\tSize\tUsed\tPriority\n/dev/nvme0n1p4 partition 100 0 -2\n/dev/zram0 partition 100 0 100\n",
    );
    let block = r.sys.join("class/block");
    write(&block.join("dm-1/dm/uuid"), "LVM-abc\n");
    link(&block.join("dm-0"), &block.join("dm-1/slaves/dm-0"));
    write(&block.join("dm-0/dm/uuid"), "CRYPT-LUKS2-xyz\n");
    std::fs::create_dir_all(block.join("nvme0n1p3")).unwrap();
    std::fs::create_dir_all(block.join("nvme0n1p4")).unwrap();
    link(&r.dev.join("dm-1"), &r.dev.join("mapper/vg-root"));
    std::fs::write(r.dev.join("dm-1"), "").unwrap();

    let (mounts, swap) = encryption(&r);
    let state: Vec<_> = mounts
        .iter()
        .map(|m| (m.mount.as_str(), m.encrypted))
        .collect();
    assert_eq!(state, vec![("/", Some(true)), ("/home", Some(false))]);
    assert_eq!(swap, vec!["/dev/nvme0n1p4"]);
}

#[test]
fn accounts_with_login_shell_and_admin_flag() {
    let passwd = "root:x:0:0::/root:/usr/bin/bash\nbin:x:1:1::/:/usr/bin/nologin\ndemo:x:1000:1000::/home/demo:/usr/bin/fish\ngast:x:1001:1001::/home/gast:/bin/bash\nsvc:x:1002:1002::/:/usr/bin/false\nnobody:x:65534:65534::/:/usr/bin/nologin\nbroken\n";
    let group = "wheel:x:998:demo\nusers:x:984:gast\n";
    let accounts: Vec<_> = accounts_from(passwd, group)
        .into_iter()
        .map(|a| (a.name, a.uid, a.admin))
        .collect();
    assert_eq!(
        accounts,
        vec![
            ("root".into(), 0, true),
            ("demo".into(), 1000, true),
            ("gast".into(), 1001, false)
        ]
    );
}

#[test]
fn full_report_from_fake_roots_without_root_access() {
    let dir = tempfile::tempdir().unwrap();
    let r = roots(dir.path());
    write(&r.proc.join("sys/kernel/hostname"), "testhost\n");
    write(&r.proc.join("sys/kernel/kptr_restrict"), "0\n");
    write(&r.proc.join("sys/kernel/dmesg_restrict"), "1\n");
    write(
        &r.proc.join("net/tcp"),
        "  sl  local_address rem_address   st\n   0: 00000000:0016 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 1111 1\n",
    );
    write(
        &r.sys.join("devices/system/cpu/vulnerabilities/meltdown"),
        "Not affected\n",
    );
    write(
        &r.sys.join("devices/system/cpu/vulnerabilities/gds"),
        "Vulnerable: No microcode\n",
    );
    write(
        &r.sys.join("kernel/security/lsm"),
        "capability,landlock,yama\n",
    );
    write(
        &r.etc.join("passwd"),
        "demo:x:1000:1000::/home/demo:/bin/bash\n",
    );
    write(&r.etc.join("group"), "wheel:x:998:demo\n");
    write(
        &r.etc.join("ssh/sshd_config"),
        "PasswordAuthentication no\n",
    );
    write(
        &dir.path().join("home/.ssh/authorized_keys"),
        "ssh-ed25519 AAAA secret-comment@host\n",
    );

    let journal = JournalCoverage {
        access: JournalAccess::Full,
        oldest_entry: Some(100),
        truncated: false,
    };
    let summary = summarize(&[entry(
        5,
        "sshd",
        "Invalid user admin from 203.0.113.5 port 1",
    )]);
    let report = collect_with(
        &r,
        0,
        1000,
        journal,
        &summary,
        Vec::new(),
        (true, true, true),
    );

    assert_eq!(report.host.as_deref(), Some("testhost"));
    assert_eq!(report.ssh.failures.len(), 1);
    assert_eq!(report.ssh.authorized_keys, vec!["ssh-ed25519"]);
    assert!(
        report
            .ssh
            .settings
            .iter()
            .any(|s| s.name == "PasswordAuthentication" && s.value == "no")
    );
    assert_eq!(report.listening.len(), 1);
    assert_eq!(report.listening[0].exposure, Exposure::All);
    assert_eq!(report.listening[0].service.as_deref(), Some("SSH"));
    assert_eq!(report.hardening.secure_boot, SecureBoot::Legacy);
    assert_eq!(report.hardening.vulnerabilities[0].name, "gds");
    assert!(report.hardening.vulnerabilities[0].vulnerable);
    let kptr = report
        .hardening
        .kernel
        .iter()
        .find(|k| k.name == "kernel.kptr_restrict")
        .unwrap();
    assert!(!kptr.ok);
    assert_eq!(report.hardening.lsm, vec!["capability", "landlock", "yama"]);
    assert_eq!(report.accounts.len(), 1);
    // Key comments (often e-mail addresses) never reach the report.
    assert!(
        !serde_json::to_string(&report)
            .unwrap()
            .contains("secret-comment")
    );
}

#[test]
fn missing_sources_give_an_empty_report() {
    let dir = tempfile::tempdir().unwrap();
    let r = roots(&dir.path().join("nothing"));
    let journal = JournalCoverage {
        access: JournalAccess::Unavailable,
        oldest_entry: None,
        truncated: false,
    };
    let report = collect_with(
        &r,
        0,
        1,
        journal,
        &summarize(&[]),
        Vec::new(),
        (false, false, false),
    );
    assert!(report.host.is_none());
    assert!(report.ssh.settings.is_empty());
    assert!(report.listening.is_empty());
    assert!(report.accounts.is_empty());
    assert!(report.hardening.encryption.is_empty());
}
