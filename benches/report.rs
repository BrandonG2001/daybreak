//! Benchmarks for the CPU-side work of a report: parsing each service's
//! response and assembling the spoken text.
//!
//! Network time dwarfs all of this in the real app, so these exist to catch
//! regressions (an accidental quadratic loop, a parser swap) rather than to
//! chase nanoseconds. Run with `cargo bench`; Criterion compares each run with
//! the previous one and reports any significant change.
//!
//! The sample payloads mirror the real services' shapes, including the extra
//! fields Daybreak ignores, so the parsers do realistic skipping work.

use std::hint::black_box;

use chrono::{DateTime, Local, TimeZone};
use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use daybreak::date::DateInfo;
use daybreak::greeting::build_greeting;
use daybreak::news::{self, MAX_HEADLINE_COUNT};
use daybreak::quote::Quote;
use daybreak::report::{CLOSING_LINE, MorningReport, Section};
use daybreak::stocks::{self, INDICES};
use daybreak::weather::{self, Location, Units};
use daybreak::word;

/// Items in the sample feed; Google News top stories carries about this many.
const FEED_ITEMS: usize = 40;

/// An Open-Meteo forecast response, as returned for Daybreak's query.
const FORECAST_JSON: &str = r#"{
  "latitude": 30.27, "longitude": -97.74, "generationtime_ms": 0.05,
  "utc_offset_seconds": -21600, "timezone": "America/Chicago",
  "timezone_abbreviation": "GMT-6", "elevation": 149.0,
  "current_units": {"time": "iso8601", "interval": "seconds", "temperature_2m": "°F",
    "apparent_temperature": "°F", "relative_humidity_2m": "%", "weather_code": "wmo code",
    "wind_speed_10m": "mp/h"},
  "current": {"time": "2026-11-27T08:00", "interval": 900, "temperature_2m": 61.3,
    "apparent_temperature": 59.8, "relative_humidity_2m": 72, "weather_code": 2,
    "wind_speed_10m": 6.4},
  "daily_units": {"time": "iso8601", "temperature_2m_max": "°F",
    "temperature_2m_min": "°F", "precipitation_probability_max": "%"},
  "daily": {"time": ["2026-11-27"], "temperature_2m_max": [74.1],
    "temperature_2m_min": [55.0], "precipitation_probability_max": [20]}
}"#;

/// A Yahoo Finance chart response for `range=1d&interval=1d`.
const CHART_JSON: &str = r#"{"chart":{"result":[{"meta":{"currency":"USD","symbol":"^GSPC",
  "exchangeName":"SNP","fullExchangeName":"SNP","instrumentType":"INDEX",
  "firstTradeDate":-1325583000,"regularMarketTime":1795960800,"hasPrePostMarketData":false,
  "gmtoffset":-18000,"timezone":"EST","exchangeTimezoneName":"America/New_York",
  "regularMarketPrice":6812.25,"fiftyTwoWeekHigh":6901.0,"fiftyTwoWeekLow":5120.5,
  "regularMarketDayHigh":6830.1,"regularMarketDayLow":6790.4,"regularMarketVolume":2456789000,
  "longName":"S&P 500","shortName":"S&P 500","chartPreviousClose":6780.0,"priceHint":2,
  "currentTradingPeriod":{"pre":{"timezone":"EST","start":1795942800,"end":1795962600,
  "gmtoffset":-18000},"regular":{"timezone":"EST","start":1795962600,"end":1795986000,
  "gmtoffset":-18000},"post":{"timezone":"EST","start":1795986000,"end":1796000400,
  "gmtoffset":-18000}},"dataGranularity":"1d","range":"1d","validRanges":["1d","5d","1mo",
  "3mo","6mo","1y","2y","5y","10y","ytd","max"]},"timestamp":[1795962600],
  "indicators":{"quote":[{"open":[6785.2],"high":[6830.1],"low":[6790.4],
  "close":[6812.25],"volume":[2456789000]}],"adjclose":[{"adjclose":[6812.25]}]}}],
  "error":null}}"#;

/// Builds an RSS feed shaped like Google News: `FEED_ITEMS` items, each with a
/// " - Source" title suffix, a source tag, a link, a date and a description.
fn sample_feed() -> String {
    let items: String = (0..FEED_ITEMS)
        .map(|i| {
            format!(
                "<item><title>Headline number {i} about something important - Outlet {i}</title>\
                 <link>https://news.example.com/articles/{i}</link>\
                 <guid isPermaLink=\"false\">article-{i}</guid>\
                 <pubDate>Fri, 27 Nov 2026 0{hour}:15:00 GMT</pubDate>\
                 <description>&lt;a href=\"https://news.example.com/articles/{i}\"&gt;Headline \
                 number {i}&lt;/a&gt;&amp;nbsp;&amp;nbsp;&lt;font color=\"#6f6f6f\"&gt;Outlet \
                 {i}&lt;/font&gt;</description>\
                 <source url=\"https://outlet{i}.example.com\">Outlet {i}</source></item>",
                hour = i % 10
            )
        })
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><rss version=\"2.0\"><channel>\
         <title>Top stories - Google News</title><link>https://news.example.com</link>\
         <description>Google News</description><language>en-US</language>{items}\
         </channel></rss>"
    )
}

/// The fixed "now" every benchmark uses.
fn now() -> DateTime<Local> {
    Local
        .with_ymd_and_hms(2026, 11, 27, 8, 0, 0)
        .single()
        .expect("unambiguous local time")
}

/// Where the sample forecast is for.
fn austin() -> Location {
    Location {
        name: "Austin, Texas".into(),
        latitude: 30.27,
        longitude: -97.74,
    }
}

/// A complete report built from the sample payloads, with every section live.
fn sample_report(feed: &str) -> MorningReport {
    let now = now();
    let today = now.date_naive();
    MorningReport {
        generated_at: now,
        greeting: build_greeting(Some("Sam"), 8),
        date: DateInfo::from_datetime(&now),
        weather: weather::parse_forecast(FORECAST_JSON.as_bytes(), &austin(), Units::Imperial),
        news: news::parse_feed(feed.as_bytes(), MAX_HEADLINE_COUNT),
        quote: Quote {
            text: "The secret of getting ahead is getting started.".into(),
            author: "Mark Twain".into(),
            is_fallback: false,
        },
        word: word::word_of_the_day(today),
        markets: INDICES
            .iter()
            .map(|&index| (index, stocks::parse_chart(CHART_JSON.as_bytes(), index)))
            .collect(),
        saved: Vec::new(),
    }
}

/// Times each service's response parser.
fn parsing(c: &mut Criterion) {
    let feed = sample_feed();
    let location = austin();
    let mut group = c.benchmark_group("parse");

    // Throughput in bytes makes Criterion report MB/s alongside the time.
    group.throughput(Throughput::Bytes(feed.len() as u64));
    group.bench_function("rss_feed_40_items", |b| {
        b.iter(|| news::parse_feed(black_box(feed.as_bytes()), MAX_HEADLINE_COUNT))
    });

    group.throughput(Throughput::Bytes(FORECAST_JSON.len() as u64));
    group.bench_function("forecast_json", |b| {
        b.iter(|| {
            weather::parse_forecast(
                black_box(FORECAST_JSON.as_bytes()),
                &location,
                Units::Imperial,
            )
        })
    });

    group.throughput(Throughput::Bytes(CHART_JSON.len() as u64));
    group.bench_function("chart_json", |b| {
        b.iter(|| stocks::parse_chart(black_box(CHART_JSON.as_bytes()), INDICES[0]))
    });
    group.finish();
}

/// Times building every spoken line, as "Read aloud" does.
fn spoken_report(c: &mut Criterion) {
    let report = sample_report(&sample_feed());
    assert!(
        report.weather.is_ok() && report.news.is_ok(),
        "sample payloads must parse, or the benchmark times only error paths"
    );

    c.bench_function("report/spoken_lines", |b| {
        b.iter(|| {
            let report = black_box(&report);
            let mut lines: Vec<String> = Section::ALL
                .iter()
                .map(|&section| report.speech_for(section))
                .collect();
            lines.push(CLOSING_LINE.to_string());
            lines
        })
    });
}

criterion_group!(benches, parsing, spoken_report);
criterion_main!(benches);
