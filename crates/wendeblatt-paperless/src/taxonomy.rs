//! Correspondents, document types and tags: the data model, name resolution and the
//! on-disk cache (spec 8 and 10.4, ADR 0011).
//!
//! The cache holds names of the user's correspondents and tags, which is sensitive
//! metadata: `<store root>/taxonomy/<server>.json`, mode `0600` in a `0700`
//! directory, with an expiry. It never lives in the config.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use wendeblatt_core::private::{ensure_private_dir, write_private_atomic};

use crate::error::PaperlessError;

/// How long a cached taxonomy is used before it is fetched again.
pub const CACHE_TTL: time::Duration = time::Duration::hours(24);

/// One correspondent, document type or tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// Paperless ID.
    pub id: u64,
    /// Display name.
    pub name: String,
}

/// The kinds of objects a document can be filed under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Correspondent.
    Correspondent,
    /// Document type.
    DocumentType,
    /// Tag.
    Tag,
}

impl Kind {
    /// The API path segment.
    pub fn endpoint(self) -> &'static str {
        match self {
            Kind::Correspondent => "correspondents",
            Kind::DocumentType => "document_types",
            Kind::Tag => "tags",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Kind::Correspondent => "correspondent",
            Kind::DocumentType => "document type",
            Kind::Tag => "tag",
        }
    }
}

/// The three lists, with the time they were fetched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Taxonomy {
    /// Server name the data belongs to.
    pub server: String,
    /// When it was fetched (RFC 3339).
    #[serde(with = "time::serde::rfc3339")]
    pub fetched_at: OffsetDateTime,
    /// Correspondents.
    pub correspondents: Vec<Item>,
    /// Document types.
    pub document_types: Vec<Item>,
    /// Tags.
    pub tags: Vec<Item>,
}

impl Taxonomy {
    /// The list of one kind.
    pub fn items(&self, kind: Kind) -> &[Item] {
        match kind {
            Kind::Correspondent => &self.correspondents,
            Kind::DocumentType => &self.document_types,
            Kind::Tag => &self.tags,
        }
    }

    /// Resolves a name to an ID: an exact (case-sensitive) match wins; otherwise the
    /// name is matched ignoring case.
    ///
    /// # Errors
    /// [`PaperlessError::Lookup`] if no item or several items match; the message
    /// lists the matches so the user can pass the numeric ID instead.
    pub fn resolve(&self, kind: Kind, name: &str) -> Result<u64, PaperlessError> {
        let trimmed = name.trim();
        let exact: Vec<&Item> = self
            .items(kind)
            .iter()
            .filter(|i| i.name == trimmed)
            .collect();
        let wanted = trimmed.to_lowercase();
        let hits: Vec<&Item> = if exact.len() == 1 {
            exact
        } else {
            self.items(kind)
                .iter()
                .filter(|i| i.name.to_lowercase() == wanted)
                .collect()
        };
        match hits.as_slice() {
            [one] => Ok(one.id),
            [] => Err(PaperlessError::Lookup(format!(
                "no {} named {name:?} on the server (names are matched exactly, ignoring case); \
                 pass the numeric ID instead",
                kind.label()
            ))),
            many => Err(PaperlessError::Lookup(format!(
                "several {}s are named {name:?} (IDs {}); pass the numeric ID",
                kind.label(),
                many.iter()
                    .map(|i| i.id.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
        }
    }
}

/// The cache directory (`<store root>/taxonomy`).
#[derive(Debug, Clone)]
pub struct TaxonomyCache {
    dir: PathBuf,
}

impl TaxonomyCache {
    /// A cache in `dir` (created on first write).
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn file(&self, server: &str) -> PathBuf {
        self.dir.join(format!("{server}.json"))
    }

    /// The cached taxonomy of `server`, if present, readable and younger than
    /// [`CACHE_TTL`]. Every problem reads as "no cache".
    pub fn load(&self, server: &str, now: OffsetDateTime) -> Option<Taxonomy> {
        let text = std::fs::read_to_string(self.file(server)).ok()?;
        let tax: Taxonomy = serde_json::from_str(&text).ok()?;
        (tax.server == server && now - tax.fetched_at < CACHE_TTL && tax.fetched_at <= now)
            .then_some(tax)
    }

    /// Stores a taxonomy (mode `0600`, atomic).
    ///
    /// # Errors
    /// [`PaperlessError::Core`] for storage errors.
    pub fn store(&self, tax: &Taxonomy) -> Result<(), PaperlessError> {
        ensure_private_dir(&self.dir)?;
        let json = serde_json::to_vec(tax).map_err(|e| {
            PaperlessError::Core(wendeblatt_core::Error::Corrupt {
                path: "taxonomy.json".into(),
                message: e.to_string(),
            })
        })?;
        write_private_atomic(&self.file(&tax.server), &json)?;
        Ok(())
    }

    /// Removes the cache of `server` (a missing file is fine).
    pub fn remove(&self, server: &str) {
        let _ = std::fs::remove_file(self.file(server));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tax(now: OffsetDateTime) -> Taxonomy {
        Taxonomy {
            server: "home".into(),
            fetched_at: now,
            correspondents: vec![
                Item {
                    id: 1,
                    name: "Stadtwerke".into(),
                },
                Item {
                    id: 2,
                    name: "Finanzamt".into(),
                },
            ],
            document_types: vec![Item {
                id: 4,
                name: "Invoice".into(),
            }],
            tags: vec![
                Item {
                    id: 7,
                    name: "Tax".into(),
                },
                Item {
                    id: 8,
                    name: "tax".into(),
                },
            ],
        }
    }

    #[test]
    fn names_resolve_case_insensitively_and_ambiguity_is_an_error() {
        let t = tax(OffsetDateTime::UNIX_EPOCH);
        assert_eq!(t.resolve(Kind::Correspondent, " finanzamt ").unwrap(), 2);
        assert_eq!(t.resolve(Kind::DocumentType, "INVOICE").unwrap(), 4);
        let e = t.resolve(Kind::Tag, "TAX").unwrap_err().to_string();
        assert!(e.contains("7, 8"), "{e}");
        // CRW-11: the exact spelling wins over the case-insensitive match.
        assert_eq!(t.resolve(Kind::Tag, "Tax").unwrap(), 7);
        assert_eq!(t.resolve(Kind::Tag, "tax").unwrap(), 8);
        let e = t.resolve(Kind::Tag, "nope").unwrap_err().to_string();
        assert!(e.contains("numeric ID"), "{e}");
    }

    #[test]
    fn the_cache_is_private_and_expires() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let cache = TaxonomyCache::new(dir.path().join("taxonomy"));
        let now = OffsetDateTime::now_utc();
        cache.store(&tax(now)).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(cache.dir()), 0o700);
        assert_eq!(mode(&dir.path().join("taxonomy/home.json")), 0o600);
        assert!(cache.load("home", now + time::Duration::hours(1)).is_some());
        assert!(
            cache
                .load("home", now + time::Duration::hours(25))
                .is_none()
        );
        assert!(cache.load("other", now).is_none());
        cache.remove("home");
        assert!(cache.load("home", now).is_none());
    }
}
