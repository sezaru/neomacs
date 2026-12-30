//! XML and HTML parsing support, matching GNU Emacs's xml.c.
//!
//! Provides real implementations for:
//! - `libxml-parse-html-region` — HTML parsing like libxml2's HTML parser
//! - `libxml-parse-xml-region` — XML parsing via `quick-xml` crate
//! - `libxml-available-p` — feature availability probe

use neovm_edit::buffer::{BufferId, BufferManager, EmacsByteRange};
use neovm_edit::emacs_core::edit_host::EditHost;
use neovm_edit::emacs_core::position::LispRegionArgs;
use neovm_value::error::LispCondition;
use neovm_value::error::{EvalResult, Flow, expect_args, expect_max_args, signal};
use neovm_value::intern::intern;
use neovm_value::value::ValueKind;
use neovm_value::value::*;
use std::borrow::Cow;

mod html;

// ---------------------------------------------------------------------------
// Argument helpers
// ---------------------------------------------------------------------------

fn expect_optional_string(v: Value) -> Result<Option<String>, Flow> {
    if v.is_nil() {
        return Ok(None);
    }
    match v.kind() {
        ValueKind::String => Ok(Some(
            v.as_lisp_string()
                .unwrap()
                .as_utf8_str()
                .unwrap_or_default()
                .to_string(),
        )),
        _ => Err(signal(
            LispCondition::WrongTypeArgument,
            vec![Value::symbol("stringp"), v],
        )),
    }
}

fn validate_base_url(args: &[Value]) -> Result<(), Flow> {
    if args.len() > 2 && !args[2].is_nil() {
        expect_optional_string(args[2])?;
    }
    Ok(())
}

/// Validate region arguments, handling nil start/end as point-min/point-max.
fn validate_region_byte_bounds(
    buffers: &mut BufferManager,
    args: &[Value],
) -> Result<Option<(BufferId, EmacsByteRange)>, Flow> {
    let Some(buf) = buffers.current_buffer() else {
        return Ok(None);
    };

    let region = LispRegionArgs::from_optional_values(
        buffers,
        args.first().copied(),
        args.get(1).copied(),
        buf.point_min_lisp_char_pos(),
        buf.point_max_lisp_char_pos(),
    )?;
    let byte_range = region.accessible_byte_range(buf)?;

    Ok(Some((buf.id(), byte_range)))
}

fn read_region_bytes(
    buffers: &mut BufferManager,
    buffer_id: BufferId,
    byte_range: EmacsByteRange,
) -> Result<Vec<u8>, Flow> {
    let bytes = neovm_edit::emacs_core::editfns::read_buffer_region_bytes_in_manager(
        buffers, buffer_id, byte_range,
    )?;
    Ok(bytes)
}

// ---------------------------------------------------------------------------
// GNU Emacs parse tree format
// ---------------------------------------------------------------------------
//
// Elements: (tag-name ((attr1 . "val1") (attr2 . "val2")) child1 child2 ...)
// Text:     "string"
// Comment:  (comment nil "text")
// Top-level with comments: (top nil children...)
// ---------------------------------------------------------------------------

/// Tracks XML namespace prefixes declared along the open-element chain so that
/// element/attribute qnames can be resolved the way libxml2 does: a declared
/// prefix (or the built-in `xml`) is stripped, leaving only the local name,
/// while an *undeclared* prefix is kept verbatim. The set of prefixes is the
/// union over every open ancestor element, so a prefix declared on an ancestor
/// stays in scope for descendants and goes out of scope when that ancestor's
/// end tag is reached.
#[derive(Default)]
struct NamespaceScopes {
    /// One frame per currently-open element, each holding the prefixes that
    /// element declared (`xmlns:PREFIX`). Empty string means a default
    /// (`xmlns`) declaration, which never affects qname resolution.
    frames: Vec<Vec<String>>,
}

impl NamespaceScopes {
    /// `xml` is reserved/predeclared, so a prefix is "declared" if it is `xml`
    /// or appears in any open element's declaration set.
    fn prefix_declared(&self, prefix: &str) -> bool {
        prefix == "xml"
            || self
                .frames
                .iter()
                .any(|frame| frame.iter().any(|p| p == prefix))
    }

    /// Resolve a qname: strip the prefix iff it is a declared namespace prefix,
    /// otherwise return the qname unchanged.
    fn resolve(&self, qname: &str) -> String {
        match qname.split_once(':') {
            Some((prefix, local)) if !prefix.is_empty() && self.prefix_declared(prefix) => {
                local.to_string()
            }
            _ => qname.to_string(),
        }
    }
}

/// Character data accumulated since the last non-character-data event.
///
/// libxml2 substitutes the predefined entities (`&amp;`, `&lt;`, `&gt;`,
/// `&quot;`, `&apos;`) and character references directly into the character
/// data it is building, so `<term>edited &amp; translated by</term>` reaches
/// `make_dom` (GNU `src/xml.c:123-160`) as ONE `XML_TEXT_NODE` and GNU returns
/// one string child.  `quick_xml` instead reports the reference as its own
/// `Event::GeneralRef` between two `Event::Text`s, so the run has to be
/// re-joined here or a caller counting an element's children sees three where
/// GNU sees one.
///
/// `citeproc-term--from-xml-frag` counts exactly that
/// (`(if (= (length frag) 2) ...)`), and on the split it takes the two-form
/// branch and calls `cl-caddr` on the string `"edited "` — the
/// `(wrong-type-argument listp "edited ")` org-ref's CSL export raised.
#[derive(Default)]
struct PendingText {
    text: String,
    /// A run that resolved a reference is never "ignorable whitespace", even
    /// if the resolved character is a space: libxml2's `XML_PARSE_NOBLANKS`
    /// only drops text that was blank in the source.
    saw_reference: bool,
    /// Whether some of the run is not a reference.
    saw_text: bool,
}

impl PendingText {
    fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Emit the accumulated run as one string child of the innermost element
    /// unless it is ignorable whitespace (libxml2 `XML_PARSE_NOBLANKS`, which
    /// GNU passes at `src/xml.c:226-227`).  Return whether the text is allowed
    /// here: outside the root element only blanks are.
    fn flush(&mut self, stack: &mut [OpenXmlElement], next: AfterText) -> bool {
        if self.is_empty() {
            return true;
        }
        let text = std::mem::take(&mut self.text);
        let saw_reference = std::mem::take(&mut self.saw_reference);
        let saw_text = std::mem::take(&mut self.saw_text);
        let blank = !saw_reference && is_xml_blank_text(&text);
        let Some(element) = stack.last_mut() else {
            return blank;
        };
        if blank && element.ignores_blanks(next) {
            return true;
        }
        if saw_text && element.space == XmlSpace::Undecided {
            element.space = XmlSpace::Text;
        }
        element.push(Value::string(text.as_str()), true);
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterText {
    EndTag,
    /// An entity that stays a node of its own.
    Entity,
    OtherMarkup,
}

/// How libxml2 treats blanks in an element (its `ctxt->space`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum XmlSpace {
    Undecided,
    /// The element has text, so its blanks are text too.
    Text,
    /// `xml:space="default"`.
    Default,
    /// `xml:space="preserve"`.
    Preserve,
}

struct OpenXmlElement {
    tag: String,
    attributes: Vec<Value>,
    children: Vec<Value>,
    starts_with_text: bool,
    ends_with_text: bool,
    space: XmlSpace,
}

impl OpenXmlElement {
    fn push(&mut self, child: Value, is_text: bool) {
        self.starts_with_text |= is_text && self.children.is_empty();
        self.ends_with_text = is_text;
        self.children.push(child);
    }

    /// libxml2's `areBlanks`.
    fn ignores_blanks(&self, next: AfterText) -> bool {
        !matches!(self.space, XmlSpace::Text | XmlSpace::Preserve)
            && next != AfterText::Entity
            && !(self.children.is_empty() && next == AfterText::EndTag)
            && !self.starts_with_text
            && !self.ends_with_text
    }
}

/// The entities that a document may use although their text is not known here.
#[derive(Default)]
struct UnreadEntities {
    declared: Vec<String>,
    /// The document type names another file, which may declare any entity.
    any: bool,
}

impl UnreadEntities {
    fn from_doctype(doctype: &str, standalone: bool) -> Self {
        let (name, subset) = doctype.split_once('[').unwrap_or((doctype, ""));
        let external = name
            .split_ascii_whitespace()
            .nth(1)
            .is_some_and(|word| word.starts_with("SYSTEM") || word.starts_with("PUBLIC"));
        Self {
            declared: subset
                .split("<!ENTITY")
                .skip(1)
                .filter_map(|declaration| declaration.split_ascii_whitespace().next())
                .map(str::to_string)
                .collect(),
            any: !standalone && (external || subset.contains('%')),
        }
    }

    fn contains(&self, name: &str) -> bool {
        self.any || self.declared.iter().any(|declared| declared == name)
    }
}

/// The value of a parsed document, like GNU `parse_region' (src/xml.c): when
/// more than one of NODES is not nil, a `(top ...)' list of them unless
/// DISCARD_COMMENTS, else ROOT.
fn document_value(nodes: Vec<Value>, root: Option<Value>, discard_comments: bool) -> Value {
    let mut top = vec![Value::symbol("top"), Value::NIL];
    if let Some((&last, before)) = nodes.split_last() {
        top.extend(before.iter().filter(|node| !node.is_nil()));
        top.push(last);
    }
    if discard_comments || top.len() < 4 {
        root.unwrap_or(Value::NIL)
    } else {
        Value::list(top)
    }
}

#[cfg_attr(feature = "test-support", visibility::make(pub))]
/// Parse region using quick-xml and return Elisp parse tree.
fn parse_xml_region(data: &[u8], discard_comments: bool) -> Option<Value> {
    use quick_xml::Reader;
    use quick_xml::events::Event;

    let data = normalize_line_ends(data);
    let mut reader = Reader::from_reader(data.as_ref());
    reader.config_mut().trim_text(false);
    reader.config_mut().check_comments = true;

    let mut stack: Vec<OpenXmlElement> = Vec::new();
    let mut document: Vec<Value> = Vec::new();
    let mut root: Option<Value> = None;
    let mut scopes = NamespaceScopes::default();
    let mut pending = PendingText::default();
    let mut entities = UnreadEntities::default();
    let mut standalone = false;

    loop {
        let event = reader.read_event().ok()?;
        let after_text = match event {
            Event::Text(_) => None,
            Event::GeneralRef(ref e) => {
                // libxml2 substitutes the reference into the character data it
                // is accumulating, so this belongs to the SAME text node as the
                // characters around it.
                let name = e.decode().ok()?;
                match quick_xml::escape::unescape(&format!("&{name};")) {
                    Ok(resolved) => {
                        pending.text.push_str(resolved.as_ref());
                        pending.saw_reference = true;
                        None
                    }
                    Err(_) if entities.contains(&name) => Some(AfterText::Entity),
                    Err(_) => return None,
                }
            }
            Event::End(_) => Some(AfterText::EndTag),
            _ => Some(AfterText::OtherMarkup),
        };
        if let Some(next) = after_text
            && !pending.flush(&mut stack, next)
        {
            return None;
        }
        let node = match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                if stack.is_empty() && root.is_some() {
                    return None;
                }
                // Push this element's namespace declarations before resolving
                // its own qname, so a prefix declared and used on the same
                // element (`<p:root xmlns:p=...>`) resolves correctly.
                scopes.frames.push(collect_ns_declarations(e.attributes()));
                let name = e.name();
                let raw_tag = String::from_utf8_lossy(name.as_ref());
                if raw_tag.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '.'))
                    || raw_tag.contains(['<', '&'])
                {
                    return None;
                }
                let inherited = match stack.last().map(|parent| parent.space) {
                    None | Some(XmlSpace::Text) => XmlSpace::Undecided,
                    Some(space) => space,
                };
                let element = OpenXmlElement {
                    tag: scopes.resolve(raw_tag.as_ref()),
                    attributes: parse_xml_attributes(e.attributes(), &scopes, &entities)?,
                    children: Vec::new(),
                    starts_with_text: false,
                    ends_with_text: false,
                    space: declared_space(e.attributes()).unwrap_or(inherited),
                };
                if matches!(event, Event::Start(_)) {
                    stack.push(element);
                    continue;
                }
                scopes.frames.pop();
                make_element_node(&element.tag, element.attributes, element.children)
            }
            Event::End(_) => {
                scopes.frames.pop();
                let element = stack.pop()?;
                make_element_node(&element.tag, element.attributes, element.children)
            }
            Event::Text(ref e) => {
                let decoded = e.decode().ok()?;
                let text = quick_xml::escape::unescape(decoded.as_ref()).ok()?;
                if text.contains("]]>") {
                    return None;
                }
                pending.text.push_str(text.as_ref());
                pending.saw_text |= !text.is_empty();
                continue;
            }
            Event::GeneralRef(_) if after_text.is_none() => continue,
            // libxml2 keeps a CDATA section as its own XML_CDATA_SECTION_NODE,
            // which GNU turns into its own string child (`src/xml.c:158-160`),
            // so it does NOT join the text around it.
            Event::CData(ref e) if !stack.is_empty() => {
                Value::string(String::from_utf8_lossy(e.as_ref()).as_ref())
            }
            Event::CData(_) => return None,
            Event::Comment(ref e) => comment_value(String::from_utf8_lossy(e).as_ref()),
            // GNU `make_dom' returns nil for a node of any other type.
            Event::PI(_) | Event::GeneralRef(_) => Value::NIL,
            Event::Eof => break,
            Event::Decl(ref e) if stack.is_empty() && document.is_empty() => {
                standalone = matches!(e.standalone(), Some(Ok(value)) if value.as_ref() == b"yes");
                continue;
            }
            Event::DocType(ref e) if stack.is_empty() && root.is_none() => {
                entities = UnreadEntities::from_doctype(&e.decode().ok()?, standalone);
                continue;
            }
            Event::Decl(_) | Event::DocType(_) => return None,
        };
        match stack.last_mut() {
            Some(parent) => parent.push(node, false),
            None => {
                if matches!(event, Event::End(_) | Event::Empty(_)) {
                    root = Some(node);
                }
                document.push(node);
            }
        }
    }

    if !stack.is_empty() {
        return None;
    }
    let root = root?;
    Some(document_value(document, Some(root), discard_comments))
}

/// XML passes every line end on as a newline.
fn normalize_line_ends(data: &[u8]) -> Cow<'_, [u8]> {
    if memchr::memchr(b'\r', data).is_none() {
        return Cow::Borrowed(data);
    }
    let mut normalized = Vec::with_capacity(data.len());
    for (index, &byte) in data.iter().enumerate() {
        match byte {
            b'\r' if data.get(index + 1) == Some(&b'\n') => {}
            b'\r' => normalized.push(b'\n'),
            _ => normalized.push(byte),
        }
    }
    Cow::Owned(normalized)
}

fn declared_space(attributes: quick_xml::events::attributes::Attributes<'_>) -> Option<XmlSpace> {
    let space = attributes
        .flatten()
        .find(|attribute| attribute.key.as_ref() == b"xml:space")?;
    match space.value.as_ref() {
        b"default" => Some(XmlSpace::Default),
        b"preserve" => Some(XmlSpace::Preserve),
        _ => None,
    }
}

/// Collect the namespace-prefix declarations on a single element: every
/// `xmlns:PREFIX="..."` contributes `PREFIX`, and a bare `xmlns="..."`
/// contributes the empty string (a default namespace, which is recorded but
/// never strips a prefix). Matches libxml2, which consumes these as namespace
/// nodes rather than ordinary attributes.
fn collect_ns_declarations(attrs: quick_xml::events::attributes::Attributes<'_>) -> Vec<String> {
    let mut decls = Vec::new();
    for attr in attrs.flatten() {
        let key = attr.key.as_ref();
        if key == b"xmlns" {
            decls.push(String::new());
        } else if let Some(prefix) = key.strip_prefix(b"xmlns:") {
            decls.push(String::from_utf8_lossy(prefix).into_owned());
        }
    }
    decls
}

/// Parse XML attributes into a list of dotted pairs. Namespace-declaration
/// attributes (`xmlns`, `xmlns:*`) are dropped, and any remaining attribute
/// name carrying a declared namespace prefix is resolved to its local name —
/// reproducing the property list libxml2 hands to GNU's `make_dom`.  None when
/// an attribute is not well-formed.
fn parse_xml_attributes(
    attrs: quick_xml::events::attributes::Attributes<'_>,
    scopes: &NamespaceScopes,
    entities: &UnreadEntities,
) -> Option<Vec<Value>> {
    let mut result = Vec::new();
    for attr in attrs {
        let attr = attr.ok()?;
        let key = attr.key.as_ref();
        if attr.value.contains(&b'<') {
            return None;
        }
        // Drop namespace declarations; they are not ordinary attributes.
        if key == b"xmlns" || key.starts_with(b"xmlns:") {
            continue;
        }
        let raw_key = String::from_utf8_lossy(key);
        let key = scopes.resolve(raw_key.as_ref());
        let val = attr
            .normalized_value_with(quick_xml::XmlVersion::Implicit1_0, 1, |name| {
                quick_xml::escape::resolve_predefined_entity(name)
                    .or_else(|| entities.contains(name).then_some(""))
            })
            .ok()?;
        result.push(Value::cons(
            Value::from_sym_id(intern(&key)),
            Value::string(val.as_ref()),
        ));
    }
    Some(result)
}

fn is_xml_blank_text(text: &str) -> bool {
    text.bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
}

/// Build an Elisp element node: (tag-name ((attr . val) ...) children...)
fn make_element_node(tag: &str, attrs: Vec<Value>, children: Vec<Value>) -> Value {
    let attr_list = if attrs.is_empty() {
        Value::NIL
    } else {
        Value::list(attrs)
    };
    let mut elements = vec![Value::from_sym_id(intern(tag)), attr_list];
    elements.extend(children);
    Value::list(elements)
}

// ---------------------------------------------------------------------------
// HTML parsing
// ---------------------------------------------------------------------------

#[cfg_attr(feature = "test-support", visibility::make(pub))]
/// Parse region as HTML and return Elisp parse tree.
fn parse_html_region(data: &[u8], discard_comments: bool) -> Value {
    let (document, root) = html::parse_html(data);
    document_value(document, root, discard_comments)
}

/// Build `(comment nil TEXT)`.
fn comment_value(text: &str) -> Value {
    Value::list(vec![
        Value::symbol("comment"),
        Value::NIL,
        Value::string(text),
    ])
}

// ---------------------------------------------------------------------------
// Builtin functions
// ---------------------------------------------------------------------------

/// (libxml-available-p) → t
#[doc(hidden)]
pub fn builtin_libxml_available_p(args: &[Value]) -> EvalResult {
    expect_args("libxml-available-p", &args, 0)?;
    Ok(Value::T)
}

/// (libxml-parse-html-region &optional START END BASE-URL DISCARD-COMMENTS)
#[doc(hidden)]
pub fn builtin_libxml_parse_html_region<H: EditHost>(host: &mut H, args: &[Value]) -> EvalResult {
    expect_max_args("libxml-parse-html-region", &args, 4)?;
    let (edit, _vars) = host.edit_and_vars();
    let Some((buffer_id, byte_range)) = validate_region_byte_bounds(&mut edit.buffers, &args)?
    else {
        return Ok(Value::NIL);
    };
    // GNU `parse_region` calls `validate_region` before checking BASE-URL.
    validate_base_url(&args)?;
    let discard_comments = args.get(3).is_some_and(|v| v.is_truthy());

    let bytes = read_region_bytes(&mut edit.buffers, buffer_id, byte_range)?;
    if bytes.is_empty() {
        return Ok(Value::NIL);
    }

    Ok(parse_html_region(&bytes, discard_comments))
}

/// (libxml-parse-xml-region &optional START END BASE-URL DISCARD-COMMENTS)
#[doc(hidden)]
pub fn builtin_libxml_parse_xml_region<H: EditHost>(host: &mut H, args: &[Value]) -> EvalResult {
    expect_max_args("libxml-parse-xml-region", &args, 4)?;
    let (edit, _vars) = host.edit_and_vars();
    let Some((buffer_id, byte_range)) = validate_region_byte_bounds(&mut edit.buffers, &args)?
    else {
        return Ok(Value::NIL);
    };
    // GNU `parse_region` calls `validate_region` before checking BASE-URL.
    validate_base_url(&args)?;
    let discard_comments = args.get(3).is_some_and(|v| v.is_truthy());

    let bytes = read_region_bytes(&mut edit.buffers, buffer_id, byte_range)?;
    if bytes.is_empty() {
        return Ok(Value::NIL);
    }

    match parse_xml_region(&bytes, discard_comments) {
        Some(val) => Ok(val),
        None => Ok(Value::NIL),
    }
}

#[cfg(test)]
#[path = "tests/xml_test.rs"]
mod tests;
