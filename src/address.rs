//! Algorand addresses and recovery phrases.

use data_encoding::BASE32_NOPAD;
use sha2::{Digest, Sha512_256};
use zeroize::Zeroizing;

use crate::Secret;

/// Algorand address: base32(pubkey || last 4 bytes of SHA-512/256(pubkey)), no padding
pub fn encode_address(pk: &[u8; 32]) -> String {
    let hash = Sha512_256::digest(pk);
    let mut buf = [0u8; 36];
    buf[..32].copy_from_slice(pk);
    buf[32..].copy_from_slice(&hash[28..]);
    BASE32_NOPAD.encode(&buf)
}

/// Pack bytes into 11-bit values, little-endian bit order (as in the Algorand SDKs)
fn to_u11(bytes: &[u8]) -> Vec<u16> {
    let mut out = Vec::with_capacity(bytes.len() * 8 / 11 + 2);
    let mut acc: u32 = 0;
    let mut acc_bits: u32 = 0;
    for &b in bytes {
        acc |= (b as u32) << acc_bits;
        acc_bits += 8;
        if acc_bits >= 11 {
            out.push((acc & 0x7ff) as u16);
            acc >>= 11;
            acc_bits -= 11;
        }
    }
    if acc_bits > 0 {
        out.push(acc as u16);
    }
    out
}

/// 25-word Algorand mnemonic: 24 words for the seed + 1 checksum word
pub fn mnemonic(seed: &[u8; 32]) -> Secret {
    let words = bip39::Language::English.word_list();
    let mut idx = Zeroizing::new(to_u11(seed));
    let checksum = Sha512_256::digest(seed);
    idx.push(to_u11(&checksum[..2])[0]);
    // Large enough for 25 words of 8 letters, so that no partial copy is left behind by growing
    let mut text = String::with_capacity(25 * 9);
    for &i in idx.iter() {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(words[i as usize]);
    }
    text.into()
}

/// The 32 bytes that a recovery phrase stands for, worked out from the words alone
#[cfg(test)]
pub fn entropy_of(phrase: &str) -> [u8; 32] {
    let list = bip39::Language::English.word_list();
    let idx: Vec<usize> = phrase.split(' ').map(|w| list.iter().position(|x| *x == w).unwrap()).collect();
    assert_eq!(idx.len(), 25);
    let mut bits = num_bigint::BigUint::from(0u8);
    for (i, &v) in idx[..24].iter().enumerate() {
        bits |= num_bigint::BigUint::from(v) << (11 * i);
    }
    let mut seed = [0u8; 32];
    let bytes = bits.to_bytes_le();
    seed[..bytes.len()].copy_from_slice(&bytes);
    let check = Sha512_256::digest(seed);
    assert_eq!(idx[24], (check[0] as usize | (check[1] as usize) << 8) & 0x7ff, "checksum word");
    seed
}

/// The address that a recovery phrase belongs to, in an ordinary account
#[cfg(test)]
pub fn address_of(phrase: &str) -> String {
    encode_address(&ed25519_dalek::SigningKey::from_bytes(&entropy_of(phrase)).verifying_key().to_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;

    /// Addresses and word numbers from a separate Python implementation of RFC 8032 and of the
    /// Algorand address and mnemonic formats
    #[test]
    fn known_wallets() {
        let mut count = [0u8; 32];
        (0..32).for_each(|i| count[i] = i as u8);
        let mut ones = vec![2047; 23];
        ones.extend([7, 24]);
        let mut zeros = vec![0; 24];
        zeros.push(943);
        let cases: [([u8; 32], &str, Vec<usize>); 3] = [
            ([0; 32], "HNVCPPGOW2SC2YVDVDICU3YNONSTEFLXDXREHJR2YBEKDC2Z3IUZSC6YGI", zeros),
            ([255; 32], "O2QVSICEU3SPKEJGLPFHHJQE3EFQKKOR35QCXYYKDGUSK5TA2H2Q3YZHOY", ones),
            (
                count,
                "AOQQPP7TZYIL4HLQ3UMOOS6ATFT6JVRQTOSQ2XY53SDGIESVGG4MPFYUMQ",
                vec![
                    256, 64, 12, 642, 96, 14, 578, 80, 1035, 417, 1080, 7, 273, 1572, 1284, 168, 1814, 770, 100,
                    1421, 449, 1082, 1991, 0, 433,
                ],
            ),
        ];
        let list = bip39::Language::English.word_list();
        for (seed, address, words) in cases {
            let pk = SigningKey::from_bytes(&seed).verifying_key().to_bytes();
            assert_eq!(encode_address(&pk), address);
            let phrase = mnemonic(&seed);
            let expected: Vec<&str> = words.iter().map(|&i| list[i]).collect();
            assert_eq!(phrase.expose().split(' ').collect::<Vec<_>>(), expected);
            assert_eq!(address_of(phrase.expose()), address);
        }
        // The all-zero phrase used as a test case by the Algorand SDKs
        assert_eq!(mnemonic(&[0; 32]).expose(), "abandon ".repeat(24) + "invest");
    }
}
