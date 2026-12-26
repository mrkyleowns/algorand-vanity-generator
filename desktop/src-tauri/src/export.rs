//! Writing wallets to files the user chose.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use algorand_vanity::{results::ResultsFile, Account, AddressMatch};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

use crate::model::WalletView;

fn iso_time(ms: u64) -> String {
    OffsetDateTime::from_unix_timestamp((ms / 1000) as i64)
        .ok()
        .and_then(|t| t.format(&Rfc3339).ok())
        .unwrap_or_default()
}

/// Is this one of the files that recovery phrases are saved in?
fn holds_phrases(path: &Path) -> bool {
    const KEY: &[u8] = b"\"mnemonic\"";
    fs::read(path).is_ok_and(|bytes| bytes.windows(KEY.len()).any(|w| w == KEY))
}

/// Write addresses without any secrets, as CSV or JSON depending on the file name
pub fn write_public(path: &Path, wallets: &[WalletView]) -> Result<(), String> {
    if holds_phrases(path) {
        return Err("That file holds recovery phrases, so it was not replaced. Choose another name.".into());
    }
    let is_json = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"));
    let text = if is_json {
        let rows: Vec<_> = wallets
            .iter()
            .map(|w| {
                serde_json::json!({
                    "address": w.address,
                    "type": w.account,
                    "match": w.label,
                    "foundAt": iso_time(w.found_at),
                })
            })
            .collect();
        serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())?
    } else {
        // Every value is made of letters, digits, spaces, '.', '-' and ':', so nothing needs quoting
        let mut csv = String::from("Address,Match,Found at (UTC),Account\r\n");
        for w in wallets {
            let account = match w.account {
                Account::Ed25519 => "Ordinary",
                Account::Falcon => "Falcon-1024",
            };
            csv += &format!("{},{},{},{account}\r\n", w.address, w.label, iso_time(w.found_at));
        }
        csv
    };
    fs::write(path, text).map_err(|e| format!("Could not write the file: {e}"))
}

/// Write wallets with their recovery phrases, in the command-line program's format. Wallets
/// already in the file are always kept. Returns whether there was a file.
pub fn write_secret(path: &Path, records: &[AddressMatch]) -> Result<bool, String> {
    let existed = fs::metadata(path).is_ok_and(|m| m.len() > 0);
    ResultsFile::open(path)
        .and_then(|mut file| file.append(records))
        .map_err(|e| format!("The wallets were not saved: {e}. Choose another file."))?;
    Ok(existed)
}

/// Name of the cloud service that would upload a file saved here, if known
pub fn cloud_folder(path: &Path) -> Option<&'static str> {
    let inside = |root: PathBuf| {
        let (root, path) = (root.to_string_lossy().to_lowercase(), path.to_string_lossy().to_lowercase());
        !root.is_empty() && Path::new(&path).starts_with(&root)
    };
    if ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].iter().filter_map(env::var_os).any(|v| inside(v.into())) {
        return Some("OneDrive");
    }
    let has = |name: &str| path.components().any(|c| c.as_os_str().to_string_lossy().to_lowercase().starts_with(name));
    [("onedrive", "OneDrive"), ("dropbox", "Dropbox"), ("google drive", "Google Drive"), ("icloud", "iCloud")]
        .into_iter()
        .find_map(|(folder, name)| has(folder).then_some(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::{tests::found, Vault};

    #[test]
    fn exports() {
        let folder = env::temp_dir().join(format!("vanity-export-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder).unwrap();
        let mut vault = Vault::default();
        let ids = [vault.add(found("AXX")).id, vault.add(found("AXB")).id];

        // Public files contain no secrets
        let (csv, json) = (folder.join("a.csv"), folder.join("a.json"));
        write_public(&csv, &vault.views()).unwrap();
        write_public(&json, &vault.views()).unwrap();
        let text = fs::read_to_string(&csv).unwrap();
        assert_eq!(text.lines().count(), 3);
        assert!(text.contains("AXB,A...,20"));
        assert!(!(text + &fs::read_to_string(&json).unwrap()).contains("secret"));

        // Both kinds say which wallets are Falcon-1024 accounts
        let mut falcon = found("BXX");
        falcon.wallet.account = Account::Falcon;
        let falcon = vault.add(falcon).id;
        assert!(vault.has_falcon(None) && !vault.has_falcon(Some(&ids)));
        write_public(&csv, &vault.views()).unwrap();
        write_public(&json, &vault.views()).unwrap();
        let text = fs::read_to_string(&csv).unwrap();
        let kinds: Vec<&str> = text.lines().map(|l| l.rsplit(',').next().unwrap()).collect();
        assert_eq!(kinds, ["Account", "Ordinary", "Ordinary", "Falcon-1024"]);
        assert_eq!(fs::read_to_string(&json).unwrap().matches("\"type\": \"falcon-1024\"").count(), 1);
        let other = folder.join("falcon.json");
        write_secret(&other, &vault.records(&[ids[0], falcon])).unwrap();
        let saved: Vec<AddressMatch> = serde_json::from_str(&fs::read_to_string(&other).unwrap()).unwrap();
        assert_eq!(saved.iter().map(|m| m.account).collect::<Vec<_>>(), [Account::Ed25519, Account::Falcon]);

        // Secret files are only ever added to
        let secret = folder.join("wallets.json");
        assert!(!write_secret(&secret, &vault.records(&ids[..1])).unwrap());
        assert!(write_secret(&secret, &vault.records(&ids[1..])).unwrap());
        let saved: Vec<AddressMatch> = serde_json::from_str(&fs::read_to_string(&secret).unwrap()).unwrap();
        let phrases: Vec<&str> = saved.iter().map(|m| m.mnemonic.expose()).collect();
        assert_eq!(phrases, ["secret words of AXX", "secret words of AXB"]);

        // ... and never replaced by a public export, or mixed up with other files
        assert!(write_public(&secret, &vault.views()).unwrap_err().contains("recovery phrases"));
        assert!(write_secret(&csv, &vault.records(&ids)).is_err());
        assert!(fs::read_to_string(&csv).unwrap().starts_with("Address,"));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn recognises_cloud_folders() {
        assert_eq!(cloud_folder(Path::new(r"C:\Users\a\OneDrive - Work\x.json")), Some("OneDrive"));
        assert_eq!(cloud_folder(Path::new(r"D:\Dropbox\x.json")), Some("Dropbox"));
        assert_eq!(cloud_folder(Path::new(r"D:\Wallets\x.json")), None);
    }

    #[test]
    fn times_are_utc() {
        assert_eq!(iso_time(1_766_620_800_123), "2025-12-25T00:00:00Z");
    }
}
