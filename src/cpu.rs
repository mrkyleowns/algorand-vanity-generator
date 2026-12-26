//! The CPU search.

use std::sync::{atomic::Ordering, mpsc, Arc};

use ed25519_dalek::SigningKey;
use rand::RngCore;
use zeroize::Zeroizing;

use crate::{
    check_address, encode_address,
    falcon::{self, Counter, SEEDS},
    Account, AddressMatch, SearchPlacement, Shared,
};

/// Attempts per worker between updates of the shared counter / target list
const BATCH: u64 = 1000;
/// The same for Falcon, in groups of `SEEDS`. They take about a thousandth of a second.
const FALCON_BATCH: usize = 16;

/// Search on the current thread until `keep_alive` is cleared
pub fn worker(shared: Arc<Shared>, tx: mpsc::Sender<AddressMatch>, placement: SearchPlacement) {
    let batch = match shared.account {
        Account::Ed25519 => ed25519_batch,
        Account::Falcon => falcon_batch,
    };
    let mut counter = Counter::default();

    while shared.keep_alive.load(Ordering::Relaxed) {
        let targets: Vec<String> = match shared.targets.read() {
            Ok(t) => t.clone(),
            Err(_) => return,
        };
        if targets.is_empty() {
            return;
        }

        if !batch(&shared, &tx, &targets, &placement, &mut counter) {
            return;
        }
    }
}

/// Returns false if nobody is listening any more
fn ed25519_batch(
    shared: &Shared,
    tx: &mpsc::Sender<AddressMatch>,
    targets: &[String],
    placement: &SearchPlacement,
    _: &mut Counter,
) -> bool {
    let mut rng = rand::thread_rng();
    let mut seed = Zeroizing::new([0u8; 32]);
    for _ in 0..BATCH {
        rng.fill_bytes(&mut *seed);
        let pk = SigningKey::from_bytes(&seed).verifying_key().to_bytes();
        let addr = encode_address(&pk);

        if let Some(found) = check_address(&addr, targets, placement, shared.lookalikes) {
            if shared.accepts(&addr) && !shared.report(tx, &addr, &seed, found, None) {
                return false;
            }
        }
    }
    shared.attempts.fetch_add(BATCH, Ordering::Relaxed);
    true
}

fn falcon_batch(
    shared: &Shared,
    tx: &mpsc::Sender<AddressMatch>,
    targets: &[String],
    placement: &SearchPlacement,
    counter: &mut Counter,
) -> bool {
    let mut rng = rand::thread_rng();
    let mut attempts = Vec::new();
    let mut seen = 0;
    for _ in 0..FALCON_BATCH {
        let mut entropy = Zeroizing::new([[0u8; 32]; SEEDS]);
        entropy.iter_mut().for_each(|e| rng.fill_bytes(e));
        let seeds = Zeroizing::new(std::array::from_fn(|i| *falcon::key_seed(&entropy[i])));
        attempts.clear();
        falcon::try_seeds(&seeds, &mut attempts);
        seen += attempts.len();

        for a in &attempts {
            let Some((bytes, _)) = falcon::address_bytes(&a.key) else { continue };
            let addr = encode_address(&bytes);
            if let Some(found) = check_address(&addr, targets, placement, shared.lookalikes) {
                let entropy = &entropy[a.index];
                // Is the key usable? That takes long to find out, so it comes last.
                if shared.accepts(&addr)
                    && falcon::address(entropy).as_ref() == Some(&addr)
                    && !shared.report(tx, &addr, entropy, found, None)
                {
                    return false;
                }
            }
        }
    }
    shared.attempts.fetch_add(counter.add(seen), Ordering::Relaxed);
    true
}
