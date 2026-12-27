//! A minimal XML element tree for the pain readers (pain.001 listings,
//! pain.002 reports): local names, trimmed text, attributes. Also the
//! charset of a bank's XML document ([`to_utf8`]), for these and camt.

use std::borrow::Cow;

use encoding_rs::{Encoding, ISO_8859_15, UTF_8, WINDOWS_1252};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

/// The document as UTF-8, the only charset the XML reader takes.
///
/// Bytes that are valid UTF-8 are returned unchanged whatever the XML
/// declaration says: a wrong label must not garble names. Other bytes are
/// read in the declared charset if it is one of ISO-8859-1 (seen live in a
/// camt.052), ISO-8859-15 and Windows-1252. Any other declared charset is
/// an error, as guessing would garble text silently. Without a declared
/// charset, or with UTF-8, the document is returned unchanged and the
/// reader reports the bad bytes.
pub(crate) fn to_utf8(xml: &[u8]) -> std::result::Result<Cow<'_, [u8]>, String> {
    if std::str::from_utf8(xml).is_ok() {
        return Ok(Cow::Borrowed(xml));
    }
    let declared = xml
        .strip_prefix(b"<?xml")
        .and_then(|rest| rest.split(|&b| b == b'>').next())
        .and_then(|declaration| {
            let at = declaration.windows(8).position(|w| w == b"encoding")?;
            declaration[at + 8..]
                .split(|&b| b == b'"' || b == b'\'')
                .nth(1)
        });
    let Some(label) = declared else {
        return Ok(Cow::Borrowed(xml));
    };
    match Encoding::for_label(label) {
        Some(charset) if charset == UTF_8 => Ok(Cow::Borrowed(xml)),
        // `for_label` maps ISO-8859-1 to its superset Windows-1252. Both
        // charsets are single-byte: every byte decodes, and none above 0x7F
        // becomes markup.
        Some(charset) if charset == WINDOWS_1252 || charset == ISO_8859_15 => {
            let (text, _) = charset.decode_without_bom_handling(xml);
            Ok(Cow::Owned(text.into_owned().into_bytes()))
        }
        _ => Err(format!(
            "unsupported charset \"{}\"",
            label[..label.len().min(40)].escape_ascii()
        )),
    }
}

/// A minimal element tree: local names, trimmed text, attributes by
/// local name.
#[derive(Debug, Default)]
pub(crate) struct Node {
    pub name: String,
    pub text: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

impl Node {
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn children<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// The value of attribute `name` (local name; `xmlns` for the default
    /// namespace).
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn text_at(&self, path: &[&str]) -> Option<&str> {
        let mut n = self;
        for p in path {
            n = n.child(p)?;
        }
        Some(n.text.as_str()).filter(|t| !t.is_empty())
    }

    pub fn parse(xml: &[u8]) -> std::result::Result<Node, String> {
        let xml = to_utf8(xml)?;
        let mut reader = Reader::from_reader(xml.as_ref());
        let mut buf = Vec::new();
        let mut stack: Vec<Node> = Vec::new();
        let mut root: Option<Node> = None;
        let at = |r: &Reader<&[u8]>| r.error_position();
        loop {
            let event = reader
                .read_event_into(&mut buf)
                .map_err(|e| format!("XML error at byte {}: {e}", at(&reader)))?;
            match event {
                Event::Start(e) => stack.push(Node {
                    name: local_name(e.name().as_ref()),
                    attrs: attributes(&e)?,
                    ..Node::default()
                }),
                Event::Empty(e) => {
                    let node = Node {
                        name: local_name(e.name().as_ref()),
                        attrs: attributes(&e)?,
                        ..Node::default()
                    };
                    attach(&mut stack, &mut root, node)?;
                }
                Event::End(_) => {
                    let mut node = stack.pop().ok_or("unbalanced end tag")?;
                    node.text = node.text.trim().to_string();
                    attach(&mut stack, &mut root, node)?;
                }
                Event::Text(t) => {
                    let s = t.decode().map_err(|e| format!("bad text: {e}"))?;
                    if let Some(n) = stack.last_mut() {
                        n.text.push_str(&s);
                    }
                }
                Event::CData(t) => {
                    if let Some(n) = stack.last_mut() {
                        n.text.push_str(&String::from_utf8_lossy(&t));
                    }
                }
                Event::GeneralRef(r) => {
                    let name = r.decode().map_err(|e| format!("bad reference: {e}"))?;
                    let resolved = match r
                        .resolve_char_ref()
                        .map_err(|e| format!("bad reference &{name};: {e}"))?
                    {
                        Some(c) => c.to_string(),
                        None => quick_xml::escape::resolve_predefined_entity(&name)
                            .ok_or_else(|| format!("unknown entity &{name};"))?
                            .to_string(),
                    };
                    if let Some(n) = stack.last_mut() {
                        n.text.push_str(&resolved);
                    }
                }
                Event::Eof => break,
                _ => {}
            }
            buf.clear();
        }
        if !stack.is_empty() {
            return Err("document ends inside an element".into());
        }
        root.ok_or_else(|| "empty document".into())
    }
}

fn attach(
    stack: &mut [Node],
    root: &mut Option<Node>,
    node: Node,
) -> std::result::Result<(), String> {
    match stack.last_mut() {
        Some(parent) => parent.children.push(node),
        None if root.is_none() => *root = Some(node),
        None => return Err("more than one root element".into()),
    }
    Ok(())
}

fn local_name(qname: &[u8]) -> String {
    let s = String::from_utf8_lossy(qname);
    match s.rsplit_once(':') {
        Some((_, local)) => local.to_string(),
        None => s.into_owned(),
    }
}

fn attributes(e: &BytesStart<'_>) -> std::result::Result<Vec<(String, String)>, String> {
    e.attributes()
        .map(|a| {
            let a = a.map_err(|e| format!("bad attribute: {e}"))?;
            let value = a
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map_err(|e| format!("bad attribute value: {e}"))?;
            let key = a.key.as_ref();
            let name = if key == b"xmlns" {
                "xmlns".to_string()
            } else {
                local_name(key)
            };
            Ok((name, value.into_owned()))
        })
        .collect()
}
