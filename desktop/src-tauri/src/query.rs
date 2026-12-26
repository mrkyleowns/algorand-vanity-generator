//! From what the user filled in to what the engine can search for. Every message is for the user.

use std::{collections::BTreeMap, fs, path::Path, sync::Arc};

use algorand_vanity::{
    gpu, lookalike, odds,
    search::Query,
    words::{self, Selection, WordConfig, WordError, WordTargets, MAX_KEY_CHARS, MAX_PARTS, MAX_PHRASE_LEN},
    Account, SearchPlacement,
};
use serde::Serialize;

use crate::model::{DeviceKind, GpuSettings, Mode, Place, SearchConfig, StopWhen, WordOptions, WordSource};

/// Most patterns of a CPU search. Each one makes it slower.
const MAX_CPU_PATTERNS: usize = 2000;

/// What is wrong, by the field of the form it belongs to
pub type Errors = BTreeMap<&'static str, String>;

pub enum Plan {
    Ready(Query),
    /// The phrases still have to be made, which can take a while
    Phrases(Selection),
}

fn one(field: &'static str, message: impl Into<String>) -> Errors {
    BTreeMap::from([(field, message.into())])
}

/// A number with separators, such as 1,234,567
fn commas(n: u128) -> String {
    let digits = n.to_string();
    let parts: Vec<&str> = digits.as_bytes().rchunks(3).rev().map(|c| std::str::from_utf8(c).unwrap_or("")).collect();
    parts.join(",")
}

fn split(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || c == ',' || c == ';').filter(|t| !t.is_empty())
}

impl From<Place> for SearchPlacement {
    fn from(place: Place) -> Self {
        SearchPlacement {
            start: matches!(place, Place::Start | Place::Either),
            anywhere: place == Place::Anywhere,
            end: matches!(place, Place::End | Place::Either),
        }
    }
}

pub fn plan(config: &SearchConfig, gpu: GpuSettings) -> Result<Plan, Errors> {
    match config.mode {
        Mode::Ends => Query::ends(&config.prefix, &config.suffix, config.lookalikes).map(|q| Plan::Ready(q.of(config.account))).map_err(|e| {
            let named = [("prefix", e.prefix), ("suffix", e.suffix), ("both", e.both)];
            named.into_iter().filter_map(|(field, e)| Some((field, e?))).collect()
        }),
        Mode::Patterns => {
            let list: Vec<&str> = split(&config.patterns).collect();
            let query = Query::patterns(&list, config.place.into(), config.lookalikes).map_err(|e| one("patterns", e))?;
            let n = query.targets().len();
            if config.device == DeviceKind::Gpu && n > gpu::MAX_TARGETS {
                return Err(one("patterns", format!("The GPU can look for up to {} patterns at once. These are {}.", gpu::MAX_TARGETS, commas(n as u128))));
            }
            if n > MAX_CPU_PATTERNS {
                return Err(one("patterns", format!("A search can have up to {} patterns. These are {}.", commas(MAX_CPU_PATTERNS as u128), commas(n as u128))));
            }
            Ok(Plan::Ready(query.of(config.account)))
        }
        Mode::Words => {
            let selection = select(&config.words).map_err(|e| one("words", e))?;
            let letters = config.words.phrase_len;
            // Longer phrases can share their first letters, so those are counted once they are made
            if letters <= MAX_KEY_CHARS && gpu::too_many_hits(config.account, selection.phrases() as f64, letters, gpu.iters) {
                return Err(one("words", too_common(selection.phrases(), letters)));
            }
            Ok(Plan::Phrases(selection))
        }
    }
}

fn too_common(phrases: u128, letters: usize) -> String {
    format!("With {} phrases, {letters} letters would match far too often. Use longer phrases.", commas(phrases))
}

fn select(options: &WordOptions) -> Result<Selection, String> {
    let list = match (options.source, &options.file) {
        (WordSource::BuiltIn, _) => words::BUILT_IN.to_string(),
        (WordSource::Bip39, _) => words::bip39_list(),
        (WordSource::File, Some(file)) => read_text(file, 50_000_000)?,
        (WordSource::File, None) => return Err("Choose a word file.".into()),
    };
    let config = WordConfig {
        phrase_len: options.phrase_len,
        max_parts: options.max_parts,
        min_word_len: options.min_word_len,
        max_words: options.max_words,
        filter: !options.keep_all,
        max_targets: options.max_phrases,
    };
    words::select(&list, &config).map_err(|e| match e {
        WordError::PhraseLen => format!("A phrase can have 1 to {MAX_PHRASE_LEN} letters."),
        WordError::MaxParts => format!("A phrase can have 1 to {MAX_PARTS} words."),
        WordError::NoWords => "The list has no word that can be used. It needs one word per line, with only the letters A-Z.".into(),
        WordError::NoPhrase { letters, max_parts: 1 } => format!("No word in the list has exactly {letters} letters."),
        WordError::NoPhrase { letters, max_parts } => {
            format!("These words can't make a phrase of exactly {letters} letters with at most {max_parts} words.")
        }
        WordError::TooMany { phrases, limit } => format!(
            "That would make {} phrases, more than the limit of {}. Use fewer words, or raise the limit.",
            commas(phrases),
            commas(limit.into())
        ),
    })
}

/// Make the phrases. Slow if there are millions of them.
pub fn build(selection: Selection, account: Account, gpu: GpuSettings) -> Result<Arc<WordTargets>, String> {
    let phrases = selection.build();
    if gpu::too_many_hits(account, phrases.keys.len() as f64, phrases.key_chars, gpu.iters) {
        return Err(too_common(phrases.raw_count, phrases.phrase_len));
    }
    Ok(Arc::new(phrases))
}

fn read_text(path: &Path, limit: u64) -> Result<String, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let size = fs::metadata(path).map_err(|e| format!("{name} can't be read: {e}"))?.len();
    if size > limit {
        return Err(format!("{name} is too large to be a list."));
    }
    let text = fs::read_to_string(path).map_err(|_| format!("{name} is not a text file."))?;
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

/// Patterns from a file: a JSON list, as for the command-line program, or one per line. Anything
/// else is refused, so that a file with recovery phrases never ends up on the screen.
pub fn read_patterns(path: &Path) -> Result<Vec<String>, String> {
    let text = read_text(path, 1_000_000)?;
    let list: Vec<String> = if text.trim_start().starts_with(['[', '{']) {
        serde_json::from_str(&text).map_err(|_| "This file is not a list of patterns, such as [\"algo\", \"rand\"].".to_string())?
    } else {
        text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
    };
    if list.iter().any(|p| p.contains(char::is_whitespace)) {
        return Err("This file is not a list of patterns. It needs one pattern per line, without spaces.".into());
    }
    if list.is_empty() {
        return Err("This file is empty.".into());
    }
    Ok(list)
}

/// What the form says about a search before it starts
#[derive(Serialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Outlook {
    pub errors: Errors,
    /// Chance that one address matches
    pub chance: Option<f64>,
    /// Addresses to check, on average, until the search ends by itself
    pub addresses: Option<f64>,
    /// Number of patterns
    pub patterns: usize,
    /// Ways to write the text that count as a match, if it is a single one
    pub spellings: Option<f64>,
    /// Words used, and phrases they make
    pub words: Option<usize>,
    pub phrases: Option<f64>,
}

pub fn outlook(config: &SearchConfig, gpu: GpuSettings) -> Outlook {
    let plan = match plan(config, gpu) {
        Ok(plan) => plan,
        Err(errors) => return Outlook { errors, ..Default::default() },
    };
    match plan {
        Plan::Phrases(s) => {
            let chance = s.chance_per_address();
            Outlook {
                chance: Some(chance),
                addresses: (config.stop == StopWhen::Count).then_some(config.count as f64 / chance),
                patterns: 1,
                words: Some(s.words()),
                phrases: Some(s.phrases() as f64),
                ..Default::default()
            }
        }
        Plan::Ready(query) => {
            let targets = query.targets();
            let chances: Vec<f64> = targets.iter().map(|t| t.1).collect();
            let chance = odds::chance_of_any(chances.iter().copied());
            let doubled = targets[0].0.bytes().filter(|&c| lookalike(c).is_some()).count();
            Outlook {
                chance: Some(chance),
                addresses: match config.stop {
                    StopWhen::Count => Some(config.count as f64 / chance),
                    StopWhen::EachOnce => Some(odds::until_each_found(&chances)),
                    StopWhen::Never => None,
                },
                patterns: targets.len(),
                spellings: (config.lookalikes && targets.len() == 1).then(|| 2f64.powi(doubled as i32)),
                ..Default::default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(mode: Mode) -> SearchConfig {
        SearchConfig { mode, ..Default::default() }
    }

    fn see(config: &SearchConfig) -> Outlook {
        outlook(config, GpuSettings::default())
    }

    #[test]
    fn says_what_is_wrong_and_where() {
        let mut c = config(Mode::Ends);
        c.prefix = "ALG0".into();
        c.suffix = "MOON".into();
        assert_eq!(see(&c).errors.keys().copied().collect::<Vec<_>>(), ["prefix", "suffix"]);

        let mut c = config(Mode::Patterns);
        assert!(see(&c).errors["patterns"].contains("at least one"));
        let many: String = (0..300u32).map(|i| format!("{}{} ", (b'A' + (i / 26) as u8) as char, (b'A' + (i % 26) as u8) as char)).collect();
        c.patterns = many;
        assert_eq!(see(&c).patterns, 300);
        c.device = DeviceKind::Gpu;
        assert!(see(&c).errors["patterns"].contains("up to 256 patterns"));

        let mut c = config(Mode::Words);
        c.words.phrase_len = 5;
        assert!(see(&c).errors["words"].contains("too often"));
        c.account = Account::Falcon; // far slower, so shorter phrases make sense
        assert!(see(&c).errors.is_empty());
        c.words.phrase_len = 3;
        assert!(see(&c).errors["words"].contains("too often"));
        c.words.phrase_len = 41;
        assert!(see(&c).errors["words"].contains("1 to 40"));
        c.words = WordOptions { max_parts: 4, max_words: 10_000, ..Default::default() };
        assert!(see(&c).errors["words"].contains("more than the limit of 100,000,000"));
        c.words.source = WordSource::File;
        assert!(see(&c).errors["words"].contains("Choose a word file"));
    }

    #[test]
    fn estimates_every_kind_of_search() {
        let close = |a: Option<f64>, b: f64| assert!((a.unwrap() / b - 1.0).abs() < 1e-3, "{a:?} is not {b}");
        let mut c = config(Mode::Patterns);
        c.patterns = "algo, moon;\nwallet\r\nalgo".into();
        (c.stop, c.count) = (StopWhen::EachOnce, 7);
        let o = see(&c);
        assert_eq!((o.patterns, o.errors.len()), (3, 0));
        close(o.chance, 2.0 * 32f64.powi(-4) + 32f64.powi(-6));
        close(o.addresses, 32f64.powi(6)); // the longest decides
        c.stop = StopWhen::Count;
        close(see(&c).addresses, 7.0 / o.chance.unwrap());
        c.stop = StopWhen::Never;
        assert_eq!(see(&c).addresses, None);

        c.patterns = "wallet".into();
        c.lookalikes = true;
        close(see(&c).spellings, 8.0);
        close(see(&c).chance, 8.0 * 32f64.powi(-6));

        // The table in README.md: 12 letters take 9 minutes at 690 million addresses per second
        let o = see(&config(Mode::Words));
        assert_eq!(o.words, Some(5000));
        let minutes = 1.0 / o.chance.unwrap() / 690e6 / 60.0;
        assert!((8.0..10.0).contains(&minutes), "{minutes}");
    }

    #[test]
    fn reads_lists_but_not_files_with_phrases() {
        let folder = std::env::temp_dir().join(format!("vanity-list-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder).unwrap();
        let read = |text: &str| {
            fs::write(folder.join("list.txt"), text).unwrap();
            read_patterns(&folder.join("list.txt"))
        };
        assert_eq!(read("[\"algo\", \"rand\"]").unwrap(), ["algo", "rand"]);
        assert_eq!(read("\u{feff}algo\r\n\r\n rand \r\n").unwrap(), ["algo", "rand"]);
        assert!(read(" \n").is_err());
        for secret in [
            r#"[{"target":"A","public":"AXX","mnemonic":"abandon ability","placement":"Start"}]"#,
            "abandon ability able about",
            "[\"abandon ability able about\"]",
        ] {
            assert!(!read(secret).unwrap_err().contains("abandon"));
        }
        assert!(read(&"A\n".repeat(600_000)).unwrap_err().contains("too large"));

        fs::write(folder.join("words.txt"), "wild\nraising\nnot a word\n").unwrap();
        let mut c = config(Mode::Words);
        c.words = WordOptions { source: WordSource::File, file: Some(folder.join("words.txt")), phrase_len: 11, ..Default::default() };
        let o = see(&c);
        assert_eq!((o.words, o.phrases), (Some(2), Some(2.0))); // WILDRAISING, RAISINGWILD
        fs::remove_dir_all(&folder).unwrap();
        assert!(see(&c).errors["words"].contains("words.txt can't be read"));
    }

    #[test]
    fn numbers_get_commas() {
        assert_eq!([0, 12, 999, 1000, 1234567].map(commas), ["0", "12", "999", "1,000", "1,234,567"]);
    }
}
