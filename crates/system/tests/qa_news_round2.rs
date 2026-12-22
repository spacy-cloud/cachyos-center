//! QA (PR #4, Nachprüfung): legitimate feed shapes still pass after the stricter checks.

use cachyos_center_core::news::NewsSource;
use cachyos_center_system::news::parse_rss;

const ITEM: &str = "<item><title>A</title><link>https://archlinux.org/news/a/</link><pubDate>Tue, 22 Sep 2026 09:09:27 +0000</pubDate></item>";

#[test]
fn legitimate_shapes_pass() {
    for xml in [
        format!(r#"<?xml version="1.0"?><rss version="2.0"><channel>{ITEM}</channel></rss>"#),
        format!(r#"<?xml version="1.0"?><rss version="2.0"><channel>{ITEM}</channel></rss><!-- generated -->"#),
        format!("<rss version=\"2.0\">\n<channel>\n{ITEM}\n</channel>\n</rss>\n\n"),
        format!(r#"<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom" xmlns:dc="http://purl.org/dc/elements/1.1/"><channel><atom:link href="https://archlinux.org/feeds/news/" rel="self"/>{}</channel></rss>"#,
            ITEM.replace("</pubDate>", "</pubDate><dc:creator>x</dc:creator><guid isPermaLink=\"false\">g</guid><description>&lt;p&gt;x&lt;/p&gt;</description>")),
        format!(r#"<rss version="2.0"><channel>{ITEM}<item><title>http only</title><link>http://x.example/</link><pubDate>Tue, 22 Sep 2026 09:09:27 +0000</pubDate></item></channel></rss>"#),
    ] {
        let items = parse_rss(&xml, NewsSource::ArchLinux).unwrap_or_else(|e| panic!("{e}: {xml}"));
        assert_eq!(items.len(), 1, "{xml}");
    }
    let empty = r#"<rss version="2.0"><channel><title>x</title></channel></rss>"#;
    assert!(parse_rss(empty, NewsSource::CachyOs).unwrap().is_empty());
}

#[test]
fn feed_cut_after_complete_items_is_rejected() {
    let xml = format!(r#"<rss version="2.0"><channel>{ITEM}"#);
    assert!(parse_rss(&xml, NewsSource::ArchLinux).is_err());
}
