# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Changed

- All fetches go through `WebClient::get_bytes` / `get_json`; `Weather` stores
  its WMO `weather_code`, with `Weather::condition()` giving the description.
- Service URLs live in one `Endpoints` struct, passed with the shared HTTP client
  (`WebClient`), so the fetch code can be pointed at a mock server.
- The speech thread drives the engine through a `SpeechEngine` trait, so it can
  be tested without audio. Speaking behavior is unchanged.
- The crate is now a `daybreak` library plus a thin binary, so benchmarks can
  call it. Feed, forecast and chart parsing are separate public functions
  (`news::parse_feed`, `weather::parse_forecast`, `stocks::parse_chart`).
- Malformed forecast and market JSON is reported as `ReportError::Json`.
- Startup errors use `anyhow` with context ("could not open the window: ...");
  the unused `ReportError::Gui` variant is gone.
- `gui` is split into `mod.rs`, `header.rs`, `cards.rs` and `colors.rs`, and
  `weather` into `mod.rs`, `location.rs` and `forecast.rs`. Public paths such as
  `weather::Location` are unchanged.
- Every public item is documented, enforced by `#![warn(missing_docs)]`.

### Added

- Failed requests are retried once after 500 ms when the failure may be
  temporary (connection error or 5xx status); 4xx errors and timeouts are not.
- The last good weather, news and market data are saved to the user cache
  directory. When a section fails, its saved copy is shown with an "Offline:
  showing data saved ..." note, and the spoken report mentions it.
- Mock-server tests (`httpmock`) for weather, location, news, quote and market
  fetching, covering success and failure responses without the live APIs.
- Report tests: every section filled from a mock server, parallel fetching,
  a total outage, and the spoken text of each section.
- Command-line tests: defaults, every `DAYBREAK_*` variable, flags overriding
  variables, and the 1-10 range on `--headlines`.
- Speech tests with a fake engine: progress events, stop, replacing playback,
  engine errors, engines without status polling, and shutdown.
- GUI tests (`egui_kittest`): loading then every card, "Unavailable" states,
  Read aloud / Stop, autoplay, audio off, Refresh, the theme picker, and
  Ctrl+scroll zoom.
- Criterion benchmarks (`cargo bench`) for response parsing and spoken-report
  assembly.

## [0.1.0] - 2026-11-27

### Added

- Desktop window (eframe/egui) showing greeting, date, weather, news headlines,
  quote of the day, word of the day, and four major stock indices as cards.
- Text-to-speech reading of the report, highlighting each card as it is read.
- Weather from Open-Meteo with IP-based location fallback; news from any RSS 2.0
  feed; quotes from ZenQuotes with an offline fallback; markets from Yahoo Finance.
- Command-line options with `DAYBREAK_*` environment-variable fallbacks,
  also loadable from a `.env` file.
- Color themes: Dark (default), Light, Dark Blue, and Gray, selectable with
  `--theme` or from the header bar.
- Ctrl+scroll-wheel zoom (50% to 300%).
- Application icon, embedded in Windows executables and used as the window icon.
- Dual MIT / Apache-2.0 license.

### Security

- IP-based location lookups (ipapi.co, then ipwho.is) use HTTPS only, so the
  request cannot be read or altered in transit.
