//! Session identifiers: ULIDs in lowercase Crockford base32 (Appendix A.1).

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{Error, Result};

const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// A validated session ID: 26 characters of `[0-9a-hjkmnp-tv-z]`.
///
/// Because the ID names a directory, [`SessionId::parse`] is the only way to turn
/// untrusted text into one; path separators and dots can never pass.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(String);

impl SessionId {
    /// Generates a new ID from the current time and OS randomness.
    pub fn generate() -> Result<Self> {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis())
            & ((1u128 << 48) - 1);
        let mut rnd = [0u8; 10];
        getrandom::fill(&mut rnd).map_err(|e| {
            Error::storage(
                "reading OS randomness",
                std::io::Error::other(e.to_string()),
            )
        })?;
        // 48 bits of time, 80 bits of randomness.
        let rand80 = rnd.iter().fold(0u128, |acc, b| (acc << 8) | u128::from(*b));
        let value = (millis << 80) | rand80;
        Ok(Self::from_u128(value))
    }

    fn from_u128(value: u128) -> Self {
        let mut out = [0u8; 26];
        for (i, slot) in out.iter_mut().enumerate() {
            let shift = 5 * (25 - i);
            *slot = ALPHABET[((value >> shift) & 0x1F) as usize];
        }
        SessionId(String::from_utf8_lossy(&out).into_owned())
    }

    /// Validates `text` against the grammar `^[0-9a-hjkmnp-tv-z]{26}$`.
    ///
    /// # Errors
    /// [`Error::Usage`] for anything else.
    pub fn parse(text: &str) -> Result<Self> {
        let ok = text.len() == 26 && text.bytes().all(|b| ALPHABET.contains(&b));
        if ok {
            Ok(SessionId(text.to_string()))
        } else {
            Err(Error::Usage("malformed session ID".to_string()))
        }
    }

    /// The ID as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for SessionId {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for SessionId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        SessionId::parse(&text).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_ids_match_the_grammar_and_sort_by_time() {
        let a = SessionId::generate().unwrap();
        assert_eq!(a.as_str().len(), 26);
        assert!(SessionId::parse(a.as_str()).is_ok());
        std::thread::sleep(std::time::Duration::from_millis(3));
        let b = SessionId::generate().unwrap();
        assert!(a < b, "{a} < {b}");
        assert_ne!(a, b);
    }

    #[test]
    fn first_character_is_at_most_seven() {
        // 128 bits do not fill 26 base32 digits; the top digit holds 3 bits.
        for _ in 0..50 {
            let id = SessionId::generate().unwrap();
            assert!(id.as_str().as_bytes()[0] <= b'7');
        }
    }

    #[test]
    fn rejects_everything_else() {
        for bad in [
            "",
            "01jf5k8x3c9m2q7r4t6v8w0yz",   // 25
            "01jf5k8x3c9m2q7r4t6v8w0yzbb", // 27
            "01JF5K8X3C9M2Q7R4T6V8W0YZB",  // upper case
            "01jf5k8x3c9m2q7r4t6v8w0yzi",  // i
            "01jf5k8x3c9m2q7r4t6v8w0yzl",  // l
            "01jf5k8x3c9m2q7r4t6v8w0yzo",  // o
            "01jf5k8x3c9m2q7r4t6v8w0yzu",  // u
            "../../../../etc/passwd/xxxx",
            "01jf5k8x3c9m2q7r4t6v8w0y/b",
            "01jf5k8x3c9m2q7r4t6v8w0y.b",
        ] {
            assert!(SessionId::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn serde_round_trip_validates() {
        let id = SessionId::generate().unwrap();
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(serde_json::from_str::<SessionId>(&json).unwrap(), id);
        assert!(serde_json::from_str::<SessionId>("\"../x\"").is_err());
    }
}
