//! QA (PR #4, Nachprüfung): whole-text IPv6 scan, false positives in typical
//! diagnostic texts and runtime on hostile input.

use std::time::{Duration, Instant};

use cachyos_center_core::sanitize::{SanitizeContext, sanitize};

fn s(input: &str) -> String {
    sanitize(input, &SanitizeContext::default())
}

#[test]
fn typical_diagnostic_texts_stay_unchanged() {
    for input in [
        "[2026-12-03T20:52:37+0100] [ALPM] upgraded mesa (1:25.2.4-1 -> 1:25.3.0-1)",
        "[2026-12-03T20:52:37+0100] [PACMAN] Running 'pacman -Syu'",
        "Dec 03 20:52:37 kernel: usb 1-1: new device",
        "2026-12-03T20:52:37.123456+01:00 started",
        "thread 'main' panicked at src/lib.rs:12:34:",
        "error[E0308]: mismatched types\n --> src/main.rs:10:5",
        "<T>::default",
        "Self::a",
        "a::b::c",
        "called `Option::unwrap()` on a `None` value",
        "at ::std::rt::lang_start",
        "SHA256:Abc123+def",
        "sha256sum: 3f786850e387550fdab836ed7e6dc881de23001b",
        "12:34:56:78",
        "0:00:01.5",
        "16:9",
        "linux 6.12.1.arch1-1",
        "epoch 2:1.0-1 vs 10:1.0-1",
        "v1.2.3::beta",
        "de:ad:be:ef:ca:fe:ba:be:00:11:22:33:44:55:66:77",
        "x :: y",
    ] {
        assert_eq!(s(input), input);
    }
    assert_eq!(s("aa:bb:cc:dd:ee:ff"), "<mac>");
}

#[test]
fn several_addresses_and_suffixes() {
    assert_eq!(s("2001:db8::1 ::1 fe80::a"), "<ip> <ip> <ip>");
    assert_eq!(s("[2001:db8::1]:443"), "[<ip>]:443");
    assert_eq!(s("2001:db8::1/64,"), "<ip>,");
    assert_eq!(s("addr:2001:db8::1"), "addr:<ip>");
    assert_eq!(s("fe80::1%25eth0]"), "<ip>]");
}

/// Hinweis: qualified Rust paths whose method name is a hex word are masked.
#[test]
#[ignore = "QA-Hinweis PR #4: `<T as Add>::add` wird zu `<T as Add><ip>`"]
fn qualified_rust_methods_with_hex_names_stay() {
    for input in [
        "<u32 as core::ops::Add>::add called",
        "<Foo as Bar>::bad(x)",
        "Type::<T>::bed",
    ] {
        assert_eq!(s(input), input);
    }
}

/// Hinweis: addresses glued to letters or followed by `.digit` are not or only partly masked.
#[test]
#[ignore = "QA-Hinweis PR #4: angeklebte Adressen werden nicht oder nur teilweise maskiert"]
fn glued_addresses_are_masked() {
    for input in ["x2001:db8::1", "2001:db8::1x", "2001:db8::1.5"] {
        let out = s(input);
        assert!(!out.contains("db8"), "{input:?} -> {out:?}");
        assert!(!out.contains("2001"), "{input:?} -> {out:?}");
    }
}

/// Befund: long runs of `:`/`.` are scanned in quadratic time (O(n) before ebb178e).
#[test]
#[ignore = "QA-Befund PR #4: quadratische Laufzeit bei langen Doppelpunkt-Folgen"]
fn long_colon_runs_are_linear() {
    let input = format!("a{}", ":".repeat(20_000));
    let started = Instant::now();
    let _ = s(&input);
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "{:?}",
        started.elapsed()
    );
}
