//! QA tests (independent review of PR #2): the same case table as the
//! frontend mirror (`src/lib/link-cases.qa.json`).

use super::validate_url;

#[derive(serde::Deserialize)]
struct LinkCase {
    url: String,
    expect: String,
    note: String,
}

fn cases() -> Vec<LinkCase> {
    serde_json::from_str(include_str!("../../src/lib/link-cases.qa.json")).unwrap()
}

#[test]
fn shared_link_cases() {
    let mut failures = Vec::new();
    for c in cases() {
        let allowed = validate_url(&c.url).is_ok();
        let want = c.expect == "allow";
        if allowed != want {
            failures.push(format!(
                "{} ({}): allowed={allowed}",
                c.note,
                c.url.escape_debug()
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} cases wrong:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
