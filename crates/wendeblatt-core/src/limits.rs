//! Safety limits for untrusted input (spec 7.4, ADR 0008).

use serde::{Deserialize, Serialize};

/// Caps applied to data that comes from the scanner.
///
/// The defaults are the initial values of ADR 0008; they can be tuned in the
/// `[limits]` table of the configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    /// Maximum size of an eSCL XML response in bytes (default 1 MiB).
    pub max_xml_bytes: u64,
    /// Maximum size of one page file in bytes (default 64 MiB).
    pub max_page_bytes: u64,
    /// Maximum number of pixels of one page (default 64 million: A4 at 600 dpi in
    /// colour is 35 million, US legal at 600 dpi 43 million).
    pub max_pixels: u64,
    /// Maximum number of pages in one pass (default 500).
    pub max_pages_per_pass: u32,
}

/// Default pixel limit, see [`Limits::max_pixels`].
const MAX_PIXELS_DEFAULT: u64 = 64_000_000;
/// Highest value a configuration may set. Blank detection decodes at reduced scale,
/// so memory does not grow with this value for baseline JPEGs; the cap keeps the PDF
/// readers and Paperless (which decode full pages) within reason.
const MAX_PIXELS_CEILING: u64 = 150_000_000;

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_xml_bytes: 1 << 20,
            max_page_bytes: 64 << 20,
            max_pixels: MAX_PIXELS_DEFAULT,
            max_pages_per_pass: 500,
        }
    }
}

impl Limits {
    /// Validates that every value lies in its documented range
    /// (ADR 0011 appendix). Returns the offending key and its range on failure.
    pub fn validate(&self) -> std::result::Result<(), String> {
        fn check(key: &str, v: u64, lo: u64, hi: u64) -> std::result::Result<(), String> {
            if (lo..=hi).contains(&v) {
                Ok(())
            } else {
                Err(format!("limits.{key} = {v} is outside {lo}..={hi}"))
            }
        }
        check("max_xml_bytes", self.max_xml_bytes, 1 << 10, 4 << 20)?;
        check("max_page_bytes", self.max_page_bytes, 64 << 10, 256 << 20)?;
        check("max_pixels", self.max_pixels, 1_000_000, MAX_PIXELS_CEILING)?;
        check(
            "max_pages_per_pass",
            u64::from(self.max_pages_per_pass),
            1,
            2000,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_pixel_limit_admits_a4_at_600_dpi_but_not_much_more() {
        let l = Limits::default();
        assert!(l.validate().is_ok());
        assert!(l.max_pixels >= 4960 * 7016, "A4, 600 dpi");
        assert!(l.max_pixels <= 64_000_000);
    }

    #[test]
    fn the_configurable_pixel_ceiling_is_enforced() {
        let l = Limits {
            max_pixels: 150_000_001,
            ..Limits::default()
        };
        assert!(l.validate().unwrap_err().contains("max_pixels"));
    }
}
