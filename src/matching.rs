//! Comparing addresses with patterns.

use crate::{Placement, SearchPlacement};

/// The digit that looks like this letter, among the digits an address can contain
pub fn lookalike(c: u8) -> Option<u8> {
    Some(match c {
        b'A' => b'4',
        b'E' => b'3',
        b'G' => b'6',
        b'S' => b'5',
        b'T' => b'7',
        b'Z' => b'2',
        _ => return None,
    })
}

/// Returns all (target, placement) matches for this address, or None
pub fn check_address(
    addr: &str,
    targets: &[String],
    placement: &SearchPlacement,
    lookalikes: bool,
) -> Option<Vec<(String, Placement)>> {
    let addr = addr.as_bytes();
    // Does the target match at the start of `part`?
    let matches = |part: &[u8], target: &[u8]| {
        part.len() >= target.len()
            && target
                .iter()
                .zip(part)
                .all(|(&t, &a)| a == t || (lookalikes && lookalike(t) == Some(a)))
    };
    let mut found = Vec::new();
    for target in targets {
        let t = target.as_bytes();
        let mut matched_edge = false;
        if placement.start && matches(addr, t) {
            found.push((target.clone(), Placement::Start));
            matched_edge = true;
        }
        if placement.end && t.len() <= addr.len() && matches(&addr[addr.len() - t.len()..], t) {
            found.push((target.clone(), Placement::End));
            matched_edge = true;
        }
        if !matched_edge && placement.anywhere {
            if let Some(i) = (0..addr.len()).find(|&i| matches(&addr[i..], t)) {
                found.push((target.clone(), Placement::Anywhere(i)));
            }
        }
    }
    if found.is_empty() {
        None
    } else {
        Some(found)
    }
}

/// Text at one end of an address
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    pub text: String,
    /// At the end of the address instead of the start
    pub at_end: bool,
}

impl Edge {
    pub fn placement(&self) -> SearchPlacement {
        SearchPlacement { start: !self.at_end, anywhere: false, end: self.at_end }
    }

    pub fn matches(&self, addr: &str, lookalikes: bool) -> bool {
        check_address(addr, std::slice::from_ref(&self.text), &self.placement(), lookalikes).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookalikes_match_only_when_enabled() {
        let place = |start, anywhere, end| SearchPlacement { start, anywhere, end };
        let hit = |addr: &str, target: &str, p: &SearchPlacement, look| {
            check_address(addr, &[target.to_string()], p, look).map(|v| match v[0].1 {
                Placement::Start => 0,
                Placement::Anywhere(i) => i,
                Placement::End => addr.len() - target.len(),
            })
        };
        let (start, any, end) = (place(true, false, false), place(false, true, false), place(false, false, true));
        assert_eq!(hit("WALLETXXXX", "WALLET", &start, false), Some(0));
        assert_eq!(hit("W4LL3TXXXX", "WALLET", &start, false), None);
        assert_eq!(hit("W4LL3TXXXX", "WALLET", &start, true), Some(0));
        assert_eq!(hit("W4LL37XXXX", "WALLET", &start, true), Some(0));
        assert_eq!(hit("W3LLETXXXX", "WALLET", &start, true), None);
        assert_eq!(hit("WALLETXXXX", "W4LLET", &start, true), None); // typed digits are literal
        assert_eq!(hit("XXW4LLETXX", "WALLET", &any, true), Some(2));
        assert_eq!(hit("XXXXWALL37", "WALLET", &end, true), Some(4));
        assert_eq!(hit("XXXXXWALLE", "WALLET", &any, true), None);
    }

    #[test]
    fn edges_match_only_their_own_end() {
        let edge = |text: &str, at_end| Edge { text: text.into(), at_end };
        assert!(edge("ALGO", false).matches("ALGOXXMOON", false));
        assert!(edge("MOON", true).matches("ALGOXXMOON", false));
        assert!(!edge("ALGO", true).matches("ALGOXXMOON", false));
        assert!(!edge("MOON", false).matches("ALGOXXMOON", false));
    }
}
