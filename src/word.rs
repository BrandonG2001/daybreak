//! Word of the day section.
//!
//! Words come from a curated built-in list, so this section works offline and
//! never fails. The word rotates daily and cycles through the whole list
//! before repeating. To add words, append to [`WORDS`]; no other changes needed.

use chrono::{Datelike, NaiveDate};

/// A vocabulary word with its meaning and an example sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Word {
    /// The word itself.
    pub word: &'static str,
    /// Part of speech, e.g. "noun" or "adjective".
    pub part_of_speech: &'static str,
    /// Short definition.
    pub definition: &'static str,
    /// Example sentence using the word.
    pub example: &'static str,
}

impl Word {
    /// Builds the sentence the text-to-speech engine reads for this section.
    ///
    /// # Arguments
    ///
    /// * `self` - The word.
    ///
    /// # Returns
    ///
    /// Text announcing the word, its part of speech, definition and example.
    ///
    /// # Errors
    ///
    /// None; this function cannot fail.
    pub fn spoken(&self) -> String {
        format!(
            "Your word of the day is {}, a {}, meaning {}. For example: {}",
            self.word, self.part_of_speech, self.definition, self.example
        )
    }
}

/// Shorthand constructor so the word list below stays compact and readable.
///
/// # Arguments
///
/// * `word`, `part_of_speech`, `definition`, `example` - See [`Word`] fields.
///
/// # Returns
///
/// A [`Word`] built at compile time.
///
/// # Errors
///
/// None; this function cannot fail.
const fn w(
    word: &'static str,
    part_of_speech: &'static str,
    definition: &'static str,
    example: &'static str,
) -> Word {
    Word {
        word,
        part_of_speech,
        definition,
        example,
    }
}

/// The built-in vocabulary list.
pub const WORDS: &[Word] = &[
    w(
        "ebullient",
        "adjective",
        "cheerful and full of energy",
        "She was in an ebullient mood after the good news.",
    ),
    w(
        "sonder",
        "noun",
        "the realization that every passerby has a life as vivid as your own",
        "Watching the busy train station filled him with sonder.",
    ),
    w(
        "perspicacious",
        "adjective",
        "having keen insight or understanding",
        "A perspicacious reader will notice the clue in chapter one.",
    ),
    w(
        "halcyon",
        "adjective",
        "calm, peaceful, and happy, often in a nostalgic way",
        "He remembered the halcyon summers of his childhood.",
    ),
    w(
        "ineffable",
        "adjective",
        "too great or extreme to be expressed in words",
        "The view from the summit was ineffable.",
    ),
    w(
        "sanguine",
        "adjective",
        "optimistic, especially in a difficult situation",
        "Despite the setback, the team remained sanguine about the launch.",
    ),
    w(
        "petrichor",
        "noun",
        "the pleasant smell of earth after rain",
        "Petrichor drifted through the open window after the storm.",
    ),
    w(
        "alacrity",
        "noun",
        "brisk and cheerful readiness",
        "She accepted the challenge with alacrity.",
    ),
    w(
        "ephemeral",
        "adjective",
        "lasting for a very short time",
        "The beauty of cherry blossoms is ephemeral.",
    ),
    w(
        "tenacious",
        "adjective",
        "holding firmly to a purpose; persistent",
        "The tenacious engineer finally found the bug.",
    ),
    w(
        "serendipity",
        "noun",
        "a fortunate discovery made by accident",
        "Meeting her business partner on a delayed flight was pure serendipity.",
    ),
    w(
        "magnanimous",
        "adjective",
        "generous or forgiving, especially toward a rival",
        "The champion was magnanimous in victory.",
    ),
    w(
        "quixotic",
        "adjective",
        "extremely idealistic and impractical",
        "His quixotic plan was to visit every country in a year.",
    ),
    w(
        "lucid",
        "adjective",
        "expressed clearly; easy to understand",
        "Her lucid explanation made the topic simple.",
    ),
    w(
        "mellifluous",
        "adjective",
        "sweet or musical; pleasant to hear",
        "The narrator had a mellifluous voice.",
    ),
    w(
        "pragmatic",
        "adjective",
        "dealing with things sensibly and realistically",
        "We took a pragmatic approach to the budget.",
    ),
    w(
        "resilient",
        "adjective",
        "able to recover quickly from difficulties",
        "Children are often remarkably resilient.",
    ),
    w(
        "equanimity",
        "noun",
        "mental calmness, especially in a difficult situation",
        "She faced the crisis with equanimity.",
    ),
    w(
        "verisimilitude",
        "noun",
        "the appearance of being true or real",
        "The film's attention to detail lent it verisimilitude.",
    ),
    w(
        "cogent",
        "adjective",
        "clear, logical, and convincing",
        "He made a cogent argument for the new policy.",
    ),
    w(
        "indefatigable",
        "adjective",
        "persisting tirelessly",
        "The indefatigable volunteers worked through the night.",
    ),
    w(
        "laconic",
        "adjective",
        "using very few words",
        "His laconic reply was simply, \"Fine.\"",
    ),
    w(
        "ubiquitous",
        "adjective",
        "present or found everywhere",
        "Smartphones have become ubiquitous.",
    ),
    w(
        "fastidious",
        "adjective",
        "very attentive to accuracy and detail",
        "He is fastidious about keeping his code tidy.",
    ),
    w(
        "gregarious",
        "adjective",
        "fond of company; sociable",
        "Her gregarious nature made her the life of the party.",
    ),
    w(
        "juxtapose",
        "verb",
        "to place close together for contrasting effect",
        "The exhibit juxtaposes old photographs with modern ones.",
    ),
    w(
        "candor",
        "noun",
        "the quality of being open and honest",
        "I appreciated the candor of his feedback.",
    ),
    w(
        "diligent",
        "adjective",
        "showing care and effort in one's work",
        "Diligent practice makes a musician great.",
    ),
    w(
        "eloquent",
        "adjective",
        "fluent and persuasive in speaking or writing",
        "She gave an eloquent speech at graduation.",
    ),
    w(
        "zenith",
        "noun",
        "the highest point reached by something",
        "The empire was at its zenith in the second century.",
    ),
    w(
        "audacious",
        "adjective",
        "showing a willingness to take bold risks",
        "It was an audacious plan, but it worked.",
    ),
    w(
        "benevolent",
        "adjective",
        "well-meaning and kindly",
        "A benevolent stranger paid for our coffee.",
    ),
    w(
        "clandestine",
        "adjective",
        "kept secret or done secretively",
        "They held a clandestine meeting after hours.",
    ),
    w(
        "effervescent",
        "adjective",
        "vivacious and enthusiastic",
        "Her effervescent personality lit up the room.",
    ),
    w(
        "meticulous",
        "adjective",
        "showing great attention to detail",
        "The meticulous notes made the review easy.",
    ),
    w(
        "nostalgia",
        "noun",
        "a sentimental longing for the past",
        "The old song filled him with nostalgia.",
    ),
    w(
        "oscillate",
        "verb",
        "to move or swing back and forth",
        "Opinions oscillated between hope and doubt.",
    ),
    w(
        "plethora",
        "noun",
        "a large or excessive amount of something",
        "The menu offered a plethora of choices.",
    ),
    w(
        "reticent",
        "adjective",
        "not revealing one's thoughts or feelings readily",
        "He was reticent about his plans.",
    ),
    w(
        "vivacious",
        "adjective",
        "attractively lively and animated",
        "The vivacious host greeted every guest.",
    ),
];

/// Picks the word of the day for a given date.
///
/// Uses the number of days since the common era as an index into [`WORDS`],
/// so consecutive days get consecutive words and the list cycles evenly.
///
/// # Arguments
///
/// * `today` - The date to pick a word for.
///
/// # Returns
///
/// A reference to the chosen [`Word`]. The same date always returns the same word.
///
/// # Errors
///
/// None; this function cannot fail. (It would panic only if [`WORDS`] were
/// empty, which the unit tests guard against.)
pub fn word_of_the_day(today: NaiveDate) -> &'static Word {
    let index = today.num_days_from_ce().rem_euclid(WORDS.len() as i32) as usize;
    &WORDS[index]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Guards against an empty list, which would make indexing panic.
    #[test]
    fn list_is_not_empty() {
        assert!(!WORDS.is_empty());
    }

    /// Verifies consecutive days produce different words.
    #[test]
    fn word_changes_daily() {
        let day = NaiveDate::from_ymd_opt(2026, 10, 18).unwrap();
        let next = day.succ_opt().unwrap();
        assert_ne!(word_of_the_day(day), word_of_the_day(next));
    }
}
