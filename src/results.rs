//! The results file: a JSON array with one match per line. New matches are added in place, so
//! the cost of saving does not depend on how many the file already holds, and every save is
//! flushed to the disk before it counts as done.

use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{atomic::Ordering, mpsc},
};

use crate::{AddressMatch, Shared, ANY_PHRASE};

/// Matches kept in memory for the terminal UI (all of them are saved to disk)
const UI_MATCHES: usize = 1000;

pub struct ResultsFile {
    /// Also holds the lock that keeps other writers out, until it is dropped
    file: File,
    /// Offset just after the last element (or after the opening bracket)
    end: u64,
    empty: bool,
    /// Set if the file was cut off and has been repaired: where the damaged original was copied
    pub repaired: Option<PathBuf>,
}

/// Open for reading and writing, creating the file if needed. Fails if another program has it
/// open for writing; reading it stays possible.
fn open_locked(path: &Path) -> io::Result<File> {
    let in_use = || io::Error::new(io::ErrorKind::ResourceBusy, "the file is in use by another program");
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        // Windows locks would block readers too, so refuse to share write access instead
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        const ERROR_SHARING_VIOLATION: i32 = 32;
        options.share_mode(FILE_SHARE_READ);
        options.open(path).map_err(|e| match e.raw_os_error() {
            Some(ERROR_SHARING_VIOLATION) => in_use(),
            _ => e,
        })
    }
    #[cfg(not(windows))]
    {
        let file = options.open(path)?;
        file.try_lock().map_err(|e| match e {
            fs::TryLockError::WouldBlock => in_use(),
            fs::TryLockError::Error(e) => e,
        })?;
        Ok(file)
    }
}

struct Contents {
    /// Offset just after the last complete element (or after the opening bracket)
    end: usize,
    count: usize,
    /// False if the file stops before the closing bracket
    complete: bool,
}

/// Find the end of the last complete match. None if this is not a list of matches, as opposed
/// to a list that was cut off part-way through a write.
fn scan(bytes: &[u8]) -> Option<Contents> {
    // A crash can leave a block of zero bytes at the end, which JSON never contains
    let text = &bytes[..bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len())];
    let skip_space = |mut i: usize| {
        while text.get(i).is_some_and(|b| b.is_ascii_whitespace()) {
            i += 1;
        }
        i
    };
    let start = skip_space(0);
    if text.get(start) != Some(&b'[') {
        return None;
    }
    let (mut end, mut count) = (start + 1, 0);
    loop {
        let mut next = skip_space(end);
        match text.get(next) {
            None => break,
            Some(b']') => {
                let rest = skip_space(next + 1);
                let complete = text.len() == bytes.len();
                return (rest == text.len()).then_some(Contents { end, count, complete });
            }
            Some(b',') if count > 0 => next = skip_space(next + 1),
            Some(_) if count > 0 => return None,
            Some(_) => {}
        }
        if next == text.len() {
            break;
        }
        let mut element = serde_json::Deserializer::from_slice(&text[next..]).into_iter::<AddressMatch>();
        match element.next() {
            Some(Ok(_)) => {
                end = next + element.byte_offset();
                count += 1;
            }
            Some(Err(e)) if e.is_eof() => break,
            _ => return None,
        }
    }
    Some(Contents { end, count, complete: false })
}

/// `path` with `.label` added, or `.label-2` and so on if that is taken
fn free_name(path: &Path, label: &str) -> PathBuf {
    let name = |n: u32| {
        let mut s = path.as_os_str().to_owned();
        s.push(if n == 1 { format!(".{label}") } else { format!(".{label}-{n}") });
        PathBuf::from(s)
    };
    (1..).map(name).find(|p| !p.exists()).expect("unlimited names")
}

impl ResultsFile {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        let mut file = open_locked(path)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;

        if bytes.is_empty() {
            file.write_all(b"[]")?;
            file.sync_all()?;
            return Ok(ResultsFile { file, end: 1, empty: true, repaired: None });
        }
        // Refuse to touch a file that is not a list of matches
        let contents = scan(&bytes).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "the file exists but is not a list of saved matches")
        })?;
        let mut results =
            ResultsFile { file, end: contents.end as u64, empty: contents.count == 0, repaired: None };
        if !contents.complete {
            // Keep the damaged original: the part being cut off may still hold a recovery phrase
            let copy = free_name(path, "damaged");
            let mut f = OpenOptions::new().write(true).create_new(true).open(&copy)?;
            f.write_all(&bytes)?;
            f.sync_all()?;
            results.write_tail("")?;
            results.repaired = Some(copy);
        }
        Ok(results)
    }

    /// Write `text` and the closing bracket after the last element, and flush to the disk
    fn write_tail(&mut self, text: &str) -> io::Result<()> {
        let tail = format!("{text}\n]");
        self.file.seek(SeekFrom::Start(self.end))?;
        self.file.write_all(tail.as_bytes())?;
        self.file.set_len(self.end + tail.len() as u64)?;
        self.file.sync_data()
    }

    /// Add matches to the file. When this returns Ok they are on the disk; after an error the
    /// file still ends at the previous match, as far as the disk allows.
    pub fn append(&mut self, matches: &[AddressMatch]) -> io::Result<()> {
        if matches.is_empty() {
            return Ok(());
        }
        let mut text = String::new();
        for (i, m) in matches.iter().enumerate() {
            text.push_str(if self.empty && i == 0 { "\n  " } else { ",\n  " });
            text.push_str(&serde_json::to_string(m)?);
        }
        if let Err(e) = self.write_tail(&text) {
            let _ = self.write_tail("");
            return Err(e);
        }
        self.end += text.len() as u64;
        self.empty = false;
        Ok(())
    }
}

/// Matches that could not be added to the results file
pub struct SaveError {
    pub error: io::Error,
    pub matches: Vec<AddressMatch>,
    /// The new file they were saved to instead, if that worked
    pub rescued: Option<PathBuf>,
}

impl SaveError {
    /// Save the matches to a new file next to the results file, or else in the current or the
    /// home folder
    pub fn rescue(error: io::Error, matches: Vec<AddressMatch>, path: &Path) -> Self {
        let mut places = vec![path.to_path_buf()];
        if let Some(name) = path.file_name() {
            places.extend(env::current_dir().ok().map(|d| d.join(name)));
            places.extend(env::home_dir().map(|d| d.join(name)));
        }
        let rescued = places.iter().map(|p| free_name(p, "rescued")).find(|p| {
            let saved = ResultsFile::open(p).and_then(|mut f| f.append(&matches));
            if saved.is_err() {
                let _ = fs::remove_file(p);
            }
            saved.is_ok()
        });
        SaveError { error, matches, rescued }
    }
}

/// Save matches as they come in, for the command-line program. Applies --once, and updates its screen.
pub fn collector(
    rx: mpsc::Receiver<AddressMatch>,
    shared: &Shared,
    mut results: ResultsFile,
    path: &Path,
    once: bool,
) -> Result<(), SaveError> {
    while let Ok(first) = rx.recv() {
        // Take everything that is already waiting and save it with a single write
        let mut batch = Vec::new();
        for m in std::iter::once(first).chain(rx.try_iter().take(10_000)) {
            if once && !shared.words_mode {
                let mut targets = shared.targets.write().expect("targets lock poisoned");
                match targets.iter().position(|t| t == &m.target) {
                    Some(i) => {
                        targets.remove(i);
                        if targets.is_empty() {
                            shared.keep_alive.store(false, Ordering::Relaxed);
                        }
                    }
                    None => continue, // already found by another worker
                }
            }
            batch.push(m);
        }
        if let Err(e) = results.append(&batch) {
            // Stop the search, and rescue these matches and any found while it was stopping
            shared.keep_alive.store(false, Ordering::Relaxed);
            batch.extend(rx.iter());
            return Err(SaveError::rescue(e, batch, path));
        }

        // In word-list mode every hit is already unique, so --once means "stop at the first one"
        if once && shared.words_mode {
            shared.keep_alive.store(false, Ordering::Relaxed);
        }

        let mut ui = shared.ui.lock().expect("ui lock poisoned");
        ui.match_count += batch.len();
        let checked = shared.attempts.load(Ordering::Relaxed);
        for m in &batch {
            let name = if shared.words_mode { ANY_PHRASE } else { &m.target };
            match ui.last_found.get_mut(name) {
                Some(n) => *n = checked,
                None => _ = ui.last_found.insert(name.to_string(), checked),
            }
        }
        ui.matches.extend(batch);
        let excess = ui.matches.len().saturating_sub(UI_MATCHES);
        ui.matches.drain(..excess);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Account, Placement};

    fn sample(target: &str) -> AddressMatch {
        AddressMatch {
            account: Account::Ed25519,
            target: target.into(),
            public: "PUBLIC".into(),
            mnemonic: "one two".into(),
            placement: Placement::Start,
            words: None,
        }
    }

    #[test]
    fn says_which_accounts_are_not_ordinary() {
        let ordinary = r#"{"target":"A","public":"PUBLIC","mnemonic":"one two","placement":"Start","words":null}"#;
        // Files from before there were others have no type
        let old: AddressMatch = serde_json::from_str(ordinary).unwrap();
        assert_eq!(old.account, Account::Ed25519);
        assert!(!serde_json::to_string(&old).unwrap().contains("type"));
        let falcon = serde_json::to_string(&AddressMatch { account: Account::Falcon, ..old }).unwrap();
        assert!(falcon.starts_with(r#"{"type":"falcon-1024","target":"A""#), "{falcon}");
        assert_eq!(serde_json::from_str::<AddressMatch>(&falcon).unwrap().account, Account::Falcon);
    }

    /// An empty folder, deleted at the end of the test
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = env::temp_dir().join(format!("vanity-test-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir(&dir).unwrap();
            TempDir(dir)
        }
        fn file(&self) -> PathBuf {
            self.0.join("vanities.json")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Targets in a file, which has to be valid JSON
    fn targets(path: &Path) -> Vec<String> {
        let v: Vec<AddressMatch> = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        v.into_iter().map(|m| m.target).collect()
    }

    fn append(path: &Path, target: &str) {
        ResultsFile::open(path).unwrap().append(&[sample(target)]).unwrap();
    }

    #[test]
    fn appends_one_line_per_match() {
        let dir = TempDir::new("append");
        let path = &dir.file();

        // New file, several appends, then reopening. Reading works while it is open.
        let mut r = ResultsFile::open(path).unwrap();
        r.append(&[sample("A")]).unwrap();
        assert_eq!(targets(path), ["A"]);
        r.append(&[sample("B"), sample("C")]).unwrap();
        assert_eq!(targets(path), ["A", "B", "C"]);
        drop(r);
        append(path, "D");
        assert_eq!(targets(path), ["A", "B", "C", "D"]);
        assert_eq!(fs::read_to_string(path).unwrap().lines().count(), 6);

        // Other layouts: the older multi-line format, an empty list with spaces, a compact
        // list with trailing newlines, an empty file
        let all: Vec<_> = ["A", "B"].map(sample).to_vec();
        fs::write(path, serde_json::to_string_pretty(&all).unwrap()).unwrap();
        append(path, "E");
        assert_eq!(targets(path), ["A", "B", "E"]);
        fs::write(path, " [ \n ] \n").unwrap();
        append(path, "E");
        assert_eq!(targets(path), ["E"]);
        fs::write(path, serde_json::to_string(&all).unwrap() + &"\r\n".repeat(500)).unwrap();
        append(path, "F");
        assert_eq!(targets(path), ["A", "B", "F"]);
        fs::write(path, "").unwrap();
        append(path, "G");
        assert_eq!(targets(path), ["G"]);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1); // nothing needed repairing
    }

    #[test]
    fn refuses_other_files() {
        let dir = TempDir::new("refuse");
        let path = &dir.file();
        for text in ["[1, 2]", "{}", "hello", "[] x", "[,", "[\"algo\", \"ra"] {
            fs::write(path, text).unwrap();
            assert!(ResultsFile::open(path).is_err(), "{text}");
            assert_eq!(fs::read_to_string(path).unwrap(), text);
        }
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn repairs_a_file_cut_off_anywhere() {
        let dir = TempDir::new("repair");
        let path = &dir.file();
        ResultsFile::open(path).unwrap().append(&[sample("A"), sample("B"), sample("C")]).unwrap();
        let full = fs::read(path).unwrap();
        let ends: Vec<usize> = (0..full.len()).filter(|&i| full[i] == b'}').map(|i| i + 1).collect();

        for zeros in [0, 100] {
            for cut in 1..full.len() {
                let mut damaged = full[..cut].to_vec();
                damaged.resize(cut + zeros, 0);
                fs::write(path, &damaged).unwrap();

                let mut r = ResultsFile::open(path).unwrap();
                let copy = r.repaired.take().unwrap();
                assert_eq!(fs::read(&copy).unwrap(), damaged);
                fs::remove_file(copy).unwrap();
                let kept = ends.iter().filter(|&&e| e <= cut).count();
                assert_eq!(targets(path), ["A", "B", "C"][..kept]);
                r.append(&[sample("D")]).unwrap();
                assert_eq!(targets(path).len(), kept + 1);
            }
        }
    }

    #[test]
    fn only_one_writer_at_a_time() {
        let dir = TempDir::new("lock");
        let first = ResultsFile::open(dir.file()).unwrap();
        let second = ResultsFile::open(dir.file()).err().unwrap();
        assert_eq!(second.kind(), io::ErrorKind::ResourceBusy);
        drop(first);
        assert!(ResultsFile::open(dir.file()).is_ok());
    }

    /// Results file whose writes fail
    fn broken(path: &Path) -> ResultsFile {
        drop(ResultsFile::open(path).unwrap());
        ResultsFile { file: File::open(path).unwrap(), end: 1, empty: true, repaired: None }
    }

    #[test]
    fn rescues_every_match_when_saving_fails() {
        let dir = TempDir::new("rescue");
        let path = &dir.file();
        let shared = std::sync::Arc::new(Shared::new(Vec::new(), false, false));
        let (tx, rx) = mpsc::channel();
        let search = std::thread::spawn({
            let results = broken(path);
            let (shared, path) = (std::sync::Arc::clone(&shared), path.clone());
            move || collector(rx, &shared, results, &path, false)
        });
        tx.send(sample("A")).unwrap();
        while shared.keep_alive.load(Ordering::Relaxed) {
            std::thread::yield_now();
        }
        tx.send(sample("B")).unwrap(); // found while the search was stopping
        drop(tx);

        let failure = search.join().unwrap().err().unwrap();
        let rescued = failure.rescued.unwrap();
        assert_eq!(rescued, dir.0.join("vanities.json.rescued"));
        assert_eq!(targets(&rescued), ["A", "B"]);
        assert_eq!(failure.matches.len(), 2);
    }
}
