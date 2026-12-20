use quick_xml::events::{BytesEnd, BytesStart, BytesText, Event};
use quick_xml::Reader;
use std::collections::BTreeMap;

/// Simple DOM-like XML node for painless, reliable GeoServer XML config & OGC request parsing.
#[derive(Debug, Clone, Default)]
pub struct XmlNode {
    pub name: String,
    pub attrs: BTreeMap<String, String>,
    pub text: String,
    pub children: Vec<XmlNode>,
}

impl XmlNode {
    pub fn parse(xml: &str) -> Result<Self, String> {
        let mut reader = Reader::from_str(xml);
        reader.config_mut().trim_text(false);
        let mut stack: Vec<XmlNode> = Vec::new();
        let mut root: Option<XmlNode> = None;
        let mut buf = Vec::new();

        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Start(e)) => {
                    let node = Self::from_start(&e);
                    stack.push(node);
                }
                Ok(Event::Empty(e)) => {
                    let node = Self::from_start(&e);
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(node);
                    } else {
                        root = Some(node);
                    }
                }
                Ok(Event::Text(e)) => {
                    let txt = e
                        .unescape()
                        .map_err(|err| format!("XML text error: {err}"))?
                        .into_owned();
                    if let Some(cur) = stack.last_mut() {
                        cur.text.push_str(&txt);
                    }
                }
                Ok(Event::CData(e)) => {
                    let txt = String::from_utf8_lossy(e.as_ref()).into_owned();
                    if let Some(cur) = stack.last_mut() {
                        cur.text.push_str(&txt);
                    }
                }
                Ok(Event::End(_)) => {
                    if let Some(mut node) = stack.pop() {
                        node.text = node.text.trim().to_string();
                        if let Some(parent) = stack.last_mut() {
                            parent.children.push(node);
                        } else {
                            root = Some(node);
                        }
                    }
                }
                Ok(Event::Eof) => break,
                Err(e) => return Err(format!("XML parse error at {}: {e}", reader.error_position())),
                _ => {}
            }
            buf.clear();
        }
        root.ok_or_else(|| "Empty XML document".to_string())
    }

    fn from_start(e: &BytesStart<'_>) -> Self {
        let raw_name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
        let mut attrs = BTreeMap::new();
        for a in e.attributes().flatten() {
            let k = String::from_utf8_lossy(a.key.as_ref()).into_owned();
            let v = a
                .unescape_value()
                .map(|c| c.into_owned())
                .unwrap_or_else(|_| String::from_utf8_lossy(&a.value).into_owned());
            attrs.insert(k, v);
        }
        Self {
            name: raw_name,
            attrs,
            text: String::new(),
            children: Vec::new(),
        }
    }

    pub fn local_name(&self) -> &str {
        self.name
            .rsplit_once(':')
            .map(|(_, l)| l)
            .unwrap_or(&self.name)
    }

    pub fn child(&self, name: &str) -> Option<&XmlNode> {
        self.children
            .iter()
            .find(|c| c.name == name || c.local_name() == name)
    }

    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a XmlNode> {
        self.children
            .iter()
            .filter(move |c| c.name == name || c.local_name() == name)
    }

    pub fn child_text(&self, name: &str) -> Option<&str> {
        self.child(name)
            .map(|c| c.text.as_str())
            .filter(|s| !s.is_empty())
    }

    pub fn child_text_or(&self, name: &str, default: &str) -> String {
        self.child_text(name).unwrap_or(default).to_string()
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.get(name).map(|s| s.as_str()).or_else(|| {
            self.attrs
                .iter()
                .find(|(k, _)| {
                    k.rsplit_once(':').map(|(_, l)| l).unwrap_or(k) == name
                })
                .map(|(_, v)| v.as_str())
        })
    }
}

pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

pub fn tag(name: &str, value: &str) -> String {
    format!("<{0}>{1}</{0}>", name, xml_escape(value))
}

#[allow(dead_code)]
pub fn _keep_imports(_: (BytesEnd<'_>, BytesText<'_>)) {}
