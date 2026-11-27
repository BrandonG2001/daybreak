//! Keeps the last good weather, news and market data on disk, so the window
//! still has something to show when the network is down.
//!
//! After every load, [`ReportCache::sync`] does two things:
//!
//! 1. Each section that loaded is saved, replacing its older copy.
//! 2. Each section that failed gets its saved copy instead (if there is one
//!    for the same settings), and is listed in [`MorningReport::saved`] so the
//!    window and the voice can say the data is not live.
//!
//! The quote and the word of the day are not saved: both already have
//! offline fallbacks built in.
//!
//! The file is JSON in the platform cache directory (see
//! [`ReportCache::default_path`]). It is best-effort: a missing or unreadable
//! file is treated as empty, and it is written atomically so a crash
//! mid-write cannot leave half a file behind.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::news::News;
use crate::report::{MorningReport, ReportOptions, Section};
use crate::stocks::IndexQuote;
use crate::weather::Weather;

/// File name of the cache inside the app's cache directory.
const CACHE_FILE: &str = "last-report.json";

/// One saved section: its data, when it was fetched, and what it was fetched for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Saved<T> {
    /// The setting the data depends on (the `--city` for weather, the feed
    /// URL for news), so a copy is never shown for different settings.
    key: Option<String>,
    /// When the data was fetched.
    saved_at: DateTime<Local>,
    /// The data itself.
    value: T,
}

/// The last good copy of each network section.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportCache {
    weather: Option<Saved<Weather>>,
    news: Option<Saved<News>>,
    /// One entry per index that has ever loaded (the key is unused here; each
    /// quote carries its own index).
    markets: Vec<Saved<IndexQuote>>,
}

impl ReportCache {
    /// Where the cache lives: `<cache dir>/daybreak/last-report.json`.
    ///
    /// The cache dir is `%LOCALAPPDATA%` on Windows, `$XDG_CACHE_HOME` or
    /// `~/.cache` on Linux, and `~/Library/Caches` on macOS.
    ///
    /// # Arguments
    ///
    /// None.
    ///
    /// # Returns
    ///
    /// The path, or `None` if the platform has no cache directory.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn default_path() -> Option<PathBuf> {
        dirs::cache_dir().map(|dir| dir.join("daybreak").join(CACHE_FILE))
    }

    /// Reads the cache, treating a missing or unreadable file as empty.
    ///
    /// # Arguments
    ///
    /// * `path` - The cache file.
    ///
    /// # Returns
    ///
    /// The saved sections, or an empty cache.
    ///
    /// # Errors
    ///
    /// None; problems mean "nothing saved yet".
    pub fn load(path: &Path) -> Self {
        fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Writes the cache atomically (to a temporary file, then renamed over the old one).
    ///
    /// # Arguments
    ///
    /// * `path` - The cache file; its directory is created if needed.
    ///
    /// # Returns
    ///
    /// `Ok(())` once the file is in place.
    ///
    /// # Errors
    ///
    /// Any I/O error creating the directory, writing, or renaming.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let temporary = path.with_extension("json.tmp");
        fs::write(&temporary, serde_json::to_vec(self)?)?;
        fs::rename(&temporary, path)
    }

    /// Saves the sections that loaded and fills in the ones that failed.
    ///
    /// # Arguments
    ///
    /// * `self` - The cache to update.
    /// * `report` - The freshly gathered report; failed sections are replaced
    ///   by matching saved copies and recorded in [`MorningReport::saved`].
    /// * `options` - The settings the report was gathered with.
    ///
    /// # Returns
    ///
    /// Nothing; both arguments are updated in place.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn refresh(&mut self, report: &mut MorningReport, options: &ReportOptions) {
        let fetched_at = report.generated_at;

        if let Some(saved_at) = keep_or_restore(
            &mut self.weather,
            &mut report.weather,
            options.city.as_deref(),
            fetched_at,
        ) {
            report.saved.push((Section::Weather, saved_at));
        }

        if let Some(saved_at) = keep_or_restore(
            &mut self.news,
            &mut report.news,
            Some(&options.news_feed),
            fetched_at,
        ) {
            if let Ok(news) = &mut report.news {
                news.headlines.truncate(options.headline_count);
            }
            report.saved.push((Section::News, saved_at));
        }

        // Markets: each index is saved or restored on its own; the note shows
        // the oldest copy in use.
        let mut oldest_restored: Option<DateTime<Local>> = None;
        for (index, result) in &mut report.markets {
            let position = self
                .markets
                .iter()
                .position(|saved| saved.value.index == *index);
            match (result.as_ref(), position) {
                (Ok(quote), Some(position)) => {
                    self.markets[position] = saved_now(quote.clone(), None, fetched_at);
                }
                (Ok(quote), None) => self
                    .markets
                    .push(saved_now(quote.clone(), None, fetched_at)),
                (Err(_), Some(position)) => {
                    let saved = &self.markets[position];
                    *result = Ok(saved.value.clone());
                    oldest_restored = Some(
                        oldest_restored.map_or(saved.saved_at, |oldest| oldest.min(saved.saved_at)),
                    );
                }
                (Err(_), None) => {}
            }
        }
        if let Some(saved_at) = oldest_restored {
            report.saved.push((Section::Markets, saved_at));
        }
    }

    /// Loads the cache at `path`, [`refresh`](Self::refresh)es it with `report`, and saves it.
    ///
    /// # Arguments
    ///
    /// * `path` - The cache file.
    /// * `report` - The freshly gathered report (updated in place).
    /// * `options` - The settings the report was gathered with.
    ///
    /// # Returns
    ///
    /// `Ok(())` once the updated cache is written.
    ///
    /// # Errors
    ///
    /// Any I/O error from [`Self::save`]. The report is filled in either way.
    pub fn sync(
        path: &Path,
        report: &mut MorningReport,
        options: &ReportOptions,
    ) -> io::Result<()> {
        let mut cache = Self::load(path);
        cache.refresh(report, options);
        cache.save(path)
    }
}

/// Wraps freshly fetched data for saving.
///
/// # Arguments
///
/// * `value` - The data.
/// * `key` - The setting it depends on.
/// * `fetched_at` - When it was fetched.
///
/// # Returns
///
/// The [`Saved`] entry.
///
/// # Errors
///
/// None; this function cannot fail.
fn saved_now<T>(value: T, key: Option<&str>, fetched_at: DateTime<Local>) -> Saved<T> {
    Saved {
        key: key.map(str::to_string),
        saved_at: fetched_at,
        value,
    }
}

/// Saves `live` if it loaded; otherwise replaces it with a matching saved copy.
///
/// # Arguments
///
/// * `slot` - The saved copy for this section, if any.
/// * `live` - The section as just fetched.
/// * `key` - The setting the section depends on; a saved copy is used only
///   if it was fetched with the same one.
/// * `fetched_at` - When `live` was fetched.
///
/// # Returns
///
/// When the restored copy was saved, if `live` was replaced; `None` otherwise.
///
/// # Errors
///
/// None; this function cannot fail.
fn keep_or_restore<T: Clone>(
    slot: &mut Option<Saved<T>>,
    live: &mut Result<T>,
    key: Option<&str>,
    fetched_at: DateTime<Local>,
) -> Option<DateTime<Local>> {
    match live {
        Ok(value) => {
            *slot = Some(saved_now(value.clone(), key, fetched_at));
            None
        }
        Err(_) => {
            let saved = slot.as_ref().filter(|saved| saved.key.as_deref() == key)?;
            *live = Ok(saved.value.clone());
            Some(saved.saved_at)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    use chrono::TimeDelta;
    use httpmock::MockServer;

    use crate::http::mock_client;
    use crate::stocks::INDICES;
    use crate::test_support::{mock_all_services, morning, options_for};

    /// A report with every section live, the options it was gathered with,
    /// and the server, which stays up so later requests reach the same URLs.
    fn live_report() -> (MockServer, MorningReport, ReportOptions) {
        let server = MockServer::start();
        mock_all_services(&server, Duration::ZERO);
        let options = options_for(&server);
        let report = MorningReport::gather(&mock_client(&server.base_url()), &options, morning());
        (server, report, options)
    }

    /// Makes every request to `server` fail, then gathers a report one hour after `morning()`.
    ///
    /// Reusing the live server (rather than starting another) keeps every URL
    /// identical, and avoids a stopped server's port being picked up by a
    /// test running alongside, which could then answer the request.
    fn offline_report(server: &MockServer, options: &ReportOptions) -> MorningReport {
        server.reset();
        server.mock(|_when, then| {
            then.status(500);
        });
        let now = morning() + TimeDelta::hours(1);
        MorningReport::gather(&mock_client(&server.base_url()), options, now)
    }

    /// Verifies a later outage shows the saved weather, news and markets, marked as saved.
    #[test]
    fn outage_restores_saved_sections() {
        let (server, mut live, options) = live_report();
        let mut cache = ReportCache::default();
        cache.refresh(&mut live, &options);
        assert!(live.saved.is_empty(), "live data is never marked as saved");

        let mut offline = offline_report(&server, &options);
        cache.refresh(&mut offline, &options);

        assert_eq!(offline.weather.as_ref().ok(), live.weather.as_ref().ok());
        assert_eq!(offline.news.as_ref().ok(), live.news.as_ref().ok());
        assert!(offline.markets.iter().all(|(_, result)| result.is_ok()));
        for section in [Section::Weather, Section::News, Section::Markets] {
            assert_eq!(offline.saved_at(section), Some(morning()), "{section:?}");
        }
        assert!(
            offline
                .speech_for(Section::Weather)
                .starts_with("I'm offline, so this was saved at 8:00 AM.")
        );
    }

    /// Verifies saved weather is not shown for a different city, nor news for a different feed.
    #[test]
    fn saved_copies_follow_settings() {
        let (server, mut live, options) = live_report();
        let mut cache = ReportCache::default();
        cache.refresh(&mut live, &options);
        let other = ReportOptions {
            city: Some("Chicago".into()),
            news_feed: server.url("/other-feed"),
            ..options
        };

        let mut offline = offline_report(&server, &other);
        cache.refresh(&mut offline, &other);

        assert!(offline.weather.is_err());
        assert!(offline.news.is_err());
        assert_eq!(offline.saved_at(Section::Weather), None);
        // Market data does not depend on settings, so it is still restored.
        assert!(offline.saved_at(Section::Markets).is_some());
    }

    /// Verifies nothing is restored when nothing was ever saved.
    #[test]
    fn empty_cache_restores_nothing() {
        let (server, _, options) = live_report();
        let mut offline = offline_report(&server, &options);

        ReportCache::default().refresh(&mut offline, &options);

        assert!(offline.weather.is_err() && offline.news.is_err());
        assert!(offline.markets.iter().all(|(_, result)| result.is_err()));
        assert!(offline.saved.is_empty());
    }

    /// Verifies the cache survives a save and load, and a bad file reads as empty.
    #[test]
    fn save_and_load_round_trip() {
        let dir = std::env::temp_dir().join(format!("daybreak-cache-test-{}", std::process::id()));
        let path = dir.join("nested").join(CACHE_FILE);
        let (_server, mut live, options) = live_report();
        let mut cache = ReportCache::default();
        cache.refresh(&mut live, &options);

        cache.save(&path).expect("cache saves");
        let loaded = ReportCache::load(&path);
        fs::write(&path, b"not json").expect("overwrite");
        let corrupt = ReportCache::load(&path);
        let _ = fs::remove_dir_all(&dir);

        assert_eq!(loaded, cache);
        assert_eq!(loaded.markets.len(), INDICES.len());
        assert_eq!(corrupt, ReportCache::default());
        assert_eq!(
            ReportCache::load(&dir.join("missing.json")),
            ReportCache::default()
        );
    }
}
