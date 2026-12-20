//! Sanitised eSCL traces for bug reports and test fixtures (`scanner info --raw`).
//!
//! The documents are re-written element by element: values of identifying elements
//! (serial numbers, UUIDs, URIs, host and address fields) become `REDACTED`, and IPv4
//! addresses, MAC addresses and `.local` host names inside any other text are replaced
//! by neutral placeholders. Structure, element names, attributes and everything else
//! stay, because that is what a trace is for. A document that is not well-formed XML is
//! not passed through: the caller gets an error instead of unsanitised text.

use quick_xml::Reader;
use quick_xml::Writer;
use quick_xml::events::{BytesText, Event};
use wendeblatt_core::Limits;

use crate::ScannerError;

const REDACTED: &str = "REDACTED";

fn is_sensitive(local: &str) -> bool {
    let l = local.to_ascii_lowercase();
    l.contains("serial")
        || l.ends_with("uuid")
        || l.ends_with("uri")
        || l.ends_with("url")
        || l.contains("macaddress")
        || l.contains("ipaddress")
        || l.contains("hostname")
        || l == "deviceid"
        || l == "networkname"
}

fn is_ipv4_char(c: char) -> bool {
    c.is_ascii_digit() || c == '.'
}

fn looks_like_ipv4(token: &str) -> bool {
    let parts: Vec<&str> = token.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()))
}

fn looks_like_mac(token: &str) -> bool {
    let parts: Vec<&str> = token.split([':', '-']).collect();
    parts.len() == 6
        && parts
            .iter()
            .all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Replaces addresses and `.local` names inside free text.
pub(crate) fn scrub_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut token = String::new();
    let flush = |token: &mut String, out: &mut String| {
        if token.is_empty() {
            return;
        }
        if looks_like_ipv4(token) {
            out.push_str("192.0.2.0");
        } else if looks_like_mac(token) {
            out.push_str("00:00:00:00:00:00");
        } else if token.to_ascii_lowercase().ends_with(".local") {
            out.push_str("host.local");
        } else {
            out.push_str(token);
        }
        token.clear();
    };
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == ':' || c == '-' || c == '.' || is_ipv4_char(c) {
            token.push(c);
        } else {
            flush(&mut token, &mut out);
            out.push(c);
        }
    }
    flush(&mut token, &mut out);
    out
}

fn malformed(e: impl std::fmt::Display) -> ScannerError {
    ScannerError::Protocol(format!(
        "the document is not well-formed XML, so it is not written: {e}"
    ))
}

/// Sanitises one eSCL document (see the module documentation).
///
/// # Errors
/// [`ScannerError::Protocol`] for oversized, malformed or unsafe XML (a `DOCTYPE`, for
/// example).
pub fn sanitize_trace(bytes: &[u8], limits: &Limits) -> Result<String, ScannerError> {
    if bytes.len() as u64 > limits.max_xml_bytes {
        return Err(malformed("it exceeds the size limit"));
    }
    let mut reader = Reader::from_reader(bytes);
    let mut writer = Writer::new(Vec::new());
    let mut stack: Vec<String> = Vec::new();
    loop {
        let event = reader.read_event().map_err(malformed)?;
        let sensitive = stack.last().is_some_and(|n| is_sensitive(n));
        let write =
            |writer: &mut Writer<Vec<u8>>, e: Event<'_>| writer.write_event(e).map_err(malformed);
        match event {
            Event::Eof => break,
            Event::DocType(_) => return Err(malformed("it has a DOCTYPE")),
            Event::Start(e) => {
                let name = e
                    .name()
                    .as_ref()
                    .rsplit(':')
                    .next()
                    .unwrap_or_default()
                    .to_string();
                stack.push(name);
                write(&mut writer, Event::Start(e.into_owned()))?;
            }
            Event::End(e) => {
                stack.pop();
                write(&mut writer, Event::End(e.into_owned()))?;
            }
            Event::Text(t) => {
                let raw = t.xml10_content();
                let clean = if sensitive {
                    REDACTED.to_string()
                } else {
                    scrub_text(&raw)
                };
                write(&mut writer, Event::Text(BytesText::new(&clean)))?;
            }
            Event::CData(t) => {
                let raw = t.xml10_content().into_owned();
                let clean = if sensitive {
                    REDACTED.to_string()
                } else {
                    scrub_text(&raw)
                };
                write(&mut writer, Event::Text(BytesText::new(&clean)))?;
            }
            // Comments and processing instructions could carry anything: dropped.
            Event::Comment(_) | Event::PI(_) => {}
            other => write(&mut writer, other.into_owned())?,
        }
    }
    String::from_utf8(writer.into_inner()).map_err(malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = r#"<?xml version="1.0"?>
<!-- 192.0.2.77 secret comment -->
<scan:ScannerCapabilities xmlns:scan="urn:x">
  <scan:MakeAndModel>EPSON ET-0000 Series</scan:MakeAndModel>
  <scan:SerialNumber>X1Y2Z3</scan:SerialNumber>
  <scan:UUID>cfe92100-67c4-11d4-a45f-aabbccddeeff</scan:UUID>
  <scan:AdminURI>http://192.0.2.77/</scan:AdminURI>
  <scan:Note>seen at 192.0.2.77 and 00:11:22:AA:BB:CC, name printer-1.local ok &amp; done</scan:Note>
  <scan:Version>2.6</scan:Version>
  <scan:Jobs><scan:JobInfo><scan:JobUri>/eSCL/ScanJobs/1234</scan:JobUri>
  <scan:JobState>Completed</scan:JobState></scan:JobInfo></scan:Jobs>
</scan:ScannerCapabilities>"#;

    #[test]
    fn identifying_values_are_removed_and_the_structure_stays() {
        let out = sanitize_trace(DOC.as_bytes(), &Limits::default()).unwrap();
        for leaked in [
            "X1Y2Z3",
            "cfe92100",
            "192.0.2.77",
            "00:11:22:AA:BB:CC",
            "printer-1",
            "1234",
            "secret comment",
        ] {
            assert!(!out.contains(leaked), "{leaked} in {out}");
        }
        for kept in [
            "EPSON ET-0000 Series",
            "<scan:SerialNumber>REDACTED</scan:SerialNumber>",
            "<scan:Version>2.6</scan:Version>",
            "Completed",
            "host.local",
            "192.0.2.0",
            "&amp;",
        ] {
            assert!(out.contains(kept), "{kept} missing in {out}");
        }
        // The result is itself valid for the parser the client uses.
        let again = sanitize_trace(out.as_bytes(), &Limits::default()).unwrap();
        assert_eq!(out, again, "sanitising is idempotent");
    }

    #[test]
    fn malformed_or_unsafe_documents_are_refused_not_passed_through() {
        for bad in [
            "<a><b></a>",
            "<!DOCTYPE x [<!ENTITY e 'v'>]><a>&e;</a>",
            "not xml <",
        ] {
            assert!(
                sanitize_trace(bad.as_bytes(), &Limits::default()).is_err(),
                "{bad}"
            );
        }
        let big = vec![b'a'; 2 * 1024 * 1024];
        assert!(sanitize_trace(&big, &Limits::default()).is_err());
    }

    #[test]
    fn free_text_scrubbing() {
        assert_eq!(scrub_text("a 10.1.2.3 b"), "a 192.0.2.0 b");
        assert_eq!(scrub_text("v1.2.3"), "v1.2.3");
        assert_eq!(scrub_text("1.2.3.4.5"), "1.2.3.4.5");
        assert_eq!(scrub_text("aa-bb-cc-dd-ee-ff"), "00:00:00:00:00:00");
    }
}
