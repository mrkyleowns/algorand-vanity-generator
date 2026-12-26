//! Small JSON files in the app's data folder. Nothing secret is ever stored in them.

use std::{fs, io::Write, path::Path};

use serde::{de::DeserializeOwned, Serialize};

/// Read a file, or start afresh if it is missing. One that can't be understood is kept as `.bad`.
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> T {
    let Ok(bytes) = fs::read(path) else { return T::default() };
    serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        let _ = fs::rename(path, path.with_extension("bad"));
        T::default()
    })
}

/// Write to a new file first, so that a crash can not leave half a file behind
pub fn save<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let write = || -> std::io::Result<()> {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let temp = path.with_extension("tmp");
        let mut file = fs::File::create(&temp)?;
        file.write_all(&serde_json::to_vec_pretty(value)?)?;
        file.sync_all()?;
        fs::rename(&temp, path)
    };
    write().map_err(|e| format!("Could not save to {}: {e}", path.display()))
}
