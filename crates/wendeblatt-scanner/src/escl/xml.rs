//! eSCL XML: a small, hardened parser and the `ScanSettings` builder.
//!
//! Scanner XML is untrusted (spec 7.4, ADR 0008). The parser:
//! * refuses documents larger than `Limits::max_xml_bytes`,
//! * refuses any `<!DOCTYPE ...>` (so there is no DTD and no entity expansion),
//! * resolves only the five predefined entities and numeric character references,
//! * caps nesting depth and node count,
//! * ignores namespace prefixes (eSCL devices use varying prefixes) and matches on
//!   local names.

use std::fmt::Write;

use quick_xml::Reader;
use quick_xml::events::Event;
use wendeblatt_core::Limits;
use wendeblatt_core::text::printable;

use crate::{Capabilities, ScanParams, ScannerError};

const MAX_DEPTH: usize = 24;
const MAX_NODES: usize = 20_000;

/// A parsed element: local name, concatenated text and children.
#[derive(Debug, Default, Clone)]
pub(crate) struct Node {
    pub name: String,
    text: String,
    pub children: Vec<Node>,
}

impl Node {
    /// First direct child with this local name.
    pub(crate) fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    /// All direct children with this local name.
    pub(crate) fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// Trimmed text of the element.
    pub(crate) fn text(&self) -> &str {
        self.text.trim()
    }

    /// Trimmed text of a direct child.
    pub(crate) fn child_text(&self, name: &str) -> Option<&str> {
        self.child(name).map(Node::text).filter(|t| !t.is_empty())
    }
}

/// A protocol error. The message may quote the document, so it is made printable
/// first (CRV-08).
fn protocol(message: impl Into<String>) -> ScannerError {
    ScannerError::Protocol(printable(&message.into(), 200))
}

fn local_name(raw: &str) -> String {
    raw.rsplit(':').next().unwrap_or(raw).to_string()
}

fn resolve_predefined(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => None,
    }
}

/// Parses `bytes` into a tree.
///
/// # Errors
/// [`ScannerError::Protocol`] for oversized, malformed or unsafe documents.
pub(crate) fn parse_document(bytes: &[u8], limits: &Limits) -> Result<Node, ScannerError> {
    if bytes.len() as u64 > limits.max_xml_bytes {
        return Err(protocol("XML response exceeds the size limit"));
    }
    let mut reader = Reader::from_reader(bytes);
    let config = reader.config_mut();
    config.expand_empty_elements = false;
    config.check_end_names = true;

    let mut stack: Vec<Node> = Vec::new();
    let mut root: Option<Node> = None;
    let mut nodes = 0usize;
    loop {
        let event = reader
            .read_event()
            .map_err(|e| protocol(format!("malformed XML: {e}")))?;
        match event {
            Event::Start(e) => {
                nodes += 1;
                if nodes > MAX_NODES || stack.len() >= MAX_DEPTH {
                    return Err(protocol("XML document is too large or too deeply nested"));
                }
                if root.is_some() && stack.is_empty() {
                    return Err(protocol("XML has more than one root element"));
                }
                stack.push(Node {
                    name: local_name(e.name().as_ref()),
                    ..Node::default()
                });
            }
            Event::Empty(e) => {
                nodes += 1;
                if nodes > MAX_NODES || stack.len() >= MAX_DEPTH {
                    return Err(protocol("XML document is too large or too deeply nested"));
                }
                let node = Node {
                    name: local_name(e.name().as_ref()),
                    ..Node::default()
                };
                match stack.last_mut() {
                    Some(parent) => parent.children.push(node),
                    None if root.is_none() => root = Some(node),
                    None => return Err(protocol("XML has more than one root element")),
                }
            }
            Event::End(_) => {
                let node = stack
                    .pop()
                    .ok_or_else(|| protocol("unbalanced XML end tag"))?;
                match stack.last_mut() {
                    Some(parent) => parent.children.push(node),
                    None => root = Some(node),
                }
            }
            Event::Text(t) => {
                let text = t.xml10_content();
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&text);
                } else if !text.trim().is_empty() {
                    return Err(protocol("text outside the XML root element"));
                }
            }
            Event::CData(t) => {
                let text = t.xml10_content();
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&text);
                }
            }
            Event::GeneralRef(r) => {
                let top = stack
                    .last_mut()
                    .ok_or_else(|| protocol("entity reference outside the XML root element"))?;
                if let Some(c) = r
                    .resolve_char_ref()
                    .map_err(|e| protocol(format!("bad character reference: {e}")))?
                {
                    top.text.push(c);
                } else {
                    let c = resolve_predefined(&r)
                        .ok_or_else(|| protocol("custom XML entities are not allowed"))?;
                    top.text.push(c);
                }
            }
            Event::DocType(_) => return Err(protocol("XML DOCTYPE is not allowed")),
            Event::Decl(_) | Event::PI(_) | Event::Comment(_) => {}
            Event::Eof => break,
        }
    }
    if !stack.is_empty() {
        return Err(protocol("XML ended inside an element"));
    }
    root.ok_or_else(|| protocol("XML has no root element"))
}

/// Strips `uuid:` and `urn:uuid:` prefixes and lowercases.
fn normalise_uuid(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    lower
        .strip_prefix("urn:uuid:")
        .or_else(|| lower.strip_prefix("uuid:"))
        .unwrap_or(&lower)
        .to_string()
}

fn parse_u32(node: Option<&Node>) -> Option<u32> {
    node.and_then(|n| n.text().parse::<u32>().ok())
}

/// Resolutions commonly offered; used to turn a `ResolutionRange` into a list.
const STANDARD_DPI: [u32; 11] = [50, 75, 100, 150, 200, 240, 300, 400, 600, 1200, 2400];

fn resolutions_of(profile: &Node, out: &mut Vec<u32>) {
    let Some(supported) = profile.child("SupportedResolutions") else {
        return;
    };
    if let Some(discrete) = supported.child("DiscreteResolutions") {
        for r in discrete.children_named("DiscreteResolution") {
            let x = parse_u32(r.child("XResolution"));
            let y = parse_u32(r.child("YResolution"));
            if let (Some(x), Some(y)) = (x, y)
                && x == y
            {
                out.push(x);
            }
        }
    }
    if let Some(range) = supported.child("ResolutionRange")
        && let Some(x) = range.child("XResolutionRange")
    {
        let min = parse_u32(x.child("Min")).unwrap_or(0);
        let max = parse_u32(x.child("Max")).unwrap_or(0);
        let step = parse_u32(x.child("Step")).unwrap_or(0);
        if min > 0 && max >= min {
            let mut candidates: Vec<u32> = STANDARD_DPI.to_vec();
            candidates.push(min);
            candidates.push(max);
            for dpi in candidates {
                let aligned = step == 0 || (dpi >= min && (dpi - min).is_multiple_of(step));
                if (min..=max).contains(&dpi) && aligned {
                    out.push(dpi);
                }
            }
        }
    }
}

fn push_unique<T: PartialEq>(list: &mut Vec<T>, value: T) {
    if !list.contains(&value) {
        list.push(value);
    }
}

/// Parses a `ScannerCapabilities` document into the capability model.
///
/// # Errors
/// [`ScannerError::Protocol`] if the document is not a `ScannerCapabilities`.
pub(crate) fn parse_capabilities(
    bytes: &[u8],
    limits: &Limits,
) -> Result<Capabilities, ScannerError> {
    let root = parse_document(bytes, limits)?;
    if root.name != "ScannerCapabilities" {
        return Err(protocol(format!(
            "expected ScannerCapabilities, got {}",
            printable(&root.name, 40)
        )));
    }
    let mut caps = Capabilities {
        uuid: root.child_text("UUID").map(normalise_uuid),
        make_and_model: root.child_text("MakeAndModel").map(|s| printable(s, 80)),
        ..Capabilities::default()
    };
    let adf = root.child("Adf");
    caps.has_feeder = adf.is_some();
    let input = adf.and_then(|a| {
        a.child("AdfSimplexInputCaps")
            .or_else(|| a.child("AdfDuplexInputCaps"))
    });
    let Some(input) = input else {
        return Ok(caps);
    };
    if let (Some(w), Some(h)) = (
        parse_u32(input.child("MaxWidth")),
        parse_u32(input.child("MaxHeight")),
    ) && w > 0
        && h > 0
    {
        caps.max_region = Some((w, h));
    }
    if let Some(profiles) = input.child("SettingProfiles") {
        for profile in profiles.children_named("SettingProfile") {
            if let Some(modes) = profile.child("ColorModes") {
                for mode in modes.children_named("ColorMode") {
                    let mapped = match mode.text() {
                        "RGB24" | "RGB48" => Some("color"),
                        "Grayscale8" | "Grayscale16" => Some("greyscale"),
                        "BlackAndWhite1" => Some("bw"),
                        _ => None,
                    };
                    if let Some(m) = mapped {
                        push_unique(&mut caps.color_modes, m.to_string());
                    }
                }
            }
            if let Some(formats) = profile.child("DocumentFormats") {
                for f in formats
                    .children
                    .iter()
                    .filter(|c| c.name == "DocumentFormat" || c.name == "DocumentFormatExt")
                {
                    let text = f.text();
                    if !text.is_empty() && text.len() <= 64 {
                        push_unique(&mut caps.document_formats, printable(text, 64));
                    }
                }
            }
            resolutions_of(profile, &mut caps.resolutions_dpi);
        }
    }
    caps.resolutions_dpi.sort_unstable();
    caps.resolutions_dpi.dedup();
    Ok(caps)
}

/// One job entry of `ScannerStatus`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct JobInfo {
    pub uri: Option<String>,
    pub uuid: Option<String>,
    pub state: Option<String>,
}

/// The parts of `ScannerStatus` that the end-of-pass rule needs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct StatusInfo {
    pub adf_state: Option<String>,
    pub jobs: Vec<JobInfo>,
}

/// Parses a `ScannerStatus` document.
///
/// # Errors
/// [`ScannerError::Protocol`] if the document is not a `ScannerStatus`.
pub(crate) fn parse_status(bytes: &[u8], limits: &Limits) -> Result<StatusInfo, ScannerError> {
    let root = parse_document(bytes, limits)?;
    if root.name != "ScannerStatus" {
        return Err(protocol(format!(
            "expected ScannerStatus, got {}",
            printable(&root.name, 40)
        )));
    }
    let mut info = StatusInfo {
        adf_state: root.child_text("AdfState").map(str::to_string),
        jobs: Vec::new(),
    };
    if let Some(jobs) = root.child("Jobs") {
        for job in jobs.children_named("JobInfo") {
            info.jobs.push(JobInfo {
                uri: job.child_text("JobUri").map(str::to_string),
                uuid: job.child_text("JobUuid").map(normalise_uuid),
                state: job.child_text("JobState").map(str::to_string),
            });
        }
    }
    Ok(info)
}

/// Builds the `ScanSettings` document for a feeder job: input source, region in
/// 1/300 inch, JPEG, resolution and colour mode. B/W is requested as 8-bit
/// greyscale; the client thresholds it when the PDF is built.
pub(crate) fn build_scan_settings(params: &ScanParams, region: Option<(u32, u32)>) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <scan:ScanSettings xmlns:scan=\"http://schemas.hp.com/imaging/escl/2011/05/03\" \
         xmlns:pwg=\"http://www.pwg.org/schemas/2010/12/sm\">\n\
         <pwg:Version>2.0</pwg:Version>\n",
    );
    if let Some((w, h)) = region {
        let _ = write!(
            xml,
            "<pwg:ScanRegions><pwg:ScanRegion>\
             <pwg:ContentRegionUnits>escl:ThreeHundredthsOfInches</pwg:ContentRegionUnits>\
             <pwg:Height>{h}</pwg:Height><pwg:Width>{w}</pwg:Width>\
             <pwg:XOffset>0</pwg:XOffset><pwg:YOffset>0</pwg:YOffset>\
             </pwg:ScanRegion></pwg:ScanRegions>"
        );
    }
    let color = if params.color { "RGB24" } else { "Grayscale8" };
    let _ = write!(
        xml,
        "<pwg:InputSource>Feeder</pwg:InputSource>\n\
         <scan:ColorMode>{color}</scan:ColorMode>\n\
         <scan:XResolution>{dpi}</scan:XResolution>\n\
         <scan:YResolution>{dpi}</scan:YResolution>\n\
         <pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat>\n\
         </scan:ScanSettings>\n",
        dpi = params.resolution_dpi
    );
    xml
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<scan:ScannerCapabilities xmlns:pwg="http://www.pwg.org/schemas/2010/12/sm"
    xmlns:scan="http://schemas.hp.com/imaging/escl/2011/05/03">
  <pwg:Version>2.6</pwg:Version>
  <pwg:MakeAndModel>Mock &amp; Co ET-0</pwg:MakeAndModel>
  <scan:UUID>URN:UUID:6D1F0C3E-0000-4000-8000-0123456789AB</scan:UUID>
  <scan:Platen><scan:PlatenInputCaps><scan:MaxWidth>2550</scan:MaxWidth></scan:PlatenInputCaps></scan:Platen>
  <scan:Adf>
    <scan:AdfSimplexInputCaps>
      <scan:MaxWidth>2550</scan:MaxWidth><scan:MaxHeight>4200</scan:MaxHeight>
      <scan:SettingProfiles><scan:SettingProfile>
        <scan:ColorModes><scan:ColorMode>BlackAndWhite1</scan:ColorMode>
          <scan:ColorMode>Grayscale8</scan:ColorMode><scan:ColorMode>RGB24</scan:ColorMode>
        </scan:ColorModes>
        <scan:DocumentFormats><pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat>
          <pwg:DocumentFormat>application/pdf</pwg:DocumentFormat></scan:DocumentFormats>
        <scan:SupportedResolutions><scan:DiscreteResolutions>
          <scan:DiscreteResolution><scan:XResolution>200</scan:XResolution><scan:YResolution>200</scan:YResolution></scan:DiscreteResolution>
          <scan:DiscreteResolution><scan:XResolution>300</scan:XResolution><scan:YResolution>300</scan:YResolution></scan:DiscreteResolution>
          <scan:DiscreteResolution><scan:XResolution>300</scan:XResolution><scan:YResolution>600</scan:YResolution></scan:DiscreteResolution>
        </scan:DiscreteResolutions></scan:SupportedResolutions>
      </scan:SettingProfile></scan:SettingProfiles>
    </scan:AdfSimplexInputCaps>
  </scan:Adf>
</scan:ScannerCapabilities>"#;

    #[test]
    fn parses_capabilities_into_the_model() {
        let caps = parse_capabilities(CAPS.as_bytes(), &Limits::default()).unwrap();
        assert!(caps.has_feeder);
        assert_eq!(
            caps.uuid.as_deref(),
            Some("6d1f0c3e-0000-4000-8000-0123456789ab")
        );
        assert_eq!(caps.make_and_model.as_deref(), Some("Mock & Co ET-0"));
        assert_eq!(caps.max_region, Some((2550, 4200)));
        assert_eq!(caps.resolutions_dpi, vec![200, 300]);
        assert_eq!(caps.color_modes, vec!["bw", "greyscale", "color"]);
        assert!(caps.document_formats.contains(&"image/jpeg".to_string()));
    }

    #[test]
    fn resolution_ranges_become_standard_values() {
        let xml = "<ScannerCapabilities><Adf><AdfSimplexInputCaps><SettingProfiles><SettingProfile>
            <SupportedResolutions><ResolutionRange><XResolutionRange>
              <Min>100</Min><Max>600</Max><Step>100</Step></XResolutionRange></ResolutionRange>
            </SupportedResolutions></SettingProfile></SettingProfiles></AdfSimplexInputCaps></Adf>
            </ScannerCapabilities>";
        let caps = parse_capabilities(xml.as_bytes(), &Limits::default()).unwrap();
        assert_eq!(caps.resolutions_dpi, vec![100, 200, 300, 400, 600]);
    }

    #[test]
    fn no_adf_means_no_feeder() {
        let xml = "<ScannerCapabilities><Platen/></ScannerCapabilities>";
        let caps = parse_capabilities(xml.as_bytes(), &Limits::default()).unwrap();
        assert!(!caps.has_feeder);
    }

    #[test]
    fn rejects_doctype_and_custom_entities() {
        let bomb = r#"<?xml version="1.0"?><!DOCTYPE x [<!ENTITY a "aaaa">]><ScannerStatus>&a;</ScannerStatus>"#;
        let err = parse_status(bomb.as_bytes(), &Limits::default()).unwrap_err();
        assert!(matches!(err, ScannerError::Protocol(m) if m.contains("DOCTYPE")));
        let custom = "<ScannerStatus><AdfState>&xxe;</AdfState></ScannerStatus>";
        let err = parse_status(custom.as_bytes(), &Limits::default()).unwrap_err();
        assert!(matches!(err, ScannerError::Protocol(m) if m.contains("entities")));
    }

    #[test]
    fn rejects_oversized_malformed_and_deep_documents() {
        let limits = Limits {
            max_xml_bytes: 1024,
            ..Limits::default()
        };
        let big = format!("<ScannerStatus>{}</ScannerStatus>", " ".repeat(2000));
        assert!(parse_status(big.as_bytes(), &limits).is_err());
        for bad in [
            "",
            "not xml",
            "<ScannerStatus>",
            "<a></b>",
            "<ScannerStatus/><ScannerStatus/>",
            "text<ScannerStatus/>",
        ] {
            assert!(
                parse_status(bad.as_bytes(), &Limits::default()).is_err(),
                "{bad:?}"
            );
        }
        let deep = format!("{}{}", "<a>".repeat(100), "</a>".repeat(100));
        assert!(parse_document(deep.as_bytes(), &Limits::default()).is_err());
        let wrong = "<Something/>";
        assert!(parse_capabilities(wrong.as_bytes(), &Limits::default()).is_err());
    }

    #[test]
    fn parses_status_with_and_without_jobs() {
        let xml = r#"<scan:ScannerStatus xmlns:scan="x" xmlns:pwg="y">
            <pwg:State>Idle</pwg:State><scan:AdfState>ScannerAdfEmpty</scan:AdfState>
            <scan:Jobs><scan:JobInfo><pwg:JobUri>/eSCL/ScanJobs/AbC</pwg:JobUri>
            <pwg:JobUuid>uuid:AbC</pwg:JobUuid><pwg:JobState>Completed</pwg:JobState>
            </scan:JobInfo></scan:Jobs></scan:ScannerStatus>"#;
        let s = parse_status(xml.as_bytes(), &Limits::default()).unwrap();
        assert_eq!(s.adf_state.as_deref(), Some("ScannerAdfEmpty"));
        assert_eq!(s.jobs.len(), 1);
        assert_eq!(s.jobs[0].state.as_deref(), Some("Completed"));
        assert_eq!(s.jobs[0].uuid.as_deref(), Some("abc"));
        let s = parse_status(b"<ScannerStatus/>", &Limits::default()).unwrap();
        assert!(s.adf_state.is_none() && s.jobs.is_empty());
    }

    #[test]
    fn settings_use_feeder_jpeg_and_region_in_300ths() {
        let params = ScanParams {
            resolution_dpi: 300,
            color: false,
            region: None,
        };
        let xml = build_scan_settings(&params, Some((2550, 4200)));
        assert!(xml.contains("<pwg:InputSource>Feeder</pwg:InputSource>"));
        assert!(xml.contains("<scan:ColorMode>Grayscale8</scan:ColorMode>"));
        assert!(xml.contains("<scan:XResolution>300</scan:XResolution>"));
        assert!(xml.contains("<pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat>"));
        assert!(xml.contains("escl:ThreeHundredthsOfInches"));
        assert!(xml.contains("<pwg:Height>4200</pwg:Height><pwg:Width>2550</pwg:Width>"));
        // The document we produce must itself parse with our parser.
        parse_document(xml.as_bytes(), &Limits::default()).unwrap();
        let colour = build_scan_settings(
            &ScanParams {
                color: true,
                ..params
            },
            None,
        );
        assert!(colour.contains("RGB24") && !colour.contains("ScanRegions"));
    }
    /// CRV-08: device-controlled text never reaches a message with control
    /// characters (terminal escape sequences).
    #[test]
    fn hostile_root_element_names_are_neutralised_in_messages() {
        let limits = Limits::default();
        let hostile = "A\u{1b}]0;pwned\u{7}B\u{202e}C";
        let doc = format!("<{hostile}/>");
        for result in [
            parse_capabilities(doc.as_bytes(), &limits).map(|_| ()),
            parse_status(doc.as_bytes(), &limits).map(|_| ()),
        ] {
            let Err(ScannerError::Protocol(message)) = result else {
                panic!("a foreign root element must be a protocol error");
            };
            assert!(
                !message.chars().any(|c| c.is_control() || c == '\u{202e}'),
                "control characters in {message:?}"
            );
        }
    }

    #[test]
    fn make_and_model_is_printable_and_short() {
        let doc = format!(
            "<ScannerCapabilities><MakeAndModel>Evil\u{1b}[2J\u{7}{}</MakeAndModel></ScannerCapabilities>",
            "x".repeat(500)
        );
        let caps = parse_capabilities(doc.as_bytes(), &Limits::default()).unwrap();
        let model = caps.make_and_model.unwrap();
        assert!(!model.chars().any(char::is_control), "{model:?}");
        assert!(model.chars().count() <= 80);
        assert!(model.starts_with("Evil"));
    }
}
