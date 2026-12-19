//! The [`Secret`] wrapper for tokens (spec 10.1, ADR 0010).
//!
//! A secret never prints itself and wipes its memory on drop. The only way to
//! read it is the explicit [`Secret::expose`].

use std::fmt;

use zeroize::Zeroizing;

/// A secret string (for example a Paperless API token).
///
/// `Debug` and `Display` print a fixed placeholder. There is deliberately no
/// `Serialize` implementation, so a secret cannot end up in JSON output or in a
/// manifest by accident.
#[derive(Clone)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    /// Wraps a value. The input string is moved, not copied.
    pub fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }

    /// Returns the secret value. Callers must not log or store the result.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Whether the secret is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANARY: &str = "canary-token-0123456789";

    #[test]
    fn debug_and_display_never_show_the_value() {
        let s = Secret::new(CANARY);
        assert!(!format!("{s:?}").contains(CANARY));
        assert!(!format!("{s}").contains(CANARY));
        assert!(!format!("{:#?}", Some(&s)).contains(CANARY));
    }

    #[test]
    fn expose_returns_the_value() {
        assert_eq!(Secret::new(CANARY).expose(), CANARY);
        assert!(Secret::new("").is_empty());
    }

    #[test]
    fn clone_is_independent() {
        let a = Secret::new(CANARY);
        let b = a.clone();
        drop(a);
        assert_eq!(b.expose(), CANARY);
    }
}
