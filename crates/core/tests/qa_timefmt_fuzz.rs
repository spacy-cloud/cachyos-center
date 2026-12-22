//! QA (PR #4): the time parsers must not panic on any input.
//! Deterministic fuzzing (xorshift), so a failure is reproducible.

use cachyos_center_core::timefmt::{parse_pacman, parse_rfc2822};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const ALPHABET: &[char] = &[
    '0', '1', '2', '5', '9', '+', '-', ':', ' ', ',', 'T', 'Z', 'G', 'M', 'é', '€', 'ß', '𝟙', '١',
    '\u{0}', '\u{200b}', '\u{a0}', 'a', 'S', 'e', 'p',
];

const TEMPLATES: &[&str] = &[
    "Tue, 22 Sep 2026 09:09:27 +0000",
    "Sun, 09 Aug 2026 17:46:32 GMT",
    "22 Sep 26 09:09 -05:30",
    "2026-09-30T18:24:13+0200",
    "2026-09-30T18:24:13+02:00",
];

fn check(input: &str) {
    let owned = input.to_string();
    let r = std::panic::catch_unwind(|| {
        let _ = parse_rfc2822(&owned);
        let _ = parse_pacman(&owned);
    });
    assert!(r.is_ok(), "panic on input {input:?}");
}

#[test]
fn random_strings_never_panic() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..200_000 {
        let len = rng.below(40);
        let s: String = (0..len)
            .map(|_| ALPHABET[rng.below(ALPHABET.len())])
            .collect();
        check(&s);
    }
}

#[test]
fn mutated_valid_dates_never_panic() {
    let mut rng = Rng(0x0123_4567_89ab_cdef);
    for _ in 0..200_000 {
        let mut chars: Vec<char> = TEMPLATES[rng.below(TEMPLATES.len())].chars().collect();
        for _ in 0..=rng.below(4) {
            let c = ALPHABET[rng.below(ALPHABET.len())];
            match rng.below(3) {
                0 if !chars.is_empty() => {
                    let i = rng.below(chars.len());
                    chars[i] = c;
                }
                1 => {
                    let i = rng.below(chars.len() + 1);
                    chars.insert(i, c);
                }
                _ if !chars.is_empty() => {
                    let i = rng.below(chars.len());
                    chars.remove(i);
                }
                _ => {}
            }
        }
        check(&chars.into_iter().collect::<String>());
    }
}

#[test]
fn boundary_values_never_panic() {
    for s in [
        "",
        "+",
        "-",
        ",",
        "Tue,",
        "99999999999999999999 Sep 2026 09:09:27 +0000",
        "22 Sep 99999999999999999999 09:09:27 +0000",
        "22 Sep 2026 99999999999999999999:00 +0000",
        "22 Sep 2026 09:09:27 +9999",
        "22 Sep 2026 09:09:27 -9999",
        "22 Sep 2026 09:09:27 +",
        "22 Sep 2026 09:09:27 +é",
        "22 Sep 2026 09:09:27 +ééé",
        "22 Sep 2026 09:09:27 +1:é",
        "31 Feb 2026 09:09:27 +0000",
        "01 Jan 0 00:00:00 +0000",
        "2026-09-30T18:24:13+é",
        "2026-09-30T18:24:13é0200",
        "éééééééééééééééééééééééé",
        "2026-09-30Té8:24:13+0200",
        "9999-12-31T23:59:60-9999",
    ] {
        check(s);
    }
}
