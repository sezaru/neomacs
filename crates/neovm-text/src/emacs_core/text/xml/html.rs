//! HTML parser with the tree construction of libxml2's HTMLparser.c.
//!
//! Tags that HTML lets a page leave out are what makes this necessary: a
//! `<li>` ends the item before it, a `<div>` ends a paragraph, and html, head
//! and body exist whether the page names them or not.

use super::{comment_value, make_element_node};
use memchr::{memchr, memchr2, memchr3};
use neovm_value::intern::{SymId, intern};
use neovm_value::value::Value;
use std::borrow::Cow;
use std::collections::HashSet;

/// How the text after a start tag is read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TextMode {
    Normal,
    /// Character references, but no tags.
    Rcdata,
    Rawtext,
    Script,
    /// In a script, after `<!--`.
    ScriptEscaped,
    /// In a script, after `<!--` and `<script`.
    ScriptDoubleEscaped,
    Plaintext,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TextKind {
    Characters,
    Cdata,
}

/// The last child that is not a comment.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LastChild {
    None,
    Text,
    Element { allows_text: bool },
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Inserted {
    Nothing,
    Head,
    Body,
}

struct OpenElement<'a> {
    name: Cow<'a, str>,
    attributes: Vec<Value>,
    children: Vec<Value>,
    last_child: LastChild,
}

struct HtmlParser<'a> {
    input: &'a str,
    pos: usize,
    open: Vec<OpenElement<'a>>,
    document: Vec<Value>,
    root: Option<Value>,
    /// Text after the last child of the innermost open element.
    text: String,
    text_kind: TextKind,
    mode: TextMode,
    inserted: Inserted,
    /// Start tags of html, head and body that were dropped and whose end tags
    /// must not close anything.
    dropped_tags: usize,
    strict: bool,
}

/// The children of the document and its root element.
pub(super) fn parse_html(data: &[u8]) -> (Vec<Value>, Option<Value>) {
    let input = replace_invalid_bytes(data);
    let mut parser = HtmlParser {
        input: input.as_ref(),
        pos: 0,
        open: Vec::new(),
        document: Vec::new(),
        root: None,
        text: String::new(),
        text_kind: TextKind::Characters,
        mode: TextMode::Normal,
        inserted: Inserted::Nothing,
        dropped_tags: 0,
        strict: false,
    };
    parser.parse_document();
    (parser.document, parser.root)
}

fn replace_invalid_bytes(data: &[u8]) -> Cow<'_, str> {
    if let Ok(text) = std::str::from_utf8(data) {
        return Cow::Borrowed(text);
    }
    let mut text = String::with_capacity(data.len());
    for chunk in data.utf8_chunks() {
        text.push_str(chunk.valid());
        text.extend(chunk.invalid().iter().map(|_| '\u{FFFD}'));
    }
    Cow::Owned(text)
}

impl<'a> HtmlParser<'a> {
    fn parse_document(&mut self) {
        if self.input.len() > 3 && self.input.starts_with('\u{FEFF}') {
            self.pos = 3;
        }
        self.skip_blanks();
        let mut doctype_seen = false;
        while self.peek(0) == b'<' && matches!(self.peek(1), b'!' | b'?') {
            if let Some(strict) = self.declaration()
                && !doctype_seen
            {
                self.strict = strict;
                doctype_seen = true;
            }
            self.skip_blanks();
        }
        while self.pos < self.input.len() {
            self.content();
        }
        while !self.open.is_empty() {
            self.close_element();
        }
    }

    fn content(&mut self) {
        if self.mode != TextMode::Normal {
            self.raw_text();
            return;
        }
        if self.peek(0) != b'<' {
            self.character_data();
            return;
        }
        match self.peek(1) {
            b'/' => self.end_tag(),
            b'!' | b'?' => {
                self.declaration();
            }
            next if next.is_ascii_alphabetic() => self.element(),
            _ => {
                self.start_character_data();
                self.append_text("<", TextKind::Characters);
                self.pos += 1;
            }
        }
    }

    fn peek(&self, offset: usize) -> u8 {
        self.input
            .as_bytes()
            .get(self.pos + offset)
            .copied()
            .unwrap_or(0)
    }

    fn rest(&self) -> &'a [u8] {
        &self.input.as_bytes()[self.pos..]
    }

    fn skip_blanks(&mut self) {
        self.pos += self
            .rest()
            .iter()
            .take_while(|&&byte| is_blank(byte))
            .count();
    }

    fn top_name(&self) -> Option<&str> {
        self.open.last().map(|element| element.name.as_ref())
    }

    // Tree construction

    fn flush_text(&mut self) {
        if self.text.is_empty() {
            return;
        }
        if let Some(top) = self.open.last_mut() {
            top.children.push(Value::string(self.text.as_str()));
        }
        self.text.clear();
    }

    fn append_text(&mut self, text: &str, kind: TextKind) {
        if text.is_empty() {
            return;
        }
        if self.text_kind != kind {
            self.flush_text();
            self.text_kind = kind;
        }
        if let Some(top) = self.open.last_mut() {
            self.text.push_str(text);
            top.last_child = LastChild::Text;
        }
    }

    fn append_comment(&mut self, text: &str) {
        self.flush_text();
        let comment = comment_value(text);
        match self.open.last_mut() {
            Some(top) => top.children.push(comment),
            None => self.document.push(comment),
        }
    }

    fn open_element(&mut self, name: Cow<'a, str>, attributes: Vec<Value>) {
        self.flush_text();
        let inserted = match name.as_ref() {
            "head" => Inserted::Head,
            "body" => Inserted::Body,
            _ => Inserted::Nothing,
        };
        self.inserted = self.inserted.max(inserted);
        self.open.push(OpenElement {
            name,
            attributes,
            children: Vec::new(),
            last_child: LastChild::None,
        });
    }

    fn close_element(&mut self) {
        self.flush_text();
        let Some(element) = self.open.pop() else {
            return;
        };
        let value = make_element_node(&element.name, element.attributes, element.children);
        match self.open.last_mut() {
            Some(parent) => {
                parent.children.push(value);
                parent.last_child = LastChild::Element {
                    allows_text: allows_text(&element.name),
                };
            }
            None => {
                self.document.push(value);
                self.root.get_or_insert(value);
            }
        }
    }

    fn auto_close(&mut self, new: &str) {
        while self.top_name().is_some_and(|old| start_tag_ends(old, new)) {
            self.close_element();
        }
    }

    /// Open the html, head or body that the tag NEW needs around it.
    fn open_implied(&mut self, new: &str) {
        if new == "html" {
            return;
        }
        if self.open.is_empty() {
            self.open_element(Cow::Borrowed("html"), Vec::new());
        }
        match new {
            "body" | "head" => {}
            "script" | "style" | "meta" | "link" | "title" | "base" if self.open.len() <= 1 => {
                if self.inserted == Inserted::Nothing {
                    self.open_element(Cow::Borrowed("head"), Vec::new());
                }
            }
            "noframes" | "frame" | "frameset" => {}
            _ => {
                if self.inserted != Inserted::Body
                    && !self
                        .open
                        .iter()
                        .any(|element| matches!(element.name.as_ref(), "body" | "head"))
                {
                    self.open_element(Cow::Borrowed("body"), Vec::new());
                }
            }
        }
    }

    // Text

    fn start_character_data(&mut self) {
        if self.top_name() == Some("head") {
            self.auto_close("p");
        }
        self.open_implied("p");
    }

    fn characters(&mut self, text: &str) {
        let mut text = text;
        if matches!(self.top_name(), None | Some("html" | "head")) {
            text = text.trim_start_matches(|c| u8::try_from(c).is_ok_and(is_blank));
            if text.is_empty() {
                return;
            }
            self.start_character_data();
        }
        if !self.ignorable(text) {
            self.append_text(text, TextKind::Characters);
        }
    }

    /// Whether TEXT is white space that only formats the source.
    fn ignorable(&self, text: &str) -> bool {
        if !text.bytes().all(is_blank) {
            return false;
        }
        match self.peek(0) {
            0 => return true,
            b'<' => {}
            _ => return false,
        }
        let Some(top) = self.open.last() else {
            return true;
        };
        match (top.name.as_ref(), top.last_child) {
            ("html" | "head", _) => true,
            ("body", _) if self.strict => true,
            (_, LastChild::Text) => false,
            (name, LastChild::None) => !allows_text(name),
            (_, LastChild::Element { allows_text }) => !allows_text,
        }
    }

    fn character_data(&mut self) {
        let input = self.input;
        let end = memchr(b'<', self.rest()).map_or(input.len(), |offset| self.pos + offset);
        let mut scan = self.pos;
        while let Some(offset) = memchr3(b'&', b'\r', 0, &input.as_bytes()[scan..end]) {
            let special = scan + offset;
            let (length, replacement) = match input.as_bytes()[special] {
                b'&' => match character_reference(&input[special..end]) {
                    Some(reference) => reference,
                    None => {
                        scan = special + 1;
                        continue;
                    }
                },
                b'\r' if input.as_bytes().get(special + 1) != Some(&b'\n') => {
                    (1, Cow::Borrowed("\n"))
                }
                _ => (1, Cow::Borrowed("")),
            };
            let before = &input[self.pos..special];
            self.pos = special;
            if !before.is_empty() {
                self.characters(before);
            }
            self.pos = special + length;
            if !replacement.is_empty() {
                self.characters(&replacement);
            }
            scan = self.pos;
        }
        let last = &input[self.pos..end];
        self.pos = end;
        if !last.is_empty() {
            self.characters(last);
        }
    }

    fn raw_text(&mut self) {
        let end = self.raw_text_end();
        let text = normalize_text(&self.input[self.pos..end]);
        if self.mode == TextMode::Rcdata {
            self.append_text(&htmlize::unescape(text.as_ref()), TextKind::Characters);
        } else {
            self.append_text(&text, TextKind::Cdata);
        }
        self.pos = end;
        self.mode = TextMode::Normal;
    }

    /// Where the end tag of the innermost element starts.
    fn raw_text_end(&self) -> usize {
        let bytes = self.input.as_bytes();
        let name = self.top_name().unwrap_or_default().as_bytes();
        let mut mode = self.mode;
        let mut at = self.pos;
        while mode != TextMode::Plaintext {
            let rest = &bytes[at..];
            let escaped = matches!(
                mode,
                TextMode::ScriptEscaped | TextMode::ScriptDoubleEscaped
            );
            let Some(offset) = (if escaped {
                memchr2(b'<', b'-', rest)
            } else {
                memchr(b'<', rest)
            }) else {
                break;
            };
            at += offset;
            let rest = &rest[offset..];
            if rest[0] == b'-' {
                if rest.starts_with(b"-->") {
                    mode = TextMode::Script;
                }
            } else if mode == TextMode::Script && rest.starts_with(b"<!--") {
                mode = TextMode::ScriptEscaped;
            } else {
                let end_tag = rest.get(1) == Some(&b'/');
                let tag = &rest[1 + usize::from(end_tag)..];
                if (end_tag || mode == TextMode::ScriptEscaped)
                    && tag
                        .get(..name.len())
                        .is_some_and(|tag| tag.eq_ignore_ascii_case(name))
                    && tag
                        .get(name.len())
                        .is_some_and(|&byte| matches!(byte, b'>' | b'/') || is_blank(byte))
                {
                    match mode {
                        TextMode::ScriptEscaped if !end_tag => {
                            mode = TextMode::ScriptDoubleEscaped;
                        }
                        TextMode::ScriptDoubleEscaped => mode = TextMode::ScriptEscaped,
                        _ => return at,
                    }
                }
            }
            at += 1;
        }
        bytes.len()
    }

    // Markup

    /// Read a comment, a processing instruction or a document type.  Return
    /// whether a document type is a strict one.
    fn declaration(&mut self) -> Option<bool> {
        let rest = self.rest();
        if rest.starts_with(b"<!--") {
            self.pos += 4;
            self.comment();
            return None;
        }
        let doctype = rest
            .get(..9)
            .is_some_and(|start| start.eq_ignore_ascii_case(b"<!doctype"));
        self.pos += match (doctype, rest[1]) {
            (true, _) => 9,
            (false, b'?') => 1,
            _ => 2,
        };
        let start = self.pos;
        let end = memchr(b'>', self.rest()).map_or(self.input.len(), |offset| start + offset);
        self.pos = (end + 1).min(self.input.len());
        let text = &self.input[start..end];
        if doctype {
            return Some(strict_doctype(text));
        }
        self.append_comment(&normalize_text(text));
        None
    }

    fn comment(&mut self) {
        let rest = self.rest();
        let early_end = [&b">"[..], b"->"]
            .into_iter()
            .find(|end| rest.starts_with(end));
        if let Some(end) = early_end {
            self.pos += end.len();
            self.append_comment("");
            return;
        }
        let start = self.pos;
        let mut at = 0;
        let (length, terminator) = loop {
            let Some(offset) = memchr(b'-', &rest[at..]) else {
                break (rest.len(), 0);
            };
            at += offset;
            match &rest[at..] {
                [b'-', b'-', b'>', ..] => break (at, 3),
                [b'-', b'-', b'!', b'>', ..] => break (at, 4),
                end @ ([b'-'] | [b'-', b'-'] | [b'-', b'-', b'!']) => break (at, end.len()),
                _ => at += 1,
            }
        };
        self.pos = start + length + terminator;
        let text = &self.input[start..start + length];
        self.append_comment(&normalize_text(text));
    }

    fn element(&mut self) {
        self.start_tag();
        let Some(top) = self.top_name() else {
            return;
        };
        let (void, mode) = (is_void(top), text_mode(top));
        if self.peek(0) == b'/' && self.peek(1) == b'>' {
            self.pos += 2;
            self.close_element();
        } else if self.peek(0) == b'>' {
            self.pos += 1;
            if void {
                self.close_element();
            } else {
                self.mode = mode;
            }
        }
    }

    fn start_tag(&mut self) {
        self.pos += 1;
        let name = self.name(b' ');
        self.auto_close(&name);
        self.open_implied(&name);
        let misplaced = match name.as_ref() {
            "html" => usize::from(!self.open.is_empty()),
            "head" => usize::from(self.open.len() != 1),
            "body" => self
                .open
                .iter()
                .filter(|element| element.name == "body")
                .count(),
            _ => 0,
        };
        self.dropped_tags += misplaced;
        let attributes = self.attributes();
        if misplaced == 0 && self.pos < self.input.len() {
            self.open_element(name, attributes);
        }
    }

    fn end_tag(&mut self) {
        self.pos += 2;
        if self.pos >= self.input.len() {
            self.start_character_data();
            self.append_text("</", TextKind::Characters);
            return;
        }
        if self.peek(0) == b'>' {
            self.pos += 1;
            return;
        }
        if !self.peek(0).is_ascii_alphabetic() {
            let start = self.pos;
            let end = memchr(b'>', self.rest()).map_or(self.input.len(), |offset| start + offset);
            self.pos = (end + 1).min(self.input.len());
            self.append_comment(&normalize_text(&self.input[start..end]));
            return;
        }
        let name = self.name(b' ');
        self.attributes();
        match (self.peek(0), self.peek(1)) {
            (b'>', _) => self.pos += 1,
            (b'/', b'>') => self.pos += 2,
            _ => return,
        }
        if self.dropped_tags > 0 && matches!(name.as_ref(), "html" | "body" | "head") {
            self.dropped_tags -= 1;
            return;
        }
        let priority = end_priority(&name);
        for depth in (0..self.open.len()).rev() {
            let open = self.open[depth].name.as_ref();
            if open == name {
                while self.open.len() > depth {
                    self.close_element();
                }
                return;
            }
            if end_priority(open) > priority {
                return;
            }
        }
    }

    fn name(&mut self, stop: u8) -> Cow<'a, str> {
        let start = self.pos;
        let rest = self.rest();
        let length = rest
            .iter()
            .enumerate()
            .find(|&(index, &byte)| {
                index != 0 && (matches!(byte, b'/' | b'>') || byte == stop || is_blank(byte))
            })
            .map_or(rest.len(), |(index, _)| index);
        self.pos += length;
        let name = &self.input[start..start + length];
        if name
            .bytes()
            .any(|byte| byte.is_ascii_uppercase() || byte == 0)
        {
            Cow::Owned(name.to_ascii_lowercase().replace('\0', "\u{FFFD}"))
        } else {
            Cow::Borrowed(name)
        }
    }

    fn attributes(&mut self) -> Vec<Value> {
        const SMALL: usize = 16;
        let mut attributes = Vec::new();
        let mut names: Vec<SymId> = Vec::new();
        let mut many: Option<HashSet<SymId>> = None;
        self.skip_blanks();
        while self.pos < self.input.len() {
            match (self.peek(0), self.peek(1)) {
                (b'>', _) | (b'/', b'>') => break,
                (b'/', _) => {
                    self.pos += 1;
                    self.skip_blanks();
                    continue;
                }
                _ => {}
            }
            let name = self.name(b'=');
            self.skip_blanks();
            let value = if self.peek(0) == b'=' {
                self.pos += 1;
                self.skip_blanks();
                Some(self.attribute_value())
            } else if is_boolean_attribute(&name) {
                Some(name.clone())
            } else {
                None
            };
            self.skip_blanks();

            let symbol = intern(&name);
            let new = if names.len() < SMALL {
                !names.contains(&symbol)
            } else {
                many.get_or_insert_with(|| names.iter().copied().collect())
                    .insert(symbol)
            };
            if new {
                names.push(symbol);
                if let Some(value) = value {
                    attributes.push(Value::cons(
                        Value::from_sym_id(symbol),
                        Value::string(value.as_ref()),
                    ));
                }
            }
        }
        attributes
    }

    fn attribute_value(&mut self) -> Cow<'a, str> {
        let quote = self.peek(0);
        let quoted = matches!(quote, b'"' | b'\'');
        self.pos += usize::from(quoted);
        let start = self.pos;
        let rest = self.rest();
        let length = if quoted {
            memchr(quote, rest)
        } else {
            rest.iter().position(|&byte| byte == b'>' || is_blank(byte))
        }
        .unwrap_or(rest.len());
        self.pos += length;
        self.pos += usize::from(quoted && self.pos < self.input.len());
        match normalize_text(&self.input[start..start + length]) {
            Cow::Borrowed(value) => htmlize::unescape_attribute(value),
            Cow::Owned(value) => {
                Cow::Owned(htmlize::unescape_attribute(value.as_str()).into_owned())
            }
        }
    }
}

fn is_blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
}

/// Replace what HTML never passes on: carriage returns and null characters.
fn normalize_text(text: &str) -> Cow<'_, str> {
    if memchr2(b'\r', 0, text.as_bytes()).is_none() {
        return Cow::Borrowed(text);
    }
    Cow::Owned(
        text.replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace('\0', "\u{FFFD}"),
    )
}

/// The length of the character reference that starts TEXT, and its characters.
fn character_reference(text: &str) -> Option<(usize, Cow<'_, str>)> {
    let bytes = text.as_bytes();
    let count = |from: usize, accept: fn(&u8) -> bool| {
        bytes[from..].iter().take_while(|byte| accept(byte)).count()
    };
    let numeric = bytes.get(1) == Some(&b'#');
    let (start, length) = match (numeric, bytes.get(2)) {
        (true, Some(b'x' | b'X')) => (3, count(3, u8::is_ascii_hexdigit)),
        (true, _) => (2, count(2, u8::is_ascii_digit)),
        (false, _) => (1, count(1, u8::is_ascii_alphanumeric)),
    };
    if length == 0 {
        return None;
    }
    let end = start + length;
    let end = end + usize::from(bytes.get(end) == Some(&b';'));
    let source = &text[..end];
    let replaced = htmlize::unescape(source);
    if numeric {
        return Some((end, replaced));
    }
    if replaced == source {
        return None;
    }
    // A name without a semicolon can be the start of a longer word.
    let kept = source
        .bytes()
        .rev()
        .zip(replaced.bytes().skip(1).rev())
        .take_while(|(a, b)| a == b)
        .count();
    let characters = replaced[..replaced.len() - kept].to_string();
    Some((end - kept, Cow::Owned(characters)))
}

fn strict_doctype(text: &str) -> bool {
    let blank = |c: char| u8::try_from(c).is_ok_and(is_blank);
    let text = text.trim_start_matches(blank);
    let after_name = text
        .find(blank)
        .map_or("", |end| text[end..].trim_start_matches(blank));
    let Some((keyword, id)) = after_name.split_at_checked(6) else {
        return false;
    };
    let mut quoted = id.trim_start_matches(blank).chars();
    let Some(quote @ ('"' | '\'')) = quoted.next() else {
        return false;
    };
    let id = quoted.as_str().split(quote).next().unwrap_or_default();
    keyword.eq_ignore_ascii_case("public")
        && ["-//W3C//DTD HTML 4.01//EN", "-//W3C//DTD HTML 4//EN"]
            .iter()
            .any(|strict| strict.eq_ignore_ascii_case(id))
}

fn text_mode(name: &str) -> TextMode {
    match name {
        "title" | "textarea" => TextMode::Rcdata,
        "script" => TextMode::Script,
        "style" | "iframe" | "noembed" | "noframes" | "xmp" => TextMode::Rawtext,
        "plaintext" => TextMode::Plaintext,
        _ => TextMode::Normal,
    }
}

fn is_void(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "basefont"
            | "bgsound"
            | "br"
            | "col"
            | "embed"
            | "frame"
            | "hr"
            | "img"
            | "input"
            | "isindex"
            | "keygen"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn is_boolean_attribute(name: &str) -> bool {
    matches!(
        name,
        "checked"
            | "compact"
            | "declare"
            | "defer"
            | "disabled"
            | "ismap"
            | "multiple"
            | "nohref"
            | "noresize"
            | "noshade"
            | "nowrap"
            | "readonly"
            | "selected"
    )
}

/// Elements in which white space between children is text.
fn allows_text(name: &str) -> bool {
    matches!(
        name,
        "a" | "abbr"
            | "acronym"
            | "address"
            | "applet"
            | "b"
            | "bdo"
            | "big"
            | "blockquote"
            | "body"
            | "button"
            | "caption"
            | "center"
            | "cite"
            | "code"
            | "dd"
            | "del"
            | "dfn"
            | "div"
            | "dt"
            | "em"
            | "font"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "i"
            | "iframe"
            | "ins"
            | "kbd"
            | "label"
            | "legend"
            | "li"
            | "noframes"
            | "noscript"
            | "object"
            | "p"
            | "pre"
            | "q"
            | "s"
            | "samp"
            | "small"
            | "span"
            | "strike"
            | "strong"
            | "td"
            | "th"
            | "tt"
            | "u"
            | "var"
    )
}

/// An end tag closes no element with a higher priority than its own.
fn end_priority(name: &str) -> u8 {
    match name {
        "div" => 150,
        "td" | "th" => 160,
        "tr" => 170,
        "thead" | "tbody" | "tfoot" => 180,
        "table" => 190,
        "head" | "body" => 200,
        "html" => 220,
        _ => 100,
    }
}

/// Whether the start tag NEW ends the open element OLD.
fn start_tag_ends(old: &str, new: &str) -> bool {
    match old {
        "a" => matches!(new, "a" | "fieldset" | "table" | "td" | "th"),
        "address" => matches!(new, "dd" | "dl" | "dt" | "form" | "li" | "ul"),
        "b" | "i" => matches!(new, "center" | "p" | "td" | "th"),
        "big" | "s" | "small" | "strike" | "tt" => matches!(new, "p"),
        "caption" | "col" => matches!(new, "col" | "colgroup" | "tbody" | "tfoot" | "thead" | "tr"),
        "colgroup" => matches!(new, "colgroup" | "tbody" | "tfoot" | "thead" | "tr"),
        "dd" => matches!(new, "dt"),
        "dir" | "menu" => matches!(new, "dd" | "dl" | "dt" | "form" | "ul"),
        "dl" => matches!(new, "form" | "li"),
        "dt" => matches!(new, "dd" | "dl"),
        "font" => matches!(new, "center" | "td" | "th"),
        "form" | "hr" | "ol" => matches!(new, "form"),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            matches!(new, "fieldset" | "form" | "li" | "p" | "table")
        }
        "head" => matches!(
            new,
            "a" | "abbr"
                | "acronym"
                | "address"
                | "b"
                | "bdo"
                | "big"
                | "blockquote"
                | "body"
                | "br"
                | "center"
                | "cite"
                | "code"
                | "dd"
                | "dfn"
                | "dir"
                | "div"
                | "dl"
                | "dt"
                | "em"
                | "fieldset"
                | "font"
                | "form"
                | "frameset"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "hr"
                | "i"
                | "iframe"
                | "img"
                | "kbd"
                | "li"
                | "listing"
                | "map"
                | "menu"
                | "ol"
                | "p"
                | "pre"
                | "q"
                | "s"
                | "samp"
                | "small"
                | "span"
                | "strike"
                | "strong"
                | "sub"
                | "sup"
                | "table"
                | "tt"
                | "u"
                | "ul"
                | "var"
                | "xmp"
        ),
        "legend" => matches!(new, "fieldset"),
        "li" => matches!(new, "li"),
        "link" | "style" | "title" => matches!(new, "body" | "frameset"),
        "listing" | "pre" | "xmp" => matches!(
            new,
            "dd" | "dl" | "dt" | "fieldset" | "form" | "li" | "table" | "ul"
        ),
        "option" => matches!(new, "optgroup" | "option"),
        "p" => matches!(
            new,
            "address"
                | "blockquote"
                | "body"
                | "caption"
                | "center"
                | "col"
                | "colgroup"
                | "dd"
                | "dir"
                | "div"
                | "dl"
                | "dt"
                | "fieldset"
                | "form"
                | "frameset"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "head"
                | "hr"
                | "li"
                | "listing"
                | "menu"
                | "ol"
                | "p"
                | "pre"
                | "table"
                | "tbody"
                | "td"
                | "tfoot"
                | "th"
                | "title"
                | "tr"
                | "ul"
                | "xmp"
        ),
        "script" => matches!(new, "noscript"),
        "span" => matches!(new, "td" | "th"),
        "tbody" | "thead" => matches!(new, "tbody" | "tfoot"),
        "td" | "th" => matches!(new, "tbody" | "td" | "tfoot" | "th" | "tr"),
        "tfoot" => matches!(new, "tbody"),
        "tr" => matches!(new, "tbody" | "tfoot" | "tr"),
        "u" => matches!(new, "p" | "td" | "th"),
        "ul" => matches!(new, "address" | "form" | "menu" | "pre"),
        _ => false,
    }
}
