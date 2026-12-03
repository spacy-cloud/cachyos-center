//! QA (PR #4): IPv6 masking, leaks and false positives.

use cachyos_center_core::sanitize::{SanitizeContext, sanitize};

fn s(input: &str) -> String {
    sanitize(input, &SanitizeContext::default())
}

fn assert_masked(input: &str) {
    let out = s(input);
    for needle in ["2001", "db8", "fe80", "ffff"] {
        assert!(
            !out.to_ascii_lowercase().contains(needle),
            "{input:?} -> {out:?}"
        );
    }
}

#[test]
fn masks_common_forms() {
    for input in [
        "2001:db8::1",
        "2001:DB8::ABCD",
        "2001:0db8:0000:0000:0000:ff00:0042:8329",
        "::ffff:192.168.1.10",
        "::ffff:c0a8:010a",
        "64:ff9b::192.0.2.33",
        "[2001:db8::1]",
        "[2001:db8::1]:443,",
        "(2001:db8::1)",
        "\"2001:db8::1\"",
        "fe80::1%wlan0/64",
        "2001:db8::/32",
        "inet6 2001:db8:4b3f:1200:1c2e:3ff:fe4d:5e6f/64 scope global",
        "Failed to connect to 2001:db8::1 port 443 after 3 ms",
    ] {
        assert_masked(input);
    }
    assert_eq!(s("[fe80::1%wlan0]:443"), "[<ip>]:443");
}

#[test]
fn leaves_non_addresses_alone() {
    for input in [
        "12:34:56",
        "12:34:56.789",
        "std::io::Error",
        "Vec::<u8>::new",
        "core::fmt",
        "::std::io",
        "1:25.2.4-1",
        "sha256:0123456789abcdef",
        "2026-12-03T20:52:37+01:00",
        "C:\\Users",
    ] {
        assert_eq!(s(input), input);
    }
    assert_eq!(s("aa:bb:cc:dd:ee:ff"), "<mac>");
}

#[test]
#[ignore = "QA-Befund PR #4: IPv6 in URLs wird nicht maskiert"]
fn masks_ipv6_in_urls() {
    assert_masked("http://[2001:db8::1]:8080/path");
    assert_masked("https://[fe80::1%25eth0]/");
}

#[test]
#[ignore = "QA-Befund PR #4: IPv6 nach '=' oder mit Satzzeichen/Doppelpunkt am Ende wird nicht maskiert"]
fn masks_ipv6_with_prefix_or_suffix() {
    assert_masked("SRC=2001:db8::5 DST=2001:db8::6");
    assert_masked("from 2001:db8::1.");
    assert_masked("connect to 2001:db8::1: refused");
}

#[test]
#[ignore = "QA-Hinweis PR #4: Rust-Pfade aus Hex-Buchstaben werden als IPv6 maskiert"]
fn hex_like_rust_paths_are_not_addresses() {
    for input in ["abc::def", "dead::beef", "fd::be"] {
        assert_eq!(s(input), input);
    }
}

#[test]
fn sanitize_is_idempotent_and_never_panics_on_odd_tokens() {
    for input in [
        "[",
        "]",
        "[]",
        "[:]",
        "[::]",
        "::",
        ":::",
        "[::1",
        "::1]",
        "%",
        "::%",
        "::/",
        "::1%",
        "::1/",
        "[::1]:",
        "é::1",
        "::é",
        "[é]",
        "2001:db8::1%é",
        "\u{0}::1",
        "::1\u{200b}",
    ] {
        let once = s(input);
        assert_eq!(s(&once), once, "{input:?}");
    }
}
