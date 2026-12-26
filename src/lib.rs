//! The vanity address search engine, shared by the command-line program and the desktop app.

use std::{
    collections::HashMap,
    fmt::Display,
    sync::{
        atomic::{AtomicBool, AtomicU64},
        mpsc, Mutex, RwLock,
    },
};

use serde::{Deserialize, Serialize};

pub mod address;
pub mod cpu;
pub mod diagnostics;
pub mod falcon;
pub mod falcon_gpu;
pub mod gpu;
pub mod matching;
pub mod odds;
pub mod results;
pub mod search;
pub mod secret;
pub mod words;

pub use address::{encode_address, mnemonic};
pub use matching::{check_address, lookalike, Edge};
pub use secret::Secret;

pub const ALLOWED_CHARS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
pub const MAX_THREADS: usize = 128;

/// The kinds of account, by how they sign. Named as in Algorand's own tools.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Account {
    /// An ordinary account
    #[default]
    #[serde(rename = "ed25519")]
    Ed25519,
    /// An account that should withstand quantum computers: see `falcon`
    #[serde(rename = "falcon-1024")]
    Falcon,
}

impl Account {
    fn is_ordinary(&self) -> bool {
        *self == Account::Ed25519
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct AddressMatch {
    /// Left out for ordinary accounts, as in files from before there were others. The same phrase
    /// has another address in each kind of account, so a wallet has to know which one it is for.
    #[serde(rename = "type", default, skip_serializing_if = "Account::is_ordinary")]
    pub account: Account,
    pub target: String,
    pub public: String,
    pub mnemonic: Secret,
    pub placement: Placement,
    /// Word-list mode only: the phrase split into words
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    Start,
    Anywhere(usize),
    End,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchPlacement {
    pub start: bool,
    pub anywhere: bool,
    pub end: bool,
}

impl Placement {
    /// The characters of the address that a pattern of `len` characters covers there
    pub fn span(self, len: usize) -> std::ops::Range<usize> {
        const ADDRESS_LEN: usize = 58;
        let start = match self {
            Placement::Start => 0,
            Placement::Anywhere(i) => i,
            Placement::End => ADDRESS_LEN - len,
        };
        start..start + len
    }
}

impl Display for SearchPlacement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match (self.start, self.anywhere, self.end) {
            (_, true, _) => "Anywhere",
            (true, false, true) => "Start and end",
            (true, false, false) => "Start",
            (false, false, true) => "End",
            (false, false, false) => "Nowhere",
        };
        write!(f, "{s}")
    }
}

/// State shared between all threads of a search
pub struct Shared {
    /// What kind of account to look for
    pub account: Account,
    pub keep_alive: AtomicBool,
    pub attempts: AtomicU64,
    /// Patterns still being searched for
    pub targets: RwLock<Vec<String>>,
    pub ui: Mutex<UiState>,
    /// Word-list mode: matches come from the phrase table, not from `targets`
    pub words_mode: bool,
    /// Digits that look like a pattern's letters count as matches
    pub lookalikes: bool,
    /// Text that every match must have as well, at its other end
    pub also: Option<Edge>,
    /// GPU hits that should have matched but failed the CPU check (always 0 if the GPU is right)
    pub rejected: AtomicU64,
    /// Report every GPU hit instead of one per launch. Only for --check, which counts them:
    /// keys from one launch share most of their seed, so they must not be saved together.
    pub all_hits: bool,
}

impl Shared {
    pub fn new(targets: Vec<String>, words_mode: bool, lookalikes: bool) -> Self {
        Shared {
            account: Account::default(),
            keep_alive: AtomicBool::new(true),
            attempts: AtomicU64::new(0),
            targets: RwLock::new(targets),
            ui: Mutex::new(UiState::default()),
            words_mode,
            lookalikes,
            also: None,
            rejected: AtomicU64::new(0),
            all_hits: false,
        }
    }

    /// Does an address that matched a pattern also have the text required at its other end?
    pub fn accepts(&self, addr: &str) -> bool {
        self.also.as_ref().is_none_or(|edge| edge.matches(addr, self.lookalikes))
    }

    /// Pass on an address, once for everything it matches. `entropy` is what the recovery phrase
    /// stands for. Returns false if nobody is listening any more.
    pub(crate) fn report(
        &self,
        tx: &mpsc::Sender<AddressMatch>,
        address: &str,
        entropy: &[u8; 32],
        found: Vec<(String, Placement)>,
        words: Option<String>,
    ) -> bool {
        let phrase = mnemonic(entropy);
        found.into_iter().all(|(target, placement)| {
            let m = AddressMatch {
                account: self.account,
                target,
                public: address.to_string(),
                mnemonic: phrase.clone(),
                placement,
                words: words.clone(),
            };
            tx.send(m).is_ok()
        })
    }
}

#[derive(Default)]
pub struct UiState {
    pub matches: Vec<AddressMatch>,
    pub match_count: usize,
    /// Number of addresses checked when each pattern was last found (word-list mode: `ANY_PHRASE`)
    pub last_found: HashMap<String, u64>,
}

/// Stands for all phrases together in `UiState::last_found`
pub const ANY_PHRASE: &str = "Any phrase";
