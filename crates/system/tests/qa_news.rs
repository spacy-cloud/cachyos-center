//! QA (PR #4): the news gate must fail closed for feeds it cannot evaluate and
//! must let legitimate feeds through.

use cachyos_center_core::news::NewsSource;
use cachyos_center_system::news::parse_rss;

fn feed(items: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?><rss version="2.0"><channel><title>t</title>{items}</channel></rss>"#
    )
}

fn item(title: &str, link: &str, date: &str) -> String {
    format!("<item><title>{title}</title><link>{link}</link><pubDate>{date}</pubDate></item>")
}

const D1: &str = "Tue, 22 Sep 2026 09:09:27 +0000";
const D2: &str = "Mon, 21 Sep 2026 09:09:27 +0000";

// ---- legitimate feeds pass ----

#[test]
fn empty_feed_is_valid() {
    assert_eq!(
        parse_rss(&feed(""), NewsSource::ArchLinux).unwrap().len(),
        0
    );
}

#[test]
fn single_undated_item_among_dated_ones_is_tolerated() {
    let xml = feed(&format!(
        "{}{}<item><title>x</title><link>https://a.example/x</link></item>",
        item("A", "https://a.example/a", D1),
        item("B", "https://a.example/b", D2)
    ));
    assert_eq!(parse_rss(&xml, NewsSource::ArchLinux).unwrap().len(), 2);
}

#[test]
fn gmt_and_cdata_feed_parses() {
    let xml = feed(&item(
        "<![CDATA[CachyOS & co]]>",
        "https://cachyos.org/blog/x/",
        "Sun, 09 Aug 2026 17:46:32 GMT",
    ));
    let items = parse_rss(&xml, NewsSource::CachyOs).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "CachyOS & co");
}

// ---- states that cannot be evaluated must not look like "no news" ----

#[test]
fn feed_whose_dates_all_fail_is_rejected() {
    let xml = feed(&format!(
        "{}{}",
        item("A", "https://a.example/a", "2026-09-22T09:09:27Z"),
        item("B", "https://a.example/b", "Tue, 22 Sep 2026 09:09:27 +1é1")
    ));
    assert!(parse_rss(&xml, NewsSource::ArchLinux).is_err());
}

#[test]
fn feed_whose_items_all_lack_pubdate_is_rejected() {
    let xml = feed(
        "<item><title>A</title><link>https://a.example/a</link><dc:date>2026-09-22</dc:date></item>",
    );
    assert!(parse_rss(&xml, NewsSource::ArchLinux).is_err());
}

/// Befund: quick-xml reports no error for unclosed tags at EOF, so a feed cut off
/// inside the first (newest) item reads as "no news" (fail open).
#[test]
#[ignore = "QA-Befund PR #4: abgeschnittener Feed wirkt wie 'keine News'"]
fn truncated_feed_is_rejected() {
    let xml = format!(
        r#"<rss version="2.0"><channel><title>t</title><item><title>NEU</title><link>https://a.example/n</link><pubDate>{D1}</pubDate>"#
    );
    let parsed = parse_rss(&xml, NewsSource::ArchLinux);
    assert!(parsed.is_err(), "{parsed:?}");
}

/// Befund: dated items with relative links are all dropped and the feed reads as
/// "no news" (fail open), e.g. after a switch to relative links.
#[test]
#[ignore = "QA-Befund PR #4: Feed mit nur relativen Links wirkt wie 'keine News'"]
fn feed_whose_items_all_have_relative_links_is_rejected() {
    let xml = feed(&format!(
        "{}{}",
        item("A", "/news/a/", D1),
        item("B", "/news/b/", D2)
    ));
    assert!(parse_rss(&xml, NewsSource::ArchLinux).is_err());
}

/// Befund: same for http:// links.
#[test]
#[ignore = "QA-Befund PR #4: Feed mit nur http-Links wirkt wie 'keine News'"]
fn feed_whose_items_all_have_http_links_is_rejected() {
    let xml = feed(&item("A", "http://archlinux.org/news/a/", D1));
    assert!(parse_rss(&xml, NewsSource::ArchLinux).is_err());
}

/// Befund: same for items without title.
#[test]
#[ignore = "QA-Befund PR #4: Feed mit nur leeren Titeln wirkt wie 'keine News'"]
fn feed_whose_items_all_lack_titles_is_rejected() {
    let xml = feed(&item("", "https://archlinux.org/news/a/", D1));
    assert!(parse_rss(&xml, NewsSource::ArchLinux).is_err());
}

/// Hinweis: a new item with an unreadable date next to old readable ones is
/// dropped silently (by design per "einzelne Einträge ohne Datum", but the
/// newest news is exactly the one that matters).
#[test]
fn newest_item_with_unreadable_date_is_dropped_silently() {
    let xml = feed(&format!(
        "{}{}",
        item("NEU", "https://a.example/new", "2026-12-01T09:00:00Z"),
        item("alt", "https://a.example/old", D1)
    ));
    let items = parse_rss(&xml, NewsSource::ArchLinux).unwrap();
    assert!(items.iter().all(|i| i.title != "NEU"));
}
