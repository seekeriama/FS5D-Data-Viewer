//! Admin login by challenge: the login window shows 10 random characters and the password is made from them.
//! Read left to right: a digit is kept, a Shift + digit symbol of a US keyboard is its digit
//! (! 1, @ 2, # 3, $ 4, % 5, ^ 6, & 7, * 8, ( 9, ) 0), every other character (letters, - _ = + ...) is skipped.
//! Example: 2Y$3V*-F-1 -> 24381. A new challenge is made each time the window opens and after a wrong answer.
//!
//! Two levels with the same user name:
//! - challenge answer -> `Level::Full`: everything, including the Library and Classification tabs;
//! - a fixed basic password -> `Level::Basic`: the admin Settings only. It looks like a normal admin login (same
//!   messages), but the Library and Classification tabs stay hidden. Only its hash is stored here.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

/// Shift + digit on a US keyboard, in digit order 1..9, 0.
const SHIFT_DIGITS: [(char, char); 10] = [('!', '1'), ('@', '2'), ('#', '3'), ('$', '4'), ('%', '5'), ('^', '6'), ('&', '7'), ('*', '8'), ('(', '9'), (')', '0')];
/// Letters without the ones easy to mix up with digits (O o I l).
const LETTERS: &str = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz";
/// Symbols that are skipped (not on the digit row with Shift).
const OTHER: &str = "-_=+?/:;.";
const DIGITS: &str = "0123456789";
pub const LEN: usize = 10;
/// The answer has this many digits (inclusive).
pub const MIN_DIGITS: usize = 4;
pub const MAX_DIGITS: usize = 8;

/// The password for a challenge.
pub fn answer(challenge: &str) -> String {
    challenge
        .chars()
        .filter_map(|c| if c.is_ascii_digit() { Some(c) } else { SHIFT_DIGITS.iter().find(|(s, _)| *s == c).map(|(_, d)| *d) })
        .collect()
}

pub fn check(challenge: &str, typed: &str) -> bool {
    let a = answer(challenge);
    !a.is_empty() && typed.trim() == a
}

/// Admin level of the current run.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Level {
    #[default]
    None,
    /// admin Settings only
    Basic,
    /// everything, including Library and Classification
    Full,
}

/// FNV-1a 64 of the basic-level password (so the password itself is not in the code).
const BASIC_HASH: u64 = 0xe5cd_e7fd_da32_8454;

fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

/// Level reached by a typed password (the user name is checked by the caller).
pub fn level(challenge: &str, typed: &str) -> Level {
    if check(challenge, typed) {
        Level::Full
    } else if fnv1a(typed.trim()) == BASIC_HASH {
        Level::Basic
    } else {
        Level::None
    }
}

/// Random numbers from the standard library (no extra crate): a randomly keyed SipHash of time and a counter.
fn rnd() -> u64 {
    static N: AtomicU64 = AtomicU64::new(0);
    let mut h = RandomState::new().build_hasher();
    h.write_u64(N.fetch_add(1, Ordering::Relaxed));
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    h.finish()
}

fn pick(set: &str) -> char {
    let v: Vec<char> = set.chars().collect();
    v[(rnd() % v.len() as u64) as usize]
}

/// 10 random characters whose answer has MIN_DIGITS..=MAX_DIGITS digits.
pub fn new_challenge() -> String {
    let symbols: String = SHIFT_DIGITS.iter().map(|(s, _)| *s).collect();
    loop {
        let s: String = (0..LEN)
            .map(|_| match rnd() % 10 {
                0..=2 => pick(DIGITS),
                3..=4 => pick(&symbols),
                5..=8 => pick(LETTERS),
                _ => pick(OTHER),
            })
            .collect();
        let n = answer(&s).len();
        if (MIN_DIGITS..=MAX_DIGITS).contains(&n) {
            return s;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_of_the_plant() {
        assert_eq!(answer("2Y$3V*-F-1"), "24381");
        assert!(check("2Y$3V*-F-1", " 24381 "));
        assert!(!check("2Y$3V*-F-1", "2431"));
        assert_eq!(answer("!@#$%^&*()"), "1234567890");
        assert_eq!(answer("Ab-_=+?:;."), "");
        assert!(!check("Ab-_=+?:;.", ""));
    }

    #[test]
    fn levels() {
        let c = "2Y$3V*-F-1";
        assert_eq!(level(c, "24381"), Level::Full);
        assert_eq!(level(c, " admin "), Level::Basic);
        assert_eq!(level(c, "Admin"), Level::None);
        assert_eq!(level(c, "admin1"), Level::None);
        assert_eq!(level(c, ""), Level::None);
        // a challenge without digits never gives Full, even for an empty answer
        assert_eq!(level("Ab-_=+?:;.", ""), Level::None);
    }

    #[test]
    fn challenges_are_valid_and_differ() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..2000 {
            let c = new_challenge();
            assert_eq!(c.chars().count(), LEN);
            let n = answer(&c).len();
            assert!((MIN_DIGITS..=MAX_DIGITS).contains(&n), "{c}");
            assert!(!c.chars().any(|x| "OoIl".contains(x)), "{c}");
            seen.insert(c);
        }
        assert!(seen.len() > 1990);
    }
}
