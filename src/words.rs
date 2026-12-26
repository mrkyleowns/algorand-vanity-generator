//! Word-list mode: build every phrase of common words with an exact total length, turn the
//! start of each phrase into a 60-bit key, and pack the keys into an open-addressing hash
//! table the GPU can probe.

use std::{collections::HashSet, fmt};

/// Built-in list of common words (one word per line, most common first)
pub const BUILT_IN: &str = include_str!("words.txt");

/// The words that recovery phrases are made of, as a word list
pub fn bip39_list() -> String {
    bip39::Language::English.word_list().join("\n")
}

/// Characters that can appear in an Algorand address (base32)
#[cfg(test)]
pub const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Multiplier of the hash function; must match the CUDA kernel
pub const HASH_MUL: u64 = 0x9E37_79B9_7F4A_7C15;

/// At most this many leading characters (60 bits) of a phrase go into the hash key.
/// Longer phrases are checked in full on the CPU for each candidate.
pub const MAX_KEY_CHARS: usize = 12;

/// Limits of `WordConfig`
pub const MAX_PHRASE_LEN: usize = 40;
pub const MAX_PARTS: usize = 4;

/// Articles, pronouns, prepositions and other function words: they make dull phrases
const FUNCTION_WORDS: &[&str] = &[
    "THE", "AND", "FOR", "THAT", "THIS", "WITH", "YOU", "NOT", "ARE", "FROM", "YOUR", "ALL",
    "HAVE", "WAS", "WILL", "CAN", "ABOUT", "HAS", "BUT", "OUR", "ONE", "OTHER", "THEY", "MAY",
    "WHAT", "WHICH", "THEIR", "OUT", "ANY", "THERE", "SEE", "ONLY", "HIS", "WHEN", "HERE",
    "WHO", "ALSO", "NOW", "GET", "BEEN", "WOULD", "HOW", "WERE", "SOME", "THESE", "ITS",
    "THAN", "INTO", "HAD", "JUST", "OVER", "TWO", "MOST", "THEM", "SHOULD", "HER", "SUCH",
    "AFTER", "THEN", "ARE", "DOES", "DID", "DONE", "GOT", "HIM", "SHE", "OUR", "YOURS",
    "MINE", "VERY", "TOO", "ABOVE", "AGAIN", "AGAINST", "BEFORE", "BELOW", "BETWEEN",
    "DURING", "UNDER", "UNTIL", "UPON", "WITHIN", "WITHOUT", "THROUGH", "DOWN", "PER", "VIA",
    "COULD", "MIGHT", "MUST", "SHALL", "WHERE", "WHILE", "WHOM", "WHOSE", "WHY", "EACH",
    "FEW", "MORE", "SAME", "BOTH", "OWN", "NOR", "YET", "WERE", "BEING", "HAVING", "DOING",
];

/// Words dropped by default: sexual, violent or sensitive terms, and web / abbreviation junk.
/// Edit this list, or supply your own word file, to change what can appear.
const BLOCKED_WORDS: &[&str] = &[
    "SEXUAL", "SEXUALLY", "NAKED", "KILL", "KILLED", "KILLING", "DEAD", "DEATH", "DIE", "DIED",
    "DRUG", "DRUGS", "GAY", "LESBIAN", "ADULT", "ADULTS", "ESCORTS", "FETISH", "BREAST", "ORAL",
    "TEEN", "TEENS", "TEENAGE", "TERROR", "TERRORIST", "TERRORISM", "BOMB", "SUICIDE", "MURDER",
    "ABUSE", "WEAPON", "WEAPONS", "GUN", "GUNS", "CASINO", "GAMBLING", "POKER", "CIALIS",
    "CANCER", "AIDS", "HIV", "DISEASE", "CHILD", "CHILDREN", "KIDS", "PREGNANT", "SLAVE", "RACE",
    "RACIAL", "JEWISH", "MUSLIM", "ISLAM", "CHRISTIAN", "SPERM", "CRIME", "CRIMINAL", "PRISON",
    "JAIL", "STRIP", "LOAN", "LOANS", "CREDIT", "WWW", "COM", "NET", "ORG", "HTTP", "HTML", "PHP",
    "PDF", "URL", "FAQ", "RSS", "XML", "USA", "INC", "LTD", "ETC", "DVD", "JPG", "GIF", "ASP",
    "SQL", "JAN", "FEB", "MAR", "APR", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC", "MON",
    "TUE", "WED", "THU", "FRI", "SAT", "SUN", "ABC", "CGI", "EXE", "ZIP", "TXT", "DOC", "XXX",
];

#[derive(Clone, Debug)]
pub struct WordConfig {
    /// Exact number of characters of every phrase
    pub phrase_len: usize,
    /// Maximum number of words per phrase
    pub max_parts: usize,
    pub min_word_len: usize,
    /// Use only the first N usable words of the list (lists are ordered by frequency)
    pub max_words: usize,
    /// Drop function words and the blocked list
    pub filter: bool,
    /// Refuse to build more phrases than this
    pub max_targets: u64,
}

#[derive(Debug)]
pub struct WordTargets {
    /// Sorted, de-duplicated keys: the first `key_chars` characters of each phrase, 5 bits each
    pub keys: Vec<u64>,
    pub key_chars: usize,
    pub phrase_len: usize,
    pub max_parts: usize,
    pub words: HashSet<String>,
    /// Phrases before removing duplicates
    pub raw_count: u128,
}

/// Why no phrases can be made. The text is for the command-line program and names its options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordError {
    PhraseLen,
    MaxParts,
    NoWords,
    NoPhrase { letters: usize, max_parts: usize },
    TooMany { phrases: u128, limit: u64 },
}

impl fmt::Display for WordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WordError::PhraseLen => write!(f, "--phrase-len must be between 1 and {MAX_PHRASE_LEN}"),
            WordError::MaxParts => write!(f, "--max-parts must be between 1 and {MAX_PARTS}"),
            WordError::NoWords => write!(f, "no usable words in the word list"),
            WordError::NoPhrase { letters, max_parts } => write!(
                f,
                "these words cannot make a phrase of exactly {letters} letters with at most {max_parts} words"
            ),
            WordError::TooMany { phrases, limit } => write!(
                f,
                "that would create {phrases} phrases, more than --max-targets ({limit}). \
                 Use fewer words (--max-words), fewer words per phrase (--max-parts), or raise --max-targets"
            ),
        }
    }
}

fn count_phrases(cnt: &[u128], rem: usize, parts: usize) -> u128 {
    if rem == 0 {
        return 1;
    }
    if parts == 0 {
        return 0;
    }
    (1..=rem).map(|l| cnt[l] * count_phrases(cnt, rem - l, parts - 1)).sum()
}

fn generate(
    by_len: &[Vec<Vec<u8>>],
    rem: usize,
    parts_left: usize,
    buf: &mut Vec<u8>,
    key_chars: usize,
    out: &mut Vec<u64>,
) {
    if rem == 0 {
        let mut key = 0u64;
        for &v in &buf[..key_chars] {
            key = (key << 5) | v as u64;
        }
        out.push(key);
        return;
    }
    if parts_left == 0 {
        return;
    }
    // The last allowed word must use up all remaining characters
    let lens = if parts_left == 1 { rem..=rem } else { 1..=rem };
    for len in lens {
        for w in &by_len[len] {
            buf.extend_from_slice(w);
            generate(by_len, rem - len, parts_left - 1, buf, key_chars, out);
            buf.truncate(buf.len() - len);
        }
    }
}

/// The usable words of a list, and how many phrases they make. Quick, unlike `build`.
pub struct Selection {
    words: Vec<String>,
    /// The same words as base32 values, by length
    by_len: Vec<Vec<Vec<u8>>>,
    phrase_len: usize,
    max_parts: usize,
    raw_count: u128,
}

pub fn select(list: &str, cfg: &WordConfig) -> Result<Selection, WordError> {
    if !(1..=MAX_PHRASE_LEN).contains(&cfg.phrase_len) {
        return Err(WordError::PhraseLen);
    }
    if !(1..=MAX_PARTS).contains(&cfg.max_parts) {
        return Err(WordError::MaxParts);
    }
    let skip: HashSet<&str> = if cfg.filter {
        FUNCTION_WORDS.iter().chain(BLOCKED_WORDS.iter()).copied().collect()
    } else {
        HashSet::new()
    };

    let min_len = cfg.min_word_len.max(1);
    let mut seen: HashSet<String> = HashSet::new();
    let mut words: Vec<String> = Vec::new();
    for line in list.lines() {
        let w = line.trim().to_ascii_uppercase();
        if w.len() < min_len || w.len() > cfg.phrase_len {
            continue;
        }
        if !w.bytes().all(|c| c.is_ascii_uppercase()) || skip.contains(w.as_str()) {
            continue;
        }
        if seen.insert(w.clone()) {
            words.push(w);
            if words.len() >= cfg.max_words {
                break;
            }
        }
    }
    if words.is_empty() {
        return Err(WordError::NoWords);
    }

    let l = cfg.phrase_len;
    let mut by_len: Vec<Vec<Vec<u8>>> = vec![Vec::new(); l + 1];
    for w in &words {
        let vals: Vec<u8> = w.bytes().map(|c| c - b'A').collect();
        by_len[w.len()].push(vals);
    }
    let cnt: Vec<u128> = by_len.iter().map(|v| v.len() as u128).collect();
    let raw_count = count_phrases(&cnt, l, cfg.max_parts);
    if raw_count == 0 {
        return Err(WordError::NoPhrase { letters: l, max_parts: cfg.max_parts });
    }
    if raw_count > cfg.max_targets as u128 {
        return Err(WordError::TooMany { phrases: raw_count, limit: cfg.max_targets });
    }
    Ok(Selection { words, by_len, phrase_len: l, max_parts: cfg.max_parts, raw_count })
}

impl Selection {
    pub fn words(&self) -> usize {
        self.words.len()
    }

    /// Phrases before removing duplicates
    pub fn phrases(&self) -> u128 {
        self.raw_count
    }

    /// Chance that one random address starts with any of the phrases. Slightly too high,
    /// because different words can spell the same phrase.
    pub fn chance_per_address(&self) -> f64 {
        self.raw_count as f64 / 32f64.powi(self.phrase_len as i32)
    }

    /// Make every phrase. Can take seconds and hundreds of megabytes for tens of millions.
    pub fn build(self) -> WordTargets {
        let key_chars = self.phrase_len.min(MAX_KEY_CHARS);
        let mut keys: Vec<u64> = Vec::with_capacity(self.raw_count as usize);
        let mut buf: Vec<u8> = Vec::with_capacity(self.phrase_len);
        generate(&self.by_len, self.phrase_len, self.max_parts, &mut buf, key_chars, &mut keys);
        keys.sort_unstable();
        keys.dedup();

        WordTargets {
            keys,
            key_chars,
            phrase_len: self.phrase_len,
            max_parts: self.max_parts,
            words: self.words.into_iter().collect(),
            raw_count: self.raw_count,
        }
    }
}

pub fn build(list: &str, cfg: &WordConfig) -> Result<WordTargets, WordError> {
    select(list, cfg).map(Selection::build)
}

impl WordTargets {
    /// Chance that one random address starts with any of the phrases
    pub fn chance_per_address(&self) -> f64 {
        // Different words can spell the same phrase. The keys have no duplicates, but they
        // only cover whole phrases up to `key_chars` letters.
        let phrases = if self.phrase_len == self.key_chars { self.keys.len() as f64 } else { self.raw_count as f64 };
        phrases / 32f64.powi(self.phrase_len as i32)
    }

    /// Split `s` into at most `max_parts` words from the list, if possible
    pub fn segment(&self, s: &str) -> Option<Vec<String>> {
        segment(&self.words, s, self.max_parts)
    }
}

fn segment(words: &HashSet<String>, s: &str, parts: usize) -> Option<Vec<String>> {
    if s.is_empty() {
        return Some(Vec::new());
    }
    if parts == 0 {
        return None;
    }
    for i in 1..=s.len() {
        if words.contains(&s[..i]) {
            if let Some(rest) = segment(words, &s[i..], parts - 1) {
                let mut v = vec![s[..i].to_string()];
                v.extend(rest);
                return Some(v);
            }
        }
    }
    None
}

/// Slot index of `key` (which already has bit 63 set) in a table of 2^bits entries
#[inline]
pub fn slot_of(key: u64, bits: u32) -> usize {
    (key.wrapping_mul(HASH_MUL) >> (64 - bits)) as usize
}

/// Open-addressing table of `key | 1<<63` (0 = empty) at load factor <= 0.5.
/// Returns the table and log2 of its size. `keys` must be unique and below 2^63.
pub fn build_hash_table(keys: &[u64]) -> (Vec<u64>, u32) {
    let mut bits = 10u32;
    while (1usize << bits) < keys.len().saturating_mul(2) {
        bits += 1;
    }
    let mask = (1usize << bits) - 1;
    let mut table = vec![0u64; 1usize << bits];
    for &k in keys {
        let key = k | (1u64 << 63);
        let mut s = slot_of(key, bits);
        while table[s] != 0 {
            s = (s + 1) & mask;
        }
        table[s] = key;
    }
    (table, bits)
}

/// Same lookup the GPU performs (used by the tests)
#[cfg(test)]
pub fn table_contains(table: &[u64], bits: u32, key: u64) -> bool {
    let key = key | (1u64 << 63);
    let mask = (1usize << bits) - 1;
    let mut s = slot_of(key, bits);
    loop {
        let e = table[s];
        if e == key {
            return true;
        }
        if e == 0 {
            return false;
        }
        s = (s + 1) & mask;
    }
}

/// Key of a string made of A-Z / 2-7 characters (first `chars` of it)
#[cfg(test)]
pub fn key_of(s: &str, chars: usize) -> Option<u64> {
    let mut key = 0u64;
    for c in s.bytes().take(chars) {
        let v = B32.iter().position(|&b| b == c)? as u64;
        key = (key << 5) | v;
    }
    Some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(len: usize, parts: usize) -> WordConfig {
        WordConfig {
            phrase_len: len,
            max_parts: parts,
            min_word_len: 1,
            max_words: 1000,
            filter: false,
            max_targets: 1_000_000,
        }
    }

    #[test]
    fn builds_exact_length_phrases() {
        // words: CAT, DOG, BIRD, CATDOG ; 6-letter phrases with up to 2 parts
        let t = build("cat\ndog\nbird\ncatdog\nhorse\n", &cfg(6, 2)).unwrap();
        // CATDOG (single word), CAT+DOG, DOG+CAT, CAT+CAT, DOG+DOG  => 4 distinct strings
        let mut want: Vec<u64> = ["CATDOG", "DOGCAT", "CATCAT", "DOGDOG"]
            .iter()
            .map(|s| key_of(s, 6).unwrap())
            .collect();
        want.sort_unstable();
        assert_eq!(t.keys, want);
        assert_eq!(t.raw_count, 5);
        assert_eq!(t.key_chars, 6);
    }

    #[test]
    fn long_phrases_use_a_12_char_key() {
        let t = build("aaaaaaa\nbbbbbbb\n", &cfg(14, 2)).unwrap();
        assert_eq!(t.key_chars, 12);
        assert_eq!(t.keys.len(), 4);
        assert!(t.keys.contains(&key_of("AAAAAAAAAAAA", 12).unwrap()));
        assert!(t.keys.contains(&key_of("AAAAAAABBBBB", 12).unwrap()));
    }

    #[test]
    fn segments_phrases() {
        let t = build("cat\ndog\nbird\n", &cfg(7, 2)).unwrap();
        assert_eq!(t.segment("CATBIRD"), Some(vec!["CAT".into(), "BIRD".into()]));
        assert_eq!(t.segment("CATDOGX"), None);
        let t3 = build("cat\ndog\nbird\n", &cfg(9, 2)).unwrap_err();
        assert_eq!(t3, WordError::NoPhrase { letters: 9, max_parts: 2 });
        assert!(t3.to_string().contains("cannot make"));
    }

    #[test]
    fn filters_and_limits() {
        let mut c = cfg(6, 2);
        c.filter = true;
        // THE and DEAD are filtered out, so only CAT remains
        let t = build("the\ndead\ncat\n", &c).unwrap();
        assert_eq!(t.keys, vec![key_of("CATCAT", 6).unwrap()]);
        let mut c = cfg(6, 2);
        c.max_targets = 3;
        assert!(build("cat\ndog\n", &c).is_err());
        let mut c = cfg(6, 2);
        c.max_words = 1;
        assert_eq!(build("cat\ndog\n", &c).unwrap().keys.len(), 1);
    }

    #[test]
    fn the_estimate_matches_the_phrases_made() {
        let c = WordConfig { phrase_len: 9, max_words: 2000, filter: true, max_targets: 100_000_000, ..cfg(9, 2) };
        for list in [BUILT_IN.to_string(), bip39_list()] {
            let selection = select(&list, &c).unwrap();
            let (words, phrases, chance) = (selection.words(), selection.phrases(), selection.chance_per_address());
            let made = selection.build();
            assert_eq!((words, phrases), (made.words.len(), made.raw_count));
            assert!((0.95..=1.0).contains(&(made.chance_per_address() / chance)));
        }
    }

    #[test]
    fn hash_table_roundtrip() {
        // pseudo-random 60-bit keys
        let mut x = 0x1234_5678_9abc_def0u64;
        let mut keys = Vec::new();
        for _ in 0..50_000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            keys.push(x >> 4);
        }
        keys.sort_unstable();
        keys.dedup();
        let (table, bits) = build_hash_table(&keys);
        assert!(table.len() >= keys.len() * 2);
        for &k in &keys {
            assert!(table_contains(&table, bits, k));
        }
        let mut misses = 0;
        for i in 0..50_000u64 {
            let probe = (i.wrapping_mul(0x2545_F491_4F6C_DD1D)) >> 4;
            if table_contains(&table, bits, probe) && keys.binary_search(&probe).is_err() {
                misses += 1;
            }
        }
        assert_eq!(misses, 0);
    }
}
