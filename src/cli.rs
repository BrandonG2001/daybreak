//! Command-line options.
//!
//! Every option can also be set with an environment variable, which is handy
//! for running the report from a scheduled task without long command lines.
//! Variables may also live in a `.env` file in the working directory.
//! Run `daybreak --help` to see them all.

use clap::Parser;

use crate::news::{DEFAULT_FEED_URL, DEFAULT_HEADLINE_COUNT, MAX_HEADLINE_COUNT};
use crate::theme::Theme;
use crate::weather::Units;

/// Daybreak: an audio and visual morning report with greeting, date, weather,
/// news, quote of the day, word of the day, and major stock indices.
#[derive(Debug, Parser)]
#[command(version, about)]
pub struct Args {
    /// Your name, used in the greeting.
    #[arg(short, long, env = "DAYBREAK_NAME")]
    pub name: Option<String>,

    /// City for the weather, e.g. "Chicago" or "Springfield, Illinois".
    /// If omitted, your location is estimated from your IP address.
    #[arg(short, long, env = "DAYBREAK_CITY")]
    pub city: Option<String>,

    /// Units for temperature and wind speed.
    #[arg(short, long, value_enum, default_value_t = Units::Imperial, env = "DAYBREAK_UNITS")]
    pub units: Units,

    /// Number of news headlines to show (1-10).
    #[arg(
        short = 'H',
        long,
        default_value_t = DEFAULT_HEADLINE_COUNT,
        value_parser = clap::builder::RangedU64ValueParser::<usize>::new().range(1..=MAX_HEADLINE_COUNT as u64),
        env = "DAYBREAK_HEADLINES"
    )]
    pub headlines: usize,

    /// RSS feed to read headlines from (defaults to Google News top stories).
    #[arg(long, default_value = DEFAULT_FEED_URL, env = "DAYBREAK_NEWS_FEED")]
    pub news_feed: String,

    /// Window color theme (can also be changed in the window).
    #[arg(short, long, value_enum, default_value_t = Theme::Dark, env = "DAYBREAK_THEME")]
    pub theme: Theme,

    /// Disable text-to-speech entirely (the "Read aloud" button is hidden).
    #[arg(long, env = "DAYBREAK_NO_AUDIO")]
    pub no_audio: bool,

    /// Don't start reading automatically when the report loads; wait for
    /// the "Read aloud" button instead.
    #[arg(long, env = "DAYBREAK_NO_AUTOPLAY")]
    pub no_autoplay: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    use clap::CommandFactory;

    /// Parses a command line, as `main` would, without touching the real arguments.
    fn parse(args: &[&str]) -> std::result::Result<Args, clap::Error> {
        // `once(...).chain(...)` prepends the program name, like `["daybreak", *args]`.
        Args::try_parse_from(std::iter::once("daybreak").chain(args.iter().copied()))
    }

    /// Re-runs one `#[ignore]`d test from this binary in a child process with
    /// exactly the given `DAYBREAK_*` variables.
    ///
    /// Environment variables are shared by every thread of a process, and Rust
    /// 2024 makes changing them `unsafe` for that reason, so tests that depend
    /// on them get a process of their own instead. Any `DAYBREAK_*` variables
    /// in the developer's shell are removed, keeping the result repeatable.
    fn run_in_child(test_name: &str, env: &[(&str, &str)]) {
        let exe = std::env::current_exe().expect("test binary path is known");
        let mut child = Command::new(exe);
        child.args([test_name, "--exact", "--ignored", "--test-threads=1"]);
        std::env::vars_os()
            .map(|(key, _)| key)
            .filter(|key| key.to_string_lossy().starts_with("DAYBREAK_"))
            .for_each(|key| {
                child.env_remove(key);
            });
        child.envs(env.iter().copied());

        let output = child.output().expect("child test process starts");
        let stdout = String::from_utf8_lossy(&output.stdout);

        // "1 passed" also proves the name matched; a typo would run 0 tests and "succeed".
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{test_name} failed:\n{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// Verifies the clap definition itself is valid (no conflicting flags etc.).
    #[test]
    fn definition_is_valid() {
        Args::command().debug_assert();
    }

    /// Verifies `--headlines` accepts exactly 1 through 10.
    #[test]
    fn headlines_range() {
        let max = MAX_HEADLINE_COUNT.to_string();
        let over = (MAX_HEADLINE_COUNT + 1).to_string();

        assert_eq!(parse(&["--headlines", "1"]).expect("min").headlines, 1);
        assert_eq!(
            parse(&["-H", &max]).expect("max").headlines,
            MAX_HEADLINE_COUNT
        );
        assert!(parse(&["--headlines", "0"]).is_err());
        assert!(parse(&["--headlines", &over]).is_err());
        assert!(parse(&["--headlines", "four"]).is_err());
    }

    /// Verifies the short and long flags fill their fields.
    #[test]
    fn flags_fill_fields() {
        let args = parse(&[
            "-n",
            "Sam",
            "-c",
            "Austin",
            "-u",
            "metric",
            "-t",
            "light",
            "--news-feed",
            "https://example.com/rss",
            "--no-audio",
            "--no-autoplay",
        ])
        .expect("valid flags");

        assert_eq!(args.name.as_deref(), Some("Sam"));
        assert_eq!(args.city.as_deref(), Some("Austin"));
        assert_eq!(args.units, Units::Metric);
        assert_eq!(args.theme, Theme::Light);
        assert_eq!(args.news_feed, "https://example.com/rss");
        assert!(args.no_audio && args.no_autoplay);
    }

    /// Verifies unknown enum values are rejected rather than defaulted.
    #[test]
    fn invalid_enum_values() {
        assert!(parse(&["--units", "kelvin"]).is_err());
        assert!(parse(&["--theme", "neon"]).is_err());
    }

    /// Verifies the defaults when no flags and no variables are set.
    #[test]
    fn defaults() {
        run_in_child("cli::tests::child_defaults", &[]);
    }

    /// Verifies every option falls back to its `DAYBREAK_*` variable.
    #[test]
    fn env_vars_fill_options() {
        run_in_child(
            "cli::tests::child_env_vars",
            &[
                ("DAYBREAK_NAME", "Env Name"),
                ("DAYBREAK_CITY", "Chicago"),
                ("DAYBREAK_UNITS", "metric"),
                ("DAYBREAK_HEADLINES", "7"),
                ("DAYBREAK_NEWS_FEED", "https://example.com/env.xml"),
                ("DAYBREAK_THEME", "gray"),
                ("DAYBREAK_NO_AUDIO", "true"),
                ("DAYBREAK_NO_AUTOPLAY", "true"),
            ],
        );
    }

    /// Verifies a flag wins over its variable, and an out-of-range variable is rejected.
    #[test]
    fn flags_override_env_vars() {
        run_in_child(
            "cli::tests::child_flag_precedence",
            &[("DAYBREAK_NAME", "Env Name"), ("DAYBREAK_HEADLINES", "11")],
        );
    }

    /// Child of [`defaults`]; skipped in a normal `cargo test` run.
    #[test]
    #[ignore = "runs in a child process started by `defaults`"]
    fn child_defaults() {
        let args = parse(&[]).expect("no arguments are required");

        assert_eq!((args.name, args.city), (None, None));
        assert_eq!(args.units, Units::Imperial);
        assert_eq!(args.headlines, DEFAULT_HEADLINE_COUNT);
        assert_eq!(args.news_feed, DEFAULT_FEED_URL);
        assert_eq!(args.theme, Theme::Dark);
        assert!(!args.no_audio && !args.no_autoplay);
    }

    /// Child of [`env_vars_fill_options`].
    #[test]
    #[ignore = "runs in a child process started by `env_vars_fill_options`"]
    fn child_env_vars() {
        let args = parse(&[]).expect("variables are valid");

        assert_eq!(args.name.as_deref(), Some("Env Name"));
        assert_eq!(args.city.as_deref(), Some("Chicago"));
        assert_eq!(args.units, Units::Metric);
        assert_eq!(args.headlines, 7);
        assert_eq!(args.news_feed, "https://example.com/env.xml");
        assert_eq!(args.theme, Theme::Gray);
        assert!(args.no_audio && args.no_autoplay);
    }

    /// Child of [`flags_override_env_vars`].
    #[test]
    #[ignore = "runs in a child process started by `flags_override_env_vars`"]
    fn child_flag_precedence() {
        // DAYBREAK_HEADLINES=11 is out of range, so parsing without a flag fails...
        assert!(parse(&[]).is_err());

        // ...and a valid flag replaces it, while the name flag beats DAYBREAK_NAME.
        let args = parse(&["--name", "Flag Name", "-H", "2"]).expect("flags are valid");
        assert_eq!(args.name.as_deref(), Some("Flag Name"));
        assert_eq!(args.headlines, 2);
    }
}
