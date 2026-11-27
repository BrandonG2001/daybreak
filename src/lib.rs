//! # Daybreak library
//!
//! Every part of the morning report. The `daybreak` binary (`main.rs`) opens
//! the window with it, and the benchmarks in `benches/` time its parsing and
//! report assembly.
//!
//! Module map:
//!
//! | Module      | Responsibility                                  |
//! |-------------|-------------------------------------------------|
//! | `cache`     | Saved last report, shown while offline           |
//! | `cli`       | Command-line / environment-variable options      |
//! | `error`     | Shared error type                                |
//! | `http`      | Shared HTTP client and service endpoints         |
//! | `greeting`  | Time-of-day greeting                             |
//! | `date`      | Today's date and year progress                   |
//! | `weather`   | Location lookup and Open-Meteo forecast          |
//! | `news`      | RSS news headlines (Google News by default)      |
//! | `quote`     | ZenQuotes quote of the day (with fallback)       |
//! | `word`      | Built-in word of the day                         |
//! | `stocks`    | Yahoo Finance index prices                       |
//! | `report`    | Assembles all sections and their spoken text     |
//! | `gui`       | The window: layout, cards, buttons               |
//! | `speech`    | Background text-to-speech thread                 |
//! | `theme`     | Dark / Light / Dark Blue / Gray color themes     |

// Every public item must have a doc comment; with `-D warnings` this is enforced.
#![warn(missing_docs)]

pub mod cache;
pub mod cli;
pub mod date;
pub mod error;
pub mod greeting;
pub mod gui;
pub mod http;
pub mod news;
pub mod quote;
pub mod report;
pub mod speech;
pub mod stocks;
#[cfg(test)]
mod test_support;
pub mod theme;
pub mod weather;
pub mod word;
