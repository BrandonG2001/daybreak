//! News headlines section.
//!
//! Headlines are read from an RSS 2.0 feed, which is free and needs no API
//! key. The default is Google News "Top stories" for the US, which aggregates
//! many outlets and tags every item with its source (Reuters, AP, etc.).
//!
//! Any RSS 2.0 feed works with `--news-feed`, for example:
//!
//! * NPR:  `https://feeds.npr.org/1001/rss.xml`
//! * BBC:  `https://feeds.bbci.co.uk/news/rss.xml`
//!
//! (Atom feeds are not supported.)

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

use crate::error::{ReportError, Result};
use crate::http::WebClient;

/// Default feed: Google News top stories (US, English).
pub const DEFAULT_FEED_URL: &str = "https://news.google.com/rss?hl=en-US&gl=US&ceid=US:en";

/// Default number of headlines to show.
pub const DEFAULT_HEADLINE_COUNT: usize = 4;

/// Largest number of headlines allowed (keeps the spoken report a sensible length).
pub const MAX_HEADLINE_COUNT: usize = 10;

/// One news headline.
// Serialize/Deserialize let the last good copy be saved to disk (see `crate::cache`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Headline {
    /// The headline text, with any trailing " - Source" suffix removed.
    pub title: String,
    /// Publication or outlet, e.g. "Reuters", if known.
    pub source: Option<String>,
    /// Link to the full article, if the feed provided one.
    pub link: Option<String>,
    /// When the story was published, in local time, if the feed provided it.
    pub published: Option<DateTime<Local>>,
}

/// A set of headlines from one feed.
// Serialize/Deserialize let the last good copy be saved to disk (see `crate::cache`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct News {
    /// The feed's own name, e.g. "Top stories - Google News".
    pub feed_title: String,
    /// The headlines, in the order the feed lists them (usually most important first).
    pub headlines: Vec<Headline>,
}

impl News {
    /// Builds the sentences the text-to-speech engine reads for this section.
    ///
    /// # Arguments
    ///
    /// * `self` - The headlines.
    ///
    /// # Returns
    ///
    /// Text such as `"Here are today's top headlines. From Reuters: ... "`.
    /// Headlines without a known source are read without attribution.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn spoken(&self) -> String {
        let mut text = String::from("Here are today's top headlines.");
        for h in &self.headlines {
            // Make sure each headline ends with punctuation so the voice pauses.
            let title = h.title.trim_end_matches(['.', '!', '?']);
            let ending = if h.title.ends_with(['!', '?']) {
                &h.title[title.len()..]
            } else {
                "."
            };
            match &h.source {
                Some(source) => text.push_str(&format!(" From {source}: {title}{ending}")),
                None => text.push_str(&format!(" {title}{ending}")),
            }
        }
        text
    }
}

/// Fetches the latest headlines from an RSS feed.
///
/// # Arguments
///
/// * `client` - Shared HTTP client.
/// * `feed_url` - URL of an RSS 2.0 feed.
/// * `count` - How many headlines to return (clamped to 1..=[`MAX_HEADLINE_COUNT`]).
///
/// # Returns
///
/// A [`News`] with up to `count` headlines (fewer if the feed has fewer items).
///
/// # Errors
///
/// * [`ReportError::Http`] if the request fails or returns an error status.
/// * [`ReportError::UnexpectedResponse`] if the response isn't valid RSS, or
///   contains no items with a title.
pub fn fetch_headlines(client: &WebClient, feed_url: &str, count: usize) -> Result<News> {
    let body = client.get_bytes(feed_url, &[])?;
    parse_feed(&body, count)
}

/// Reads up to `count` headlines from the bytes of an RSS 2.0 feed.
///
/// # Arguments
///
/// * `body` - The raw feed (XML).
/// * `count` - How many headlines to return (clamped to 1..=[`MAX_HEADLINE_COUNT`]).
///
/// # Returns
///
/// A [`News`] with up to `count` headlines, skipping items without a title.
///
/// # Errors
///
/// [`ReportError::UnexpectedResponse`] if `body` isn't valid RSS, or contains
/// no items with a title.
///
/// # Examples
///
/// ```
/// let feed = br#"<rss version="2.0"><channel><title>Feed</title><link>l</link>
/// <description>d</description><item><title>Hello</title></item></channel></rss>"#;
/// let news = daybreak::news::parse_feed(feed, 3)?;
/// assert_eq!(news.headlines[0].title, "Hello");
/// # Ok::<(), daybreak::error::ReportError>(())
/// ```
pub fn parse_feed(body: &[u8], count: usize) -> Result<News> {
    let count = count.clamp(1, MAX_HEADLINE_COUNT);
    let channel = rss::Channel::read_from(body).map_err(|e| ReportError::UnexpectedResponse {
        service: "news feed",
        detail: format!("not a valid RSS feed ({e})"),
    })?;

    let headlines: Vec<Headline> = channel
        .items()
        .iter()
        .filter_map(parse_item)
        .take(count)
        .collect();

    if headlines.is_empty() {
        return Err(ReportError::UnexpectedResponse {
            service: "news feed",
            detail: "the feed contained no headlines".into(),
        });
    }

    Ok(News {
        feed_title: channel.title().trim().to_string(),
        headlines,
    })
}

/// Converts one RSS item into a [`Headline`].
///
/// # Arguments
///
/// * `item` - The RSS item.
///
/// # Returns
///
/// `Some(Headline)`, or `None` if the item has no (non-blank) title.
///
/// # Errors
///
/// None. Unparseable publication dates are treated as unknown.
fn parse_item(item: &rss::Item) -> Option<Headline> {
    let raw_title = item.title()?.trim();
    if raw_title.is_empty() {
        return None;
    }
    let source = item
        .source()
        .and_then(|s| s.title())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    Some(Headline {
        title: strip_source_suffix(raw_title, source.as_deref()).to_string(),
        source,
        link: item.link().map(str::to_string),
        published: item
            .pub_date()
            .and_then(|d| DateTime::parse_from_rfc2822(d).ok())
            .map(|d| d.with_timezone(&Local)),
    })
}

/// Removes a trailing `" - Source"` from a headline.
///
/// Aggregators like Google News append the outlet to every title
/// ("Big news - Reuters"). Since the source is shown separately, the suffix
/// is redundant.
///
/// # Arguments
///
/// * `title` - The raw headline.
/// * `source` - The outlet name, if known.
///
/// # Returns
///
/// The title without the suffix, or the title unchanged if there is no
/// matching suffix (or no known source).
///
/// # Errors
///
/// None; this function cannot fail.
fn strip_source_suffix<'a>(title: &'a str, source: Option<&str>) -> &'a str {
    source
        .and_then(|s| title.strip_suffix(s))
        .and_then(|rest| {
            rest.strip_suffix(" - ")
                .or_else(|| rest.strip_suffix(" | "))
        })
        .map(str::trim_end)
        .unwrap_or(title)
}

/// Describes how long ago something was published, e.g. `"3h ago"`.
///
/// # Arguments
///
/// * `published` - When the story was published.
/// * `now` - The current time.
///
/// # Returns
///
/// `"just now"` (under a minute, or a time in the future), `"12m ago"`,
/// `"3h ago"`, or `"2d ago"`.
///
/// # Errors
///
/// None; this function cannot fail.
pub fn age_label(published: DateTime<Local>, now: DateTime<Local>) -> String {
    let minutes = (now - published).num_minutes();
    match minutes {
        m if m < 1 => "just now".to_string(),
        m if m < 60 => format!("{m}m ago"),
        m if m < 60 * 24 => format!("{}h ago", m / 60),
        m => format!("{}d ago", m / (60 * 24)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use httpmock::Method::GET;
    use httpmock::MockServer;

    use crate::http::mock_client;

    /// Verifies " - Source" suffixes are removed only when they match the source.
    #[test]
    fn strips_source_suffix() {
        assert_eq!(
            strip_source_suffix("Big news - Reuters", Some("Reuters")),
            "Big news"
        );
        assert_eq!(
            strip_source_suffix("Big news | BBC", Some("BBC")),
            "Big news"
        );
        assert_eq!(
            strip_source_suffix("Big news - Reuters", Some("AP")),
            "Big news - Reuters"
        );
        assert_eq!(strip_source_suffix("Big news", None), "Big news");
    }

    /// Verifies relative-time labels at each unit boundary.
    #[test]
    fn age_labels() {
        let now = Local::now();
        assert_eq!(age_label(now + Duration::minutes(5), now), "just now");
        assert_eq!(age_label(now - Duration::minutes(12), now), "12m ago");
        assert_eq!(age_label(now - Duration::minutes(185), now), "3h ago");
        assert_eq!(age_label(now - Duration::hours(50), now), "2d ago");
    }

    /// Verifies a sample feed parses, the count is honored, and sources are split out.
    #[test]
    fn parses_feed_items() {
        let xml = r#"<?xml version="1.0"?><rss version="2.0"><channel><title>Test</title>
            <item><title>First story - Reuters</title><link>https://a</link>
                  <pubDate>Sun, 18 Oct 2026 08:44:26 GMT</pubDate>
                  <source url="https://reuters.com">Reuters</source></item>
            <item><title>   </title></item>
            <item><title>Second story</title></item>
            </channel></rss>"#;
        let channel = rss::Channel::read_from(xml.as_bytes()).unwrap();
        let headlines: Vec<_> = channel.items().iter().filter_map(parse_item).collect();
        assert_eq!(headlines.len(), 2, "blank titles are skipped");
        assert_eq!(headlines[0].title, "First story");
        assert_eq!(headlines[0].source.as_deref(), Some("Reuters"));
        assert!(headlines[0].published.is_some());
        assert_eq!(headlines[1].source, None);
    }

    /// Verifies the spoken text attributes sources and keeps punctuation tidy.
    #[test]
    fn spoken_text() {
        let news = News {
            feed_title: "Test".into(),
            headlines: vec![
                Headline {
                    title: "Rain expected".into(),
                    source: Some("AP".into()),
                    link: None,
                    published: None,
                },
                Headline {
                    title: "Is it Friday?".into(),
                    source: None,
                    link: None,
                    published: None,
                },
            ],
        };
        assert_eq!(
            news.spoken(),
            "Here are today's top headlines. From AP: Rain expected. Is it Friday?"
        );
    }

    /// Sample RSS feed with one titled item, one untitled item and one more titled item.
    const SAMPLE_FEED: &str = r#"<?xml version="1.0"?>
<rss version="2.0"><channel><title> Test Feed </title><link>https://example.com</link>
<description>d</description>
<item><title>Big news - Reuters</title><source url="https://reuters.com">Reuters</source>
<link>https://example.com/1</link><pubDate>Fri, 27 Nov 2026 08:00:00 GMT</pubDate></item>
<item><title> </title></item>
<item><title>Second story</title></item>
</channel></rss>"#;

    /// Verifies headlines are parsed, untitled items skipped and the count honored.
    #[test]
    fn fetch_headlines_from_feed() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/feed");
            then.status(200).body(SAMPLE_FEED);
        });
        let client = mock_client(&server.base_url());
        let feed_url = server.url("/feed");

        let news = fetch_headlines(&client, &feed_url, 5).expect("parsed");

        assert_eq!(news.feed_title, "Test Feed");
        let titles: Vec<_> = news.headlines.iter().map(|h| h.title.as_str()).collect();
        assert_eq!(titles, ["Big news", "Second story"]);
        assert_eq!(news.headlines[0].source.as_deref(), Some("Reuters"));
        assert!(news.headlines[0].published.is_some());

        let one = fetch_headlines(&client, &feed_url, 1).expect("parsed");
        assert_eq!(one.headlines.len(), 1);
    }

    /// Verifies a non-RSS body is reported as an unexpected response.
    #[test]
    fn fetch_headlines_rejects_non_rss() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/feed");
            then.status(200).body("<html>not a feed</html>");
        });
        let client = mock_client(&server.base_url());

        let err = fetch_headlines(&client, &server.url("/feed"), 3).expect_err("not RSS");

        assert!(matches!(err, ReportError::UnexpectedResponse { .. }));
    }
}
