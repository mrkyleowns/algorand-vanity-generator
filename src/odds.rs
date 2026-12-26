//! How likely a random address is to match, and what that means for a search in progress.

use crate::{lookalike, SearchPlacement};

/// Characters in an address
const ADDRESS_LEN: usize = 58;
/// The last character carries only 3 bits, so it is always one of these
pub const LAST_CHARS: &str = "AEIMQUY4";

/// Chance that one random address matches the pattern. 0 if no address can.
pub fn chance_per_address(target: &str, placement: &SearchPlacement, lookalikes: bool) -> f64 {
    let Some(last_start) = ADDRESS_LEN.checked_sub(target.len()) else {
        return 0.0;
    };
    // Chance of a match that starts at character `i` of the address
    let at = |i: usize| -> f64 {
        target
            .bytes()
            .enumerate()
            .map(|(j, c)| {
                let accepted = std::iter::once(c).chain(lookalike(c).filter(|_| lookalikes));
                if i + j == ADDRESS_LEN - 1 {
                    accepted.filter(|&c| LAST_CHARS.contains(c as char)).count() as f64 / 8.0
                } else {
                    accepted.count() as f64 / 32.0
                }
            })
            .product()
    };
    let missed: f64 = (0..=last_start)
        .filter(|&i| placement.anywhere || (placement.start && i == 0) || (placement.end && i == last_start))
        .map(|i| (-at(i)).ln_1p())
        .sum();
    -missed.exp_m1()
}

/// Chance of at least one match within this many addresses
pub fn chance_by_now(per_address: f64, addresses: u64) -> f64 {
    -(addresses as f64 * (-per_address).ln_1p()).exp_m1()
}

/// Chance that one address matches at least one of several patterns
pub fn chance_of_any(chances: impl IntoIterator<Item = f64>) -> f64 {
    -chances.into_iter().map(|p| (-p).ln_1p()).sum::<f64>().exp_m1()
}

/// Addresses to check, on average, until every pattern has turned up at least once
pub fn until_each_found(chances: &[f64]) -> f64 {
    let (rarest, commonest) = chances.iter().fold((f64::MAX, 0.0), |(a, b), &p| (p.min(a), p.max(b)));
    if chances.is_empty() || rarest <= 0.0 {
        return f64::INFINITY;
    }
    // The integral over n of the chance that something is still missing after n addresses,
    // taken over ln n because the patterns can differ by many orders of magnitude
    const STEPS: usize = 4000;
    let (from, to) = ((1e-6 / commonest).ln(), (50.0 / rarest).ln());
    let step = (to - from) / STEPS as f64;
    let missing = |n: f64| -chances.iter().map(|p| (-(-p * n).exp()).ln_1p()).sum::<f64>().exp_m1();
    from.exp() + (0..STEPS).map(|i| (from + (i as f64 + 0.5) * step).exp()).map(|n| missing(n) * n * step).sum::<f64>()
}

/// A chance as a short percentage. Never says 0% or 100%, because neither is ever true.
pub fn fmt_chance(chance: f64) -> String {
    let percent = chance * 100.0;
    if percent < 0.1 {
        "<0.1%".into()
    } else if percent > 99.9 {
        ">99.9%".into()
    } else if (10.0..99.0).contains(&percent) {
        format!("{percent:.0}%")
    } else {
        format!("{percent:.1}%")
    }
}

pub fn fmt_duration(secs: f64) -> String {
    const UNITS: [(f64, &str); 5] = [
        (365.0 * 86400.0, "years"),
        (86400.0, "days"),
        (3600.0, "hours"),
        (60.0, "minutes"),
        (1.0, "seconds"),
    ];
    if secs >= 1e6 * UNITS[0].0 {
        return "over a million years".to_string();
    }
    for (size, name) in UNITS {
        if secs >= size {
            return format!("{:.1} {name}", secs / size);
        }
    }
    "under a second".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{check_address, encode_address};
    use rand::{rngs::StdRng, RngCore, SeedableRng};

    fn place(start: bool, anywhere: bool, end: bool) -> SearchPlacement {
        SearchPlacement { start, anywhere, end }
    }

    #[test]
    fn known_chances() {
        let close = |a: f64, b: f64| assert!((a / b - 1.0).abs() < 1e-9, "{a} is not {b}");
        let (start, end) = (place(true, false, false), place(false, false, true));
        close(chance_per_address("ALGORAN", &start, false), 32f64.powi(-7));
        close(chance_per_address("ALGORAN", &start, true), 8.0 * 32f64.powi(-7)); // A, G, A
        close(chance_per_address("ABCA", &end, false), 32f64.powi(-3) / 8.0);
        assert_eq!(chance_per_address("ALGO", &end, false), 0.0); // no address ends in O
        assert!(chance_per_address("ALGO", &place(true, false, true), false) > 0.0);

        // At the average time the chance is 1 - 1/e, not 50%
        let p = 32f64.powi(-7);
        assert!((chance_by_now(p, (1.0 / p) as u64) - 0.632).abs() < 0.001);
        assert_eq!(chance_by_now(p, 0), 0.0);
        close(chance_by_now(1e-30, 1_000_000), 1e-24); // no rounding to zero
    }

    #[test]
    fn several_patterns() {
        let close = |a: f64, b: f64| assert!((a / b - 1.0).abs() < 1e-4, "{a} is not {b}");
        close(chance_of_any([0.5, 0.5]), 0.75);
        close(chance_of_any([1e-20, 3e-20]), 4e-20); // no rounding to zero

        let p = 32f64.powi(-6);
        close(until_each_found(&[p]), 1.0 / p);
        close(until_each_found(&[p, p]), 1.5 / p);
        close(until_each_found(&[p; 100]), (1..=100).map(|i| 1.0 / i as f64).sum::<f64>() / p);
        // The rarest one decides
        close(until_each_found(&[1e-3, 1e-15]), 1e15);
        // Either order, both, for two different ones: 1/a + 1/b - 1/(a + b)
        close(until_each_found(&[2e-8, 1e-8]), 1e8 + 0.5e8 - 1.0 / 3e-8);
        assert_eq!(until_each_found(&[p, 0.0]), f64::INFINITY);
    }

    #[test]
    fn percentages_never_reach_0_or_100() {
        let shown = [0.0, 0.005, 0.0999, 0.5, 0.98999, 0.995, 0.99899, 1.0].map(fmt_chance);
        assert_eq!(shown, ["<0.1%", "0.5%", "10.0%", "50%", "99%", "99.5%", "99.9%", ">99.9%"]);
    }

    /// Compare with how often real addresses match
    #[test]
    fn chances_agree_with_random_addresses() {
        const N: usize = 200_000;
        let cases = [
            ("AL", place(true, false, false), false),
            ("AL", place(true, false, false), true),
            ("QA", place(false, false, true), false),
            ("SA", place(false, false, true), true),
            ("LGO", place(false, true, false), false),
            ("TEA", place(false, true, false), true),
            ("ZA", place(true, false, true), true),
        ];
        let mut rng = StdRng::seed_from_u64(1);
        let mut found = [0usize; 7];
        for _ in 0..N {
            let mut key = [0u8; 32];
            rng.fill_bytes(&mut key);
            let addr = encode_address(&key);
            for (n, (target, placement, look)) in found.iter_mut().zip(&cases) {
                *n += check_address(&addr, &[target.to_string()], placement, *look).is_some() as usize;
            }
        }
        for (n, (target, placement, look)) in found.iter().zip(&cases) {
            let expected = chance_per_address(target, placement, *look) * N as f64;
            let off = (*n as f64 - expected).abs() / expected.sqrt();
            assert!(off < 4.0, "{target} {placement} {look}: found {n}, expected {expected:.0}");
        }
    }
}
