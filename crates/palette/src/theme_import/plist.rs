use std::collections::BTreeMap;

const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Plist {
    Dict(BTreeMap<String, Plist>),
    Array(Vec<Plist>),
    String(String),
    Number(f64),
    Bool(bool),
    Data,
}

impl Plist {
    pub(super) fn as_dict(&self) -> Option<&BTreeMap<String, Plist>> {
        match self {
            Self::Dict(entries) => Some(entries),
            _ => None,
        }
    }

    pub(super) fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }
}

pub(super) fn parse(source: &str) -> Result<Plist, String> {
    let mut parser = Parser { source, pos: 0 };
    parser.skip_prolog()?;
    let root = parser.expect_open()?;
    if root.name != "plist" {
        return Err(format!(
            "expected <plist> root element, found <{}>",
            root.name
        ));
    }
    if root.empty {
        return Err("the <plist> element is empty".to_string());
    }
    let value = parser.value(0)?;
    parser.skip_misc()?;
    parser.expect_close("plist")?;
    Ok(value)
}

struct Tag {
    name: String,
    empty: bool,
}

struct Parser<'a> {
    source: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.source[self.pos..]
    }

    fn skip_whitespace(&mut self) {
        let trimmed = self.rest().trim_start();
        self.pos = self.source.len() - trimmed.len();
    }

    fn skip_until(&mut self, terminator: &str, what: &str) -> Result<(), String> {
        match self.rest().find(terminator) {
            Some(index) => {
                self.pos += index + terminator.len();
                Ok(())
            }
            None => Err(format!("unterminated {what}")),
        }
    }

    fn skip_misc(&mut self) -> Result<(), String> {
        loop {
            self.skip_whitespace();
            if self.rest().starts_with("<!--") {
                self.skip_until("-->", "comment")?;
            } else {
                return Ok(());
            }
        }
    }

    fn skip_prolog(&mut self) -> Result<(), String> {
        let trimmed = self.rest().trim_start_matches('\u{feff}');
        self.pos = self.source.len() - trimmed.len();
        loop {
            self.skip_misc()?;
            if self.rest().starts_with("<?") {
                self.skip_until("?>", "XML declaration")?;
            } else if self.rest().starts_with("<!") {
                self.skip_until(">", "document type declaration")?;
            } else {
                return Ok(());
            }
        }
    }

    fn expect_open(&mut self) -> Result<Tag, String> {
        self.skip_misc()?;
        if !self.rest().starts_with('<') || self.rest().starts_with("</") {
            return Err(format!("expected an element at byte {}", self.pos));
        }
        let end = self
            .rest()
            .find('>')
            .ok_or_else(|| "unterminated element tag".to_string())?;
        let inner = &self.rest()[1..end];
        self.pos += end + 1;
        let (inner, empty) = match inner.strip_suffix('/') {
            Some(inner) => (inner, true),
            None => (inner, false),
        };
        let name = inner
            .split_whitespace()
            .next()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| "element without a name".to_string())?;
        Ok(Tag {
            name: name.to_string(),
            empty,
        })
    }

    fn expect_close(&mut self, name: &str) -> Result<(), String> {
        self.skip_misc()?;
        let expected = format!("</{name}");
        if !self.rest().starts_with(&expected) {
            return Err(format!("expected </{name}> at byte {}", self.pos));
        }
        self.pos += expected.len();
        self.skip_whitespace();
        if !self.rest().starts_with('>') {
            return Err(format!("malformed </{name}> tag"));
        }
        self.pos += 1;
        Ok(())
    }

    fn at_close(&mut self) -> Result<bool, String> {
        self.skip_misc()?;
        Ok(self.rest().starts_with("</"))
    }

    fn text(&mut self, name: &str) -> Result<String, String> {
        let end = self
            .rest()
            .find('<')
            .ok_or_else(|| format!("unterminated <{name}> element"))?;
        let raw = &self.rest()[..end];
        self.pos += end;
        self.expect_close(name)?;
        decode_entities(raw)
    }

    fn value(&mut self, depth: usize) -> Result<Plist, String> {
        if depth > MAX_DEPTH {
            return Err("property list nests too deeply".to_string());
        }
        let tag = self.expect_open()?;
        if tag.empty {
            return match tag.name.as_str() {
                "true" => Ok(Plist::Bool(true)),
                "false" => Ok(Plist::Bool(false)),
                "dict" => Ok(Plist::Dict(BTreeMap::new())),
                "array" => Ok(Plist::Array(Vec::new())),
                "string" => Ok(Plist::String(String::new())),
                "data" => Ok(Plist::Data),
                other => Err(format!("unsupported empty element <{other}/>")),
            };
        }
        match tag.name.as_str() {
            "dict" => {
                let mut entries = BTreeMap::new();
                while !self.at_close()? {
                    let key = self.expect_open()?;
                    if key.name != "key" || key.empty {
                        return Err(format!("expected <key> in <dict>, found <{}>", key.name));
                    }
                    let key = self.text("key")?;
                    let value = self.value(depth + 1)?;
                    entries.insert(key, value);
                }
                self.expect_close("dict")?;
                Ok(Plist::Dict(entries))
            }
            "array" => {
                let mut items = Vec::new();
                while !self.at_close()? {
                    items.push(self.value(depth + 1)?);
                }
                self.expect_close("array")?;
                Ok(Plist::Array(items))
            }
            "string" | "date" => Ok(Plist::String(self.text(&tag.name)?)),
            "data" => {
                self.text("data")?;
                Ok(Plist::Data)
            }
            "real" | "integer" => {
                let text = self.text(&tag.name)?;
                let value = text
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite())
                    .ok_or_else(|| format!("invalid <{}> value '{}'", tag.name, text.trim()))?;
                Ok(Plist::Number(value))
            }
            other => Err(format!("unsupported property list element <{other}>")),
        }
    }
}

fn decode_entities(raw: &str) -> Result<String, String> {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        rest = &rest[index + 1..];
        let end = rest
            .find(';')
            .ok_or_else(|| "unterminated character reference".to_string())?;
        let entity = &rest[..end];
        let decoded = match entity {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ => entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                .and_then(char::from_u32)
                .ok_or_else(|| format!("unknown character reference '&{entity};'"))?,
        };
        out.push(decoded);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}
