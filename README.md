# Daybreak

Daybreak is an audio and visual morning briefing, written in Rust. A desktop window shows
each section as a card, and your system's text-to-speech voice reads the
report aloud, highlighting each card as it is spoken. Use the **Read aloud** /
**Stop** button to replay or silence it, and **Refresh** to fetch fresh data.

**Sections:** greeting · today's date · current weather · news headlines · quote of the day ·
word of the day · major stock indices (S&P 500, Dow Jones, Nasdaq, Russell 2000)

## Usage

```sh
cargo run --release                                   # auto-detect location, imperial units
cargo run --release -- --name Brandon --city "Dallas, Texas"
cargo run --release -- --headlines 3                 # number of headlines (1-10, default 4)
cargo run --release -- --news-feed https://feeds.npr.org/1001/rss.xml
cargo run --release -- --units metric --no-autoplay  # wait for the Read aloud button
cargo run --release -- --no-audio                     # visual only
cargo run --release -- --theme dark-blue              # dark, light, dark-blue, gray
cargo run -- --help                                   # see note below
```

Every option can also be set with an environment variable:

| Option          | Env var                      | Default               |
|-----------------|------------------------------|-----------------------|
| `--name`        | `DAYBREAK_NAME`        | none                  |
| `--city`        | `DAYBREAK_CITY`        | detected from IP      |
| `--units`       | `DAYBREAK_UNITS`       | `imperial`            |
| `--headlines`   | `DAYBREAK_HEADLINES`   | `4` (range 1-10)      |
| `--news-feed`   | `DAYBREAK_NEWS_FEED`   | Google News top stories |
| `--theme`       | `DAYBREAK_THEME`       | `dark`                |
| `--no-audio`    | `DAYBREAK_NO_AUDIO`    | audio on              |
| `--no-autoplay` | `DAYBREAK_NO_AUTOPLAY` | reads aloud on launch |

Variables can also be placed in a `.env` file in the directory the app is
launched from (it is git-ignored), for example:

```sh
DAYBREAK_NAME=Brandon
DAYBREAK_CITY="Dallas, Texas"
DAYBREAK_THEME=gray
```

> **Windows note:** release builds hide the console window, so `--help` and
> argument errors are only visible from a debug build (`cargo run -- --help`).
> Environment variables are the easiest way to configure a release build
> launched from a shortcut or Task Scheduler.

## Data sources (all free, no API keys)

| Section  | Source                                         | If it fails                |
|----------|------------------------------------------------|----------------------------|
| Weather  | Open-Meteo (forecast + geocoding)              | Last saved copy, else "Unavailable" |
| Location | ipapi.co, then ipwho.is (when no `--city`)     | Last saved weather, else "Unavailable" |
| News     | RSS 2.0 feed (Google News by default)          | Last saved copy, else "Unavailable" |
| Quote    | ZenQuotes                                      | Built-in quote list        |
| Word     | Built-in list (`src/word.rs`)                  | n/a, works offline         |
| Markets  | Yahoo Finance chart endpoint (unofficial)      | Last saved price, else "unavailable" per index |

A request that fails with a connection error or a 5xx status is retried once
after half a second. After every load, the weather, news and market data are
saved to `<cache dir>/daybreak/last-report.json` (`%LOCALAPPDATA%` on Windows,
`~/.cache` on Linux). When a section fails later, its saved copy is shown with
an "Offline: showing data saved ..." note, and the voice says so too. Saved
weather is only used for the same `--city`, and saved news for the same feed.
Delete the file to clear it.

## Project layout

```
src/
  main.rs      entry point: parse options → open the window
  lib.rs       declares every module (the `daybreak` library)
  cache.rs     saves the last good report; fills failed sections while offline
  cli.rs       command-line options
  error.rs     shared ReportError type
  http.rs      shared HTTP client and service endpoints
  report.rs    gathers all sections in parallel; spoken text per section
  gui/         the window (eframe/egui): mod.rs (app state, frame loop, zoom),
               header.rs, cards.rs, colors.rs
  speech.rs    background text-to-speech thread (play / stop / progress events)
  theme.rs     Dark / Light / Dark Blue / Gray color themes
  weather/     mod.rs (units, Weather), location.rs (geocoding, IP lookup), forecast.rs
  greeting.rs  date.rs  news.rs  quote.rs  word.rs  stocks.rs   one module per section
benches/
  report.rs    Criterion benchmarks: response parsing and spoken-report assembly
```

`build.rs` embeds `assets/icon.ico` into Windows executables; `assets/icon.png`
is the window icon on every platform.

To customize: add words to `WORDS` in `src/word.rs`, change tracked indices
in `INDICES` in `src/stocks.rs`, or add offline quotes to `FALLBACK_QUOTES`
in `src/quote.rs`.

Any RSS 2.0 feed works for headlines (e.g. NPR `https://feeds.npr.org/1001/rss.xml`,
BBC `https://feeds.bbci.co.uk/news/rss.xml`); Atom feeds are not supported. Click a
headline in the window to open the article in your browser. Google News' feed terms
permit personal, non-commercial use.

## Testing

```sh
cargo test
```

Network code is tested against a local mock server (`httpmock`), so the tests
need no internet connection and never call the live services. The window is
tested headlessly with `egui_kittest`, and speech with a silent fake engine.

## Benchmarks

```sh
cargo bench
```

Times the RSS, forecast and market parsers on realistic sample responses, and
the assembly of every spoken line. Criterion compares each run with the last
one and flags significant changes.

## Audio requirements

- **Windows / macOS:** works out of the box with the built-in voices.
- **Linux:** requires `speech-dispatcher` (e.g. `sudo apt install speech-dispatcher libspeechd-dev`)
  and `clang` to build. Without it, the report still runs, but only visually.

## GUI notes

The window uses [egui](https://github.com/emilk/egui) with its OpenGL renderer.
It starts in the dark theme; pick Light, Dark Blue, or Gray from the header bar
or with `--theme`. Zoom with Ctrl+scroll wheel (or Ctrl+Plus / Ctrl+Minus,
Ctrl+0 to reset). egui is *immediate mode*: the
whole window is redrawn from app state each frame, so to change the layout
just edit the `draw_*` functions in `src/gui.rs`.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT License](LICENSE-MIT), at your option.
