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

/// Effective `xml:space` mode inherited along the open-element stack,
/// matching libxml2 `parser.c` (`xmlParseAttribute` + `areBlanks`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum XmlSpaceMode {
    /// No ancestor (nor this element) specified `xml:space`.
    Auto,
    /// Explicit `xml:space="default"` in effect.
    Default,
    /// Explicit `xml:space="preserve"` in effect.
    Preserve,
}

/// Open XML element frame tracking libxml2 `XML_PARSE_NOBLANKS` (`areBlanks`)
/// child state and inherited `xml:space` mode.
///
/// Under libxml2 `XML_PARSE_NOBLANKS` (`src/xml.c:226-227` + libxml2
/// `parser.c:areBlanks`), a whitespace-only character-data run inside an
/// element is preserved if and only if:
/// - `XmlSpaceMode::Preserve`: always preserved;
/// - `XmlSpaceMode::Default`: preserved when the element's first or last
///   child so far is an `XML_TEXT_NODE`, or the blank run is the sole content
///   immediately before the end tag (`<a> </a>`);
/// - `XmlSpaceMode::Auto`: preserved when any earlier `XML_TEXT_NODE`
///   (distinct from element, comment, CDATA, or PI) has been seen in this
///   element, or the blank run is the sole content immediately before the end
///   tag (`<a> </a>`).
struct XmlElementFrame {
    tag: String,
    attrs: Vec<Value>,
    children: Vec<Value>,
    space_mode: XmlSpaceMode,
    first_child_is_text: Option<bool>,
    last_child_is_text: bool,
    has_text_node: bool,
    has_any_child: bool,
}

impl XmlElementFrame {
    fn new(tag: String, attrs: Vec<Value>, space_mode: XmlSpaceMode) -> Self {
        Self {
            tag,
            attrs,
            children: Vec::new(),
            space_mode,
            first_child_is_text: None,
            last_child_is_text: false,
            has_text_node: false,
            has_any_child: false,
        }
    }

    fn should_keep_blank(&self, at_end_tag: bool) -> bool {
        match self.space_mode {
            XmlSpaceMode::Preserve => true,
            XmlSpaceMode::Default => {
                self.first_child_is_text == Some(true)
                    || self.last_child_is_text
                    || (at_end_tag && !self.has_any_child)
            }
            XmlSpaceMode::Auto => self.has_text_node || (at_end_tag && !self.has_any_child),
        }
    }

    fn push_text(&mut self, text: &str) {
        self.children.push(Value::string(text));
        self.first_child_is_text.get_or_insert(true);
        self.last_child_is_text = true;
        self.has_text_node = true;
        self.has_any_child = true;
    }

    fn push_non_text_child(&mut self, value: Value) {
        self.children.push(value);
        self.first_child_is_text.get_or_insert(false);
        self.last_child_is_text = false;
        self.has_any_child = true;
    }

    fn into_node(self) -> Value {
        make_element_node(&self.tag, self.attrs, self.children)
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
}

impl PendingText {
    fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Emit the accumulated run into the current element frame following
    /// libxml2 `areBlanks()` semantics, or reject non-blank character data
    /// appearing outside the root element (which is not well-formed XML and
    /// makes libxml2 return `NULL`).
    fn flush(&mut self, stack: &mut [XmlElementFrame], at_end_tag: bool) -> Option<()> {
        if self.is_empty() {
            return Some(());
        }
        let text = std::mem::take(&mut self.text);
        let saw_reference = std::mem::replace(&mut self.saw_reference, false);
        let is_blank = !saw_reference && is_xml_blank_text(&text);
        if let Some(frame) = stack.last_mut() {
            if !is_blank || frame.should_keep_blank(at_end_tag) {
                frame.push_text(text.as_str());
            }
            Some(())
        } else if is_blank {
            // Whitespace in the XML prolog/epilog is valid Misc and ignored.
            Some(())
        } else {
            // Non-blank text outside the document element is malformed XML.
            None
        }
    }
}

#[cfg_attr(feature = "test-support", visibility::make(pub))]
/// Parse region using quick-xml and return Elisp parse tree.
///
/// libxml2 refuses a document that holds anything but the characters of XML,
/// wherever it stands, and GNU then returns nil.
fn parse_xml_region(data: &[u8], discard_comments: bool) -> Option<Value> {
    use quick_xml::Reader;
    use quick_xml::events::Event;

    let source = std::str::from_utf8(data).ok()?;
    if !source.chars().all(is_xml_character) {
        return None;
    }
    let mut reader = Reader::from_str(source);
    reader.config_mut().trim_text(false);

    let mut stack: Vec<XmlElementFrame> = Vec::new();
    let mut top_level: Vec<Value> = Vec::new();
    let mut root_element_count: usize = 0;
    let mut has_top_level_comments = false;
    let mut scopes = NamespaceScopes::default();
    let mut pending = PendingText::default();
    let mut entities = EntityDeclarations::Predefined;

    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => entities = EntityDeclarations::MaybeInDtd,
            Ok(Event::Start(ref e)) => {
                pending.flush(&mut stack, false)?;
                if stack.is_empty() {
                    root_element_count += 1;
                    if root_element_count > 1 {
                        return None;
                    }
                }
                // Push this element's namespace declarations before resolving
                // its own qname, so a prefix declared and used on the same
                // element (`<p:root xmlns:p=...>`) resolves correctly.
                scopes.frames.push(collect_ns_declarations(e.attributes())?);
                let name = e.name();
                let tag = scopes.resolve(std::str::from_utf8(name.as_ref()).ok()?);
                let inherited_space = stack
                    .last()
                    .map_or(XmlSpaceMode::Auto, |frame| frame.space_mode);
                let (attrs, space_mode) =
                    parse_xml_attributes(e.attributes(), &scopes, inherited_space, entities)?;
                stack.push(XmlElementFrame::new(tag, attrs, space_mode));
            }
            Ok(Event::Empty(ref e)) => {
                pending.flush(&mut stack, false)?;
                if stack.is_empty() {
                    root_element_count += 1;
                    if root_element_count > 1 {
                        return None;
                    }
                }
                // Empty elements open and close immediately; their declarations
                // only scope their own qname/attributes, so push/resolve/pop.
                scopes.frames.push(collect_ns_declarations(e.attributes())?);
                let name = e.name();
                let tag = scopes.resolve(std::str::from_utf8(name.as_ref()).ok()?);
                let inherited_space = stack
                    .last()
                    .map_or(XmlSpaceMode::Auto, |frame| frame.space_mode);
                let (attrs, _) =
                    parse_xml_attributes(e.attributes(), &scopes, inherited_space, entities)?;
                scopes.frames.pop();
                let node = make_element_node(&tag, attrs, Vec::new());
                if let Some(frame) = stack.last_mut() {
                    frame.push_non_text_child(node);
                } else {
                    top_level.push(node);
                }
            }
            Ok(Event::End(_)) => {
                pending.flush(&mut stack, true)?;
                scopes.frames.pop();
                let frame = stack.pop()?;
                let node = frame.into_node();
                if let Some(parent) = stack.last_mut() {
                    parent.push_non_text_child(node);
                } else {
                    top_level.push(node);
                }
            }
            Ok(Event::Text(ref e)) => {
                let decoded = e.decode().ok()?;
                let text = quick_xml::escape::unescape(decoded.as_ref()).ok()?;
                pending.text.push_str(text.as_ref());
            }
            Ok(Event::GeneralRef(ref e)) => {
                // libxml2 substitutes the reference into the character data it
                // is accumulating, so this belongs to the SAME text node as the
                // characters around it.
                let name = e.decode().ok()?;
                let reference = format!("&{name};");
                let resolved = quick_xml::escape::unescape(&reference).ok()?;
                if !resolved.chars().all(is_xml_character) {
                    return None;
                }
                pending.text.push_str(resolved.as_ref());
                pending.saw_reference = true;
            }
            Ok(Event::CData(ref e)) => {
                // libxml2 keeps a CDATA section as its own
                // XML_CDATA_SECTION_NODE (distinct from XML_TEXT_NODE for
                // `areBlanks()`), which GNU `make_dom` (`src/xml.c:158-161`)
                // turns into its own string child (including `""` when empty).
                pending.flush(&mut stack, false)?;
                let frame = stack.last_mut()?;
                let text = std::str::from_utf8(e.as_ref()).ok()?;
                frame.push_non_text_child(Value::string(text));
            }
            Ok(Event::PI(_)) => {
                // Processing instructions are non-text markup for `areBlanks()`
                // and GNU `make_dom` (`src/xml.c:173-174`) maps `XML_PI_NODE`
                // inside an element to `Qnil`.
                pending.flush(&mut stack, false)?;
                if let Some(frame) = stack.last_mut() {
                    frame.push_non_text_child(Value::NIL);
                }
            }
            Ok(Event::Comment(ref e)) => {
                pending.flush(&mut stack, false)?;
                if discard_comments && stack.is_empty() {
                    continue;
                }
                let text = std::str::from_utf8(e).ok()?;
                let node = Value::list(vec![
                    Value::symbol("comment"),
                    Value::NIL,
                    Value::string(text),
                ]);
                if let Some(frame) = stack.last_mut() {
                    frame.push_non_text_child(node);
                } else {
                    has_top_level_comments = true;
                    top_level.push(node);
                }
            }
            Ok(Event::Eof) => {
                pending.flush(&mut stack, false)?;
                break;
            }
            Err(_) => return None,
            _ => continue,
        }
    }

    if !stack.is_empty() || root_element_count != 1 {
        return None;
    }

    if has_top_level_comments && top_level.len() > 1 {
        Some(Value::list(
            std::iter::once(Value::symbol("top"))
                .chain(std::iter::once(Value::NIL))
                .chain(top_level)
                .collect(),
        ))
    } else {
        Some(top_level.remove(0))
    }
}

/// Collect the namespace-prefix declarations on a single element: every
/// `xmlns:PREFIX="..."` contributes `PREFIX`, and a bare `xmlns="..."`
/// contributes the empty string (a default namespace, which is recorded but
/// never strips a prefix). Matches libxml2, which consumes these as namespace
/// nodes rather than ordinary attributes. Returns `None` on malformed
/// attribute syntax (e.g. unquoted values).
fn collect_ns_declarations(
    attrs: quick_xml::events::attributes::Attributes<'_>,
) -> Option<Vec<String>> {
    let mut decls = Vec::new();
    for attr in attrs {
        let attr = attr.ok()?;
        let key = attr.key.as_ref();
        if key == b"xmlns" {
            decls.push(String::new());
        } else if let Some(prefix) = key.strip_prefix(b"xmlns:") {
            decls.push(std::str::from_utf8(prefix).ok()?.to_owned());
        }
    }
    Some(decls)
}

/// Where the entities that a document refers to can be declared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EntityDeclarations {
    /// The document has no DTD, so only the five entities of XML itself exist.
    Predefined,
    /// The document has a DTD, which is not read.
    MaybeInDtd,
}

/// The value of ATTRIBUTE, or `None` when XML does not allow it: a character
/// that XML does not have, a reference that names no character, a lone `&`, or
/// an entity that cannot be declared anywhere.  A reference to an entity that
/// the DTD may declare stays as it is written.
fn attribute_value(
    attribute: &quick_xml::events::attributes::Attribute<'_>,
    entities: EntityDeclarations,
) -> Option<String> {
    use quick_xml::escape::EscapeError;

    let value = match (
        attribute.normalized_value(quick_xml::XmlVersion::Implicit1_0),
        entities,
    ) {
        (Ok(value), _) => value.into_owned(),
        (
            Err(quick_xml::Error::Escape(EscapeError::UnrecognizedEntity(..))),
            EntityDeclarations::MaybeInDtd,
        ) => std::str::from_utf8(&attribute.value).ok()?.to_owned(),
        (Err(_), _) => return None,
    };
    value.chars().all(is_xml_character).then_some(value)
}

/// Parse XML attributes into a list of dotted pairs. Namespace-declaration
/// attributes (`xmlns`, `xmlns:*`) are dropped, and any remaining attribute
/// name carrying a declared namespace prefix is resolved to its local name —
/// reproducing the property list libxml2 hands to GNU's `make_dom`. Returns
/// `None` on malformed attribute syntax (e.g. unquoted values).
fn parse_xml_attributes(
    attrs: quick_xml::events::attributes::Attributes<'_>,
    scopes: &NamespaceScopes,
    inherited_space: XmlSpaceMode,
    entities: EntityDeclarations,
) -> Option<(Vec<Value>, XmlSpaceMode)> {
    let mut result = Vec::new();
    let mut space_mode = inherited_space;
    for attr in attrs {
        let attr = attr.ok()?;
        let key = attr.key.as_ref();
        // Drop namespace declarations; they are not ordinary attributes.
        if key == b"xmlns" || key.starts_with(b"xmlns:") {
            continue;
        }
        let raw_key = std::str::from_utf8(key).ok()?;
        let val = attribute_value(&attr, entities)?;
        if key == b"xml:space" {
            match val.as_str() {
                "preserve" => space_mode = XmlSpaceMode::Preserve,
                "default" => space_mode = XmlSpaceMode::Default,
                _ => {}
            }
        }
        let resolved_key = scopes.resolve(raw_key);
        result.push(Value::cons(
            Value::from_sym_id(intern(&resolved_key)),
            Value::string(&val),
        ));
    }
    Some((result, space_mode))
}

/// The production `Char` of XML 1.0: what a document may contain, whether
/// written out or as a character reference.
fn is_xml_character(character: char) -> bool {
    matches!(
        character,
        '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..
    )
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
///
/// Like GNU `parse_region' (src/xml.c), comments outside the root element make
/// the result a `(top ...)' list unless DISCARD-COMMENTS is non-nil.
fn parse_html_region(data: &[u8], discard_comments: bool) -> Value {
    let (document, root) = html::parse_html(data);
    if discard_comments || document.len() < 2 {
        return root.unwrap_or(Value::NIL);
    }
    let mut top = vec![Value::symbol("top"), Value::NIL];
    top.extend(document);
    Value::list(top)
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
