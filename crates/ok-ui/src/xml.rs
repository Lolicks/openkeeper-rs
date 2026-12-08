//! Парсер XML-разметки интерфейса без внешних зависимостей.
//!
//! Поддерживаются теги, self-closing теги, атрибуты в двойных или
//! одинарных кавычках, текстовые узлы, комментарии и сущности
//! `&amp; &lt; &gt; &quot; &apos;`. XML declaration, processing
//! instructions и doctype игнорируются.

use std::collections::HashMap;

use crate::model::UiError;

/// Узел XML-дерева: имя тега, атрибуты, дочерние узлы и текст.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct XmlNode {
    pub tag: String,
    pub attrs: HashMap<String, String>,
    pub children: Vec<XmlNode>,
    pub text: String,
}

/// Разбирает XML-строку и возвращает корневой узел.
pub fn parse_xml(input: &str) -> Result<XmlNode, UiError> {
    let mut p = Parser { src: input, pos: 0 };
    if p.rest().starts_with('\u{feff}') {
        p.pos += '\u{feff}'.len_utf8();
    }
    loop {
        p.skip_ws();
        if p.eof() {
            return Err(err("пустой документ"));
        }
        if p.rest().starts_with("<!--") { p.skip_comment()?; continue; }
        if p.rest().starts_with("<?") { p.skip_pi()?; continue; }
        if p.rest().starts_with("<!") { p.skip_decl()?; continue; }
        break;
    }
    if !p.rest().starts_with('<') {
        return Err(err("ожидался корневой тег"));
    }
    let root = p.parse_element()?;
    loop {
        p.skip_ws();
        if p.eof() {
            break;
        }
        if p.rest().starts_with("<!--") { p.skip_comment()?; continue; }
        if p.rest().starts_with("<?") { p.skip_pi()?; continue; }
        return Err(err("мусор после корневого тега"));
    }
    Ok(root)
}

fn err(msg: impl Into<String>) -> UiError {
    UiError::Parse(msg.into())
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str { &self.src[self.pos..] }

    fn eof(&self) -> bool { self.pos >= self.src.len() }

    fn skip_ws(&mut self) {
        let r = self.rest();
        self.pos += r.len() - r.trim_start().len();
    }

    fn expect(&self, s: &str) -> Result<(), UiError> {
        if self.rest().starts_with(s) {
            Ok(())
        } else {
            Err(err(format!("ожидалось {:?}", s)))
        }
    }

    fn skip_comment(&mut self) -> Result<(), UiError> {
        match self.rest()[4..].find("-->") {
            Some(i) => { self.pos += 4 + i + 3; Ok(()) }
            None => Err(err("незакрытый комментарий")),
        }
    }

    fn skip_pi(&mut self) -> Result<(), UiError> {
        match self.rest()[2..].find("?>") {
            Some(i) => { self.pos += 2 + i + 2; Ok(()) }
            None => Err(err("незакрытая processing instruction")),
        }
    }

    fn skip_decl(&mut self) -> Result<(), UiError> {
        let bytes = self.src.as_bytes();
        let (mut i, mut depth, mut quote) = (self.pos + 2, 0usize, None::<u8>);
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = quote {
                if b == q { quote = None; }
            } else {
                match b {
                    b'"' | b'\'' => quote = Some(b),
                    b'[' => depth += 1,
                    b']' => depth = depth.saturating_sub(1),
                    b'>' if depth == 0 => { self.pos = i + 1; return Ok(()); }
                    _ => {}
                }
            }
            i += 1;
        }
        Err(err("незакрытая декларация"))
    }

    fn parse_name(&mut self) -> Result<String, UiError> {
        let r = self.rest();
        let mut n = 0;
        for c in r.chars() {
            if c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':') {
                n += c.len_utf8();
            } else {
                break;
            }
        }
        if n == 0 {
            return Err(err("ожидалось имя"));
        }
        let name = r[..n].to_string();
        self.pos += n;
        Ok(name)
    }

    fn parse_element(&mut self) -> Result<XmlNode, UiError> {
        self.expect("<")?;
        self.pos += 1;
        let tag = self.parse_name()?;
        let mut node = XmlNode { tag: tag.clone(), ..Default::default() };
        loop {
            self.skip_ws();
            let r = self.rest();
            if r.starts_with("/>") { self.pos += 2; return Ok(node); }
            if r.starts_with('>') { self.pos += 1; break; }
            if self.eof() {
                return Err(err(format!("незакрытый тег <{}>", tag)));
            }
            let name = self.parse_name()?;
            self.skip_ws();
            self.expect("=")?;
            self.pos += 1;
            self.skip_ws();
            let q = match self.rest().chars().next() {
                Some(c) => c,
                None => return Err(err("ожидалось значение атрибута")),
            };
            if q != '"' && q != '\'' {
                return Err(err("значение атрибута должно быть в кавычках"));
            }
            self.pos += q.len_utf8();
            let end = match self.rest().find(q) {
                Some(i) => i,
                None => return Err(err("незакрытая кавычка атрибута")),
            };
            node.attrs.insert(name, decode_entities(&self.rest()[..end]));
            self.pos += end + q.len_utf8();
        }
        let mut text = String::new();
        loop {
            if self.eof() {
                return Err(err(format!("незакрытый тег <{}>", tag)));
            }
            let r = self.rest();
            if r.starts_with("</") {
                self.pos += 2;
                let close = self.parse_name()?;
                self.skip_ws();
                self.expect(">")?;
                self.pos += 1;
                if close != tag {
                    return Err(err(format!("ожидался </{}>, найден </{}>", tag, close)));
                }
                node.text = text.trim().to_string();
                return Ok(node);
            }
            if r.starts_with("<!--") { self.skip_comment()?; continue; }
            if r.starts_with("<?") { self.skip_pi()?; continue; }
            if r.starts_with("<![CDATA[") {
                let inner = &r[9..];
                let i = match inner.find("]]>") {
                    Some(i) => i,
                    None => return Err(err("незакрытая CDATA")),
                };
                text.push_str(&inner[..i]);
                self.pos += 9 + i + 3;
                continue;
            }
            if r.starts_with('<') {
                node.children.push(self.parse_element()?);
                continue;
            }
            let end = r.find('<').unwrap_or(r.len());
            text.push_str(&decode_entities(&r[..end]));
            self.pos += end;
        }
    }
}

/// Декодирует пять стандартных сущностей XML и числовые ссылки.
fn decode_entities(raw: &str) -> String {
    if !raw.contains('&') { return raw.to_string(); }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = match rest.find(';') {
            Some(e) => e,
            None => { out.push('&'); rest = &rest[1..]; continue; }
        };
        let decoded = match &rest[1..end] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            ent => decode_numeric(ent),
        };
        match decoded {
            Some(c) => { out.push(c); rest = &rest[end + 1..]; }
            None => { out.push('&'); rest = &rest[1..]; }
        }
    }
    out.push_str(rest);
    out
}

fn decode_numeric(ent: &str) -> Option<char> {
    let num = ent.strip_prefix('#')?;
    let code = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        num.parse::<u32>().ok()?
    };
    char::from_u32(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tags_attributes_and_text() {
        let node = parse_xml(r#"<panel id="root">привет<image filename="a.png" /></panel>"#)
            .expect("разбор");
        assert_eq!(node.tag, "panel");
        assert_eq!(node.attrs.get("id").map(String::as_str), Some("root"));
        assert_eq!(node.text, "привет");
        assert_eq!(node.children.len(), 1);
        assert_eq!(node.children[0].tag, "image");
        assert_eq!(
            node.children[0].attrs.get("filename").map(String::as_str),
            Some("a.png")
        );
    }

    #[test]
    fn accepts_single_and_double_quoted_attributes() {
        let node = parse_xml(r#"<a one='1' two="2" three='it"s' four="it's" />"#).expect("разбор");
        assert_eq!(node.attrs.get("one").map(String::as_str), Some("1"));
        assert_eq!(node.attrs.get("two").map(String::as_str), Some("2"));
        assert_eq!(node.attrs.get("three").map(String::as_str), Some("it\"s"));
        assert_eq!(node.attrs.get("four").map(String::as_str), Some("it's"));
    }

    #[test]
    fn self_closing_tag_has_no_children() {
        let node = parse_xml("<layer/>").expect("разбор");
        assert_eq!(node.tag, "layer");
        assert!(node.children.is_empty());
        assert!(node.text.is_empty());
    }

    #[test]
    fn skips_comments_and_keeps_markup_around_them() {
        let node = parse_xml(
            "<!-- header --><panel><!-- inside --><text>ok</text><!-- tail --></panel><!-- end -->",
        )
        .expect("разбор");
        assert_eq!(node.tag, "panel");
        assert_eq!(node.children.len(), 1);
        assert_eq!(node.children[0].text, "ok");
    }

    #[test]
    fn cdata_is_text_without_markup() {
        let node = parse_xml("<text><![CDATA[a < b & c]]></text>").expect("разбор");
        assert_eq!(node.text, "a < b & c");
        assert!(node.children.is_empty());
    }

    #[test]
    fn skips_doctype_and_declaration() {
        let input = "<?xml version=\"1.0\"?>\n<!DOCTYPE nifty [<!ENTITY x \"ignored>\">]>\n<root attr=\"v\">t</root>";
        let node = parse_xml(input).expect("разбор");
        assert_eq!(node.tag, "root");
        assert_eq!(node.attrs.get("attr").map(String::as_str), Some("v"));
        assert_eq!(node.text, "t");
    }

    #[test]
    fn decodes_five_entities_and_numeric_references() {
        let node = parse_xml(
            "<a value=\"&amp;&lt;&gt;&quot;&apos;\">&#65;&#x42;&#x43;</a>",
        )
        .expect("разбор");
        assert_eq!(
            node.attrs.get("value").map(String::as_str),
            Some("&<>\"'")
        );
        assert_eq!(node.text, "ABC");
    }

    #[test]
    fn unknown_entity_is_kept_literally() {
        let node = parse_xml("<a>&unknown; &#x110000;</a>").expect("разбор");
        assert_eq!(node.text, "&unknown; &#x110000;");
    }

    #[test]
    fn mismatched_close_tag_is_an_error() {
        assert!(parse_xml("<a></b>").is_err());
        assert!(parse_xml("<a>").is_err());
        assert!(parse_xml("").is_err());
        assert!(parse_xml("<!-- only comment -->").is_err());
    }
}
