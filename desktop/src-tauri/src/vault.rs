//! Wallets found since the app started. Recovery phrases exist only here, in memory, until the
//! user exports them. They are wiped when a wallet is removed or the app closes.

use algorand_vanity::{search::Found, Account, AddressMatch, Secret};

use crate::model::{now_ms, WalletView};

struct Wallet {
    view: WalletView,
    /// With the recovery phrase
    found: AddressMatch,
}

#[derive(Default)]
pub struct Vault {
    wallets: Vec<Wallet>,
    last_id: u64,
}

impl Vault {
    pub fn len(&self) -> usize {
        self.wallets.len()
    }

    pub fn add(&mut self, found: Found) -> WalletView {
        self.last_id += 1;
        let view = WalletView {
            id: self.last_id,
            account: found.wallet.account,
            address: found.wallet.public.clone(),
            label: found.label,
            spans: found.spans.iter().map(|s| (s.start, s.end)).collect(),
            found_at: now_ms(),
            exported: false,
        };
        self.wallets.push(Wallet { view: view.clone(), found: found.wallet });
        view
    }

    pub fn views(&self) -> Vec<WalletView> {
        self.wallets.iter().map(|w| w.view.clone()).collect()
    }

    pub fn phrase(&self, id: u64) -> Option<(&WalletView, &Secret)> {
        self.wallets.iter().find(|w| w.view.id == id).map(|w| (&w.view, &w.found.mnemonic))
    }

    /// Is any of the chosen wallets a Falcon-1024 account?
    pub fn has_falcon(&self, ids: Option<&[u64]>) -> bool {
        self.selected(ids).any(|w| w.view.account == Account::Falcon)
    }

    fn selected<'a>(&'a self, ids: Option<&'a [u64]>) -> impl Iterator<Item = &'a Wallet> {
        self.wallets.iter().filter(move |w| ids.is_none_or(|ids| ids.contains(&w.view.id)))
    }

    /// The chosen wallets, or all of them, without their secrets
    pub fn select(&self, ids: Option<&[u64]>) -> Vec<WalletView> {
        self.selected(ids).map(|w| w.view.clone()).collect()
    }

    /// Wallets that would be lost if they were removed now
    pub fn unsaved(&self, ids: Option<&[u64]>) -> usize {
        self.selected(ids).filter(|w| !w.view.exported).count()
    }

    /// The chosen wallets in the format of the command-line program's results file
    pub fn records(&self, ids: &[u64]) -> Vec<AddressMatch> {
        self.selected(Some(ids)).map(|w| w.found.clone()).collect()
    }

    pub fn mark_exported(&mut self, ids: &[u64]) {
        for w in self.wallets.iter_mut().filter(|w| ids.contains(&w.view.id)) {
            w.view.exported = true;
        }
    }

    pub fn remove(&mut self, ids: Option<&[u64]>) {
        self.wallets.retain(|w| ids.is_some_and(|ids| !ids.contains(&w.view.id)));
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use algorand_vanity::Placement;

    pub fn found(address: &str) -> Found {
        Found {
            wallet: AddressMatch {
                account: Account::Ed25519,
                target: address[..1].into(),
                public: address.into(),
                mnemonic: format!("secret words of {address}").as_str().into(),
                placement: Placement::Start,
                words: None,
            },
            label: format!("{}...", &address[..1]),
            spans: vec![0..1],
            targets: vec![0],
        }
    }

    #[test]
    fn keeps_secrets_apart_and_forgets_them() {
        let mut vault = Vault::default();
        let a = vault.add(found("AXX")).id;
        let b = vault.add(found("AXB")).id;
        let c = vault.add(found("BXX")).id;

        // What goes to the interface has no trace of the phrase
        let sent = serde_json::to_string(&vault.views()).unwrap() + &format!("{:?}", vault.views());
        assert!(sent.contains("AXB") && !sent.contains("secret"));
        assert_eq!(vault.phrase(b).unwrap().1.expose(), "secret words of AXB");

        let targets: Vec<String> = vault.records(&[a, b, c]).into_iter().map(|r| r.target).collect();
        assert_eq!(targets, ["A", "A", "B"]);

        assert_eq!(vault.unsaved(None), 3);
        vault.mark_exported(&[a, c]);
        assert_eq!((vault.unsaved(None), vault.unsaved(Some(&[a]))), (1, 0));

        vault.remove(Some(&[b]));
        assert!(vault.phrase(b).is_none());
        assert_eq!(vault.views().len(), 2);
        vault.remove(None);
        assert!(vault.views().is_empty());
        assert_eq!(vault.add(found("AYY")).id, 4); // ids are never reused
    }
}
