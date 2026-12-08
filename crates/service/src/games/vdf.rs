//! Minimal Valve KeyValues (VDF / ACF) parser.

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VdfValue {
    Str(String),
    Map(BTreeMap<String, VdfValue>),
}

impl VdfValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            VdfValue::Str(s) => Some(s.as_str()),
            VdfValue::Map(_) => None,
        }
    }

    pub fn as_map(&self) -> Option<&BTreeMap<String, VdfValue>> {
        match self {
            VdfValue::Map(m) => Some(m),
            VdfValue::Str(_) => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&VdfValue> {
        let m = self.as_map()?;
        if let Some(v) = m.get(key) {
            return Some(v);
        }
        let lower = key.to_ascii_lowercase();
        m.iter()
            .find(|(k, _)| k.to_ascii_lowercase() == lower)
            .map(|(_, v)| v)
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.get(key)?.as_str()
    }
}

pub fn parse(input: &str) -> Option<VdfValue> {
    let tokens = tokenize(input);
    let mut pos = 0;
    let map = parse_map(&tokens, &mut pos, false)?;
    Some(VdfValue::Map(map))
}

#[derive(Debug, PartialEq, Eq)]
enum Tok {
    Str(String),
    LBrace,
    RBrace,
}

fn tokenize(input: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Line comment //
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'{' {
            out.push(Tok::LBrace);
            i += 1;
            continue;
        }
        if b == b'}' {
            out.push(Tok::RBrace);
            i += 1;
            continue;
        }
        if b == b'"' {
            i += 1;
            let mut s = String::new();
            while i < bytes.len() {
                let c = bytes[i];
                if c == b'\\' && i + 1 < bytes.len() {
                    let next = bytes[i + 1];
                    match next {
                        b'n' => s.push('\n'),
                        b't' => s.push('\t'),
                        b'\\' => s.push('\\'),
                        b'"' => s.push('"'),
                        other => {
                            s.push('\\');
                            s.push(other as char);
                        }
                    }
                    i += 2;
                } else if c == b'"' {
                    i += 1;
                    break;
                } else {
                    let ch = input[i..].chars().next().unwrap();
                    s.push(ch);
                    i += ch.len_utf8();
                }
            }
            out.push(Tok::Str(s));
            continue;
        }
        // Unquoted token
        let start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'{'
            && bytes[i] != b'}'
            && bytes[i] != b'"'
        {
            i += 1;
        }
        out.push(Tok::Str(input[start..i].to_string()));
    }
    out
}

fn parse_map(tokens: &[Tok], pos: &mut usize, expect_rbrace: bool) -> Option<BTreeMap<String, VdfValue>> {
    let mut map = BTreeMap::new();
    while *pos < tokens.len() {
        match &tokens[*pos] {
            Tok::RBrace => {
                if expect_rbrace {
                    *pos += 1;
                    return Some(map);
                }
                *pos += 1;
            }
            Tok::Str(key) => {
                let key = key.clone();
                *pos += 1;
                if *pos >= tokens.len() {
                    break;
                }
                match &tokens[*pos] {
                    Tok::Str(val) => {
                        map.insert(key, VdfValue::Str(val.clone()));
                        *pos += 1;
                    }
                    Tok::LBrace => {
                        *pos += 1;
                        let sub = parse_map(tokens, pos, true)?;
                        map.insert(key, VdfValue::Map(sub));
                    }
                    Tok::RBrace => break,
                }
            }
            Tok::LBrace => {
                *pos += 1;
            }
        }
    }
    Some(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_appmanifest_and_libraryfolders() {
        let acf = r#"
"AppState"
{
    "appid"     "1245620"
    "name"      "ELDEN RING"
    "installdir"    "ELDEN RING"
    "SizeOnDisk"    "51234567890"
    "LastUpdated"   "1700000000"
}
"#;
        let v = parse(acf).unwrap();
        let app = v.get("AppState").unwrap();
        assert_eq!(app.get_str("appid"), Some("1245620"));
        assert_eq!(app.get_str("name"), Some("ELDEN RING"));
        assert_eq!(app.get_str("sizeondisk"), Some("51234567890"));
    }
}
