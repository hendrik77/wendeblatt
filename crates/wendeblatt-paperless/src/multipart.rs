//! A minimal `multipart/form-data` body that streams the file from disk.
//!
//! The body is a chain of three readers (head with the text fields and the file's
//! part header, the file itself, the closing boundary), so a large PDF is never held
//! in memory. The total length is known in advance and sent as `Content-Length`
//! (no chunked upload: reverse proxies in front of Paperless are happier with it).

use std::fmt::Write as _;
use std::fs::File;
use std::io::{Cursor, Read};

use crate::error::PaperlessError;

/// A multipart body ready to be sent.
pub(crate) struct Multipart {
    /// The `Content-Type` header value, including the boundary.
    pub(crate) content_type: String,
    /// The exact body length in bytes.
    pub(crate) len: u64,
    reader: Box<dyn Read + Send>,
}

impl Multipart {
    /// Builds a body with text `fields` (name, value) followed by the file part
    /// `file_field`. `filename` is reduced to safe ASCII.
    ///
    /// # Errors
    /// [`PaperlessError::Io`] if the file cannot be inspected; core errors for
    /// OS randomness.
    pub(crate) fn new(
        fields: &[(&str, &str)],
        file_field: &str,
        filename: &str,
        mime: &str,
        file: File,
    ) -> Result<Multipart, PaperlessError> {
        let file_len = file
            .metadata()
            .map_err(|e| PaperlessError::Io {
                context: "reading the PDF".into(),
                source: e,
            })?
            .len();
        let boundary = boundary()?;
        let mut head = Vec::new();
        for (name, value) in fields {
            head.extend_from_slice(
                format!(
                    "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n",
                    sanitise(name)
                )
                .as_bytes(),
            );
            head.extend_from_slice(value.as_bytes());
            head.extend_from_slice(b"\r\n");
        }
        head.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\n\
                 Content-Type: {mime}\r\n\r\n",
                sanitise(file_field),
                sanitise(filename)
            )
            .as_bytes(),
        );
        let tail = format!("\r\n--{boundary}--\r\n").into_bytes();
        let len = head.len() as u64 + file_len + tail.len() as u64;
        // `take` pins the length: a file that grows meanwhile cannot corrupt the body.
        let reader = Cursor::new(head)
            .chain(file.take(file_len))
            .chain(Cursor::new(tail));
        Ok(Multipart {
            content_type: format!("multipart/form-data; boundary={boundary}"),
            len,
            reader: Box::new(reader),
        })
    }

    /// Takes the body reader.
    pub(crate) fn into_reader(self) -> Box<dyn Read + Send> {
        self.reader
    }
}

fn boundary() -> Result<String, PaperlessError> {
    let mut rnd = [0u8; 16];
    getrandom::fill(&mut rnd).map_err(|e| PaperlessError::Io {
        context: "reading OS randomness".into(),
        source: std::io::Error::other(e.to_string()),
    })?;
    let hex = rnd.iter().fold(String::new(), |mut acc, b| {
        let _ = write!(acc, "{b:02x}");
        acc
    });
    Ok(format!("wendeblatt-{hex}"))
}

/// Keeps a header parameter to printable ASCII without quotes or backslashes.
fn sanitise(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_graphic() && c != '"' && c != '\\' || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn the_declared_length_matches_the_streamed_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pdf");
        let payload: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        std::fs::File::create(&path)
            .unwrap()
            .write_all(&payload)
            .unwrap();
        let body = Multipart::new(
            &[("title", "Gas bill \u{e4}"), ("tags", "3"), ("tags", "7")],
            "document",
            "a\"b\r\n.pdf",
            "application/pdf",
            File::open(&path).unwrap(),
        )
        .unwrap();
        let declared = body.len;
        let content_type = body.content_type.clone();
        let mut bytes = Vec::new();
        body.into_reader().read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes.len() as u64, declared);
        let boundary = content_type.split("boundary=").nth(1).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.starts_with(&format!("--{boundary}\r\n")));
        assert!(text.ends_with(&format!("\r\n--{boundary}--\r\n")));
        assert_eq!(text.matches("name=\"tags\"").count(), 2);
        assert!(text.contains("filename=\"a_b__.pdf\""), "{text}");
        assert!(
            bytes
                .windows(payload.len())
                .any(|w| w == payload.as_slice())
        );
    }
}
