use super::*;

use neovm_value::value::Value;

use neovm_value::error::FlowKind;

#[test]
fn libxml_parse_xml_region_arity_and_nil_returns() {
    crate::test_utils::init_test_tracing();
    let mut ctx = make_ctx();

    // No args, no buffer → nil
    assert_eq!(
        builtin_libxml_parse_xml_region(&mut ctx, &[]).unwrap(),
        Value::NIL
    );
    assert_eq!(
        builtin_libxml_parse_xml_region(&mut ctx, &[Value::NIL]).unwrap(),
        Value::NIL
    );

    // Too many args → error
    let wrong_arity = builtin_libxml_parse_xml_region(
        &mut ctx,
        &[
            Value::fixnum(1),
            Value::fixnum(1),
            Value::NIL,
            Value::NIL,
            Value::NIL,
        ],
    )
    .unwrap_err();
    match wrong_arity.into_kind() {
        FlowKind::Signal(sig) => {
            assert_eq!(sig.symbol_name(), "wrong-number-of-arguments");
            assert_eq!(
                sig.data,
                vec![Value::symbol("libxml-parse-xml-region"), Value::fixnum(5)]
            );
        }
        other => panic!("unexpected flow: {other:?}"),
    }

    // Wrong type for START → error
    let wrong_type =
        builtin_libxml_parse_xml_region(&mut ctx, &[Value::string("x"), Value::fixnum(1)])
            .unwrap_err();
    match wrong_type.into_kind() {
        FlowKind::Signal(sig) => {
            assert_eq!(sig.symbol_name(), "wrong-type-argument");
            assert_eq!(
                sig.data,
                vec![Value::symbol("integer-or-marker-p"), Value::string("x")]
            );
        }
        other => panic!("unexpected flow: {other:?}"),
    }

    // Wrong type for BASE-URL → error (validated before buffer access)
    let wrong_base =
        builtin_libxml_parse_xml_region(&mut ctx, &[Value::NIL, Value::NIL, Value::fixnum(42)])
            .unwrap_err();
    match wrong_base.into_kind() {
        FlowKind::Signal(sig) => {
            assert_eq!(sig.symbol_name(), "wrong-type-argument");
            assert_eq!(sig.data, vec![Value::symbol("stringp"), Value::fixnum(42)]);
        }
        other => panic!("unexpected flow: {other:?}"),
    }
}

#[test]
fn libxml_parse_html_region_arity_and_nil_returns() {
    crate::test_utils::init_test_tracing();
    let mut ctx = make_ctx();

    // No args, no buffer → nil
    assert_eq!(
        builtin_libxml_parse_html_region(&mut ctx, &[]).unwrap(),
        Value::NIL
    );
    assert_eq!(
        builtin_libxml_parse_html_region(&mut ctx, &[Value::NIL]).unwrap(),
        Value::NIL
    );

    // Too many args → error
    let wrong_arity = builtin_libxml_parse_html_region(
        &mut ctx,
        &[
            Value::fixnum(1),
            Value::fixnum(1),
            Value::NIL,
            Value::NIL,
            Value::NIL,
        ],
    )
    .unwrap_err();
    match wrong_arity.into_kind() {
        FlowKind::Signal(sig) => {
            assert_eq!(sig.symbol_name(), "wrong-number-of-arguments");
            assert_eq!(
                sig.data,
                vec![Value::symbol("libxml-parse-html-region"), Value::fixnum(5)]
            );
        }
        other => panic!("unexpected flow: {other:?}"),
    }

    // Wrong type for START → error
    let wrong_type =
        builtin_libxml_parse_html_region(&mut ctx, &[Value::string("x"), Value::fixnum(1)])
            .unwrap_err();
    match wrong_type.into_kind() {
        FlowKind::Signal(sig) => {
            assert_eq!(sig.symbol_name(), "wrong-type-argument");
            assert_eq!(
                sig.data,
                vec![Value::symbol("integer-or-marker-p"), Value::string("x")]
            );
        }
        other => panic!("unexpected flow: {other:?}"),
    }

    // Wrong type for BASE-URL → error (validated before buffer access)
    let wrong_base =
        builtin_libxml_parse_html_region(&mut ctx, &[Value::NIL, Value::NIL, Value::fixnum(42)])
            .unwrap_err();
    match wrong_base.into_kind() {
        FlowKind::Signal(sig) => {
            assert_eq!(sig.symbol_name(), "wrong-type-argument");
            assert_eq!(sig.data, vec![Value::symbol("stringp"), Value::fixnum(42)]);
        }
        other => panic!("unexpected flow: {other:?}"),
    }
}

/// `zlib-decompress-region` inserts RAW BYTES, never decoded characters.
///
/// GNU inserts the inflate output with `insert_from_gap (decompressed,
/// decompressed, 0, false)` (src/decompress.c:311) -- nchars EQUALS nbytes,
/// because the function is defined only for unibyte buffers, where "character
/// positions and bytes are the same" (its own comment). Treating the output as
/// multibyte text collapses each multibyte sequence to a single character and
/// then narrows it to one byte, so `Omega' (U+03A9, CE A9) arrives as the lone
/// byte A9 and a 4-byte emoji arrives as NUL. That is silent corruption of any
/// compressed non-ASCII payload, which is how it stayed hidden: `jka-compr'
/// shells out to gzip and never touches this path.
///
/// The fixture is "A<U+03A9>B<U+4F60>C<U+1F600>D\n" gzipped, whose plain bytes
/// are 65 206 169 66 228 189 160 67 240 159 152 128 68 10 -- deliberately one
/// 2-byte, one 3-byte and one 4-byte sequence. The 4-byte one carries its
/// weight: U+1F600 truncated to a byte is 0x00, and a NUL in the middle of the
/// output is the corruption most likely to be misread later as an empty or
/// terminated result rather than as damaged data.
#[test]
fn zlib_decompress_region_inserts_raw_bytes_not_decoded_characters() {
    crate::test_utils::init_test_tracing();
    let result = crate::test_utils::runtime_startup_eval_one(
        r#"(with-temp-buffer
             (set-buffer-multibyte nil)
             (dolist (byte '(31 139 8 0 0 0 0 0 2 255 115 60 183 210 233 201
                             222 5 206 31 230 207 104 112 225 2 0 78 227 62
                             114 14 0 0 0))
               (insert byte))
             (list (zlib-decompress-region (point-min) (point-max))
                   (string-to-list (buffer-string))))"#,
    );
    assert_eq!(
        result, "OK (t (65 206 169 66 228 189 160 67 240 159 152 128 68 10))",
        "every decompressed byte must survive; a multibyte-decoded reading \
         collapsed 206 169 to 169, 228 189 160 to 96, and 240 159 152 128 to NUL"
    );
}

/// libxml2 substitutes predefined entities and character references straight
/// into the character data it is building, so an element whose text contains
/// `&amp;` still reaches GNU's `make_dom` (`src/xml.c:123-160`) as ONE
/// `XML_TEXT_NODE` and comes back as one string child.
///
/// `quick_xml` reports the reference as a separate `Event::GeneralRef`, so
/// without re-joining the run Neomacs both dropped the resolved character and
/// handed the caller three children where GNU hands one.
/// `citeproc-term--from-xml-frag` branches on exactly that count
/// (`(if (= (length frag) 2) ...)`) while parsing the CSL locale's
/// `<term name="editortranslator" form="verb">edited &amp; translated by</term>`,
/// and on the split it called `cl-caddr` on the string `"edited "` -- the
/// `(wrong-type-argument listp "edited ")` org-ref's CSL export raised.
///
/// A CDATA section stays its own node in libxml2, so it does NOT join the run.
///
/// Every expected value here was produced by running the input through GNU
/// Emacs 31.0.90's `libxml-parse-xml-region`.
#[test]
fn xml_entity_references_join_the_surrounding_text_node_like_libxml2() {
    crate::test_utils::init_test_tracing();
    let cases: &[(&str, &str)] = &[
        (
            r#"<r><term form="verb">edited &amp; translated by</term></r>"#,
            r#"(r nil (term ((form . "verb")) "edited & translated by"))"#,
        ),
        (r#"<r><t>a&lt;b&gt;c</t></r>"#, r#"(r nil (t nil "a<b>c"))"#),
        // Character references resolve the same way.
        (r#"<r><t>&#65;&#x42;C</t></r>"#, r#"(r nil (t nil "ABC"))"#),
        (r#"<r><t>&amp;</t></r>"#, r#"(r nil (t nil "&"))"#),
        // A run that resolved a reference is never ignorable whitespace, even
        // though `XML_PARSE_NOBLANKS` would drop the spaces on their own.
        (r#"<r><t> &amp; </t></r>"#, r#"(r nil (t nil " & "))"#),
        // An element boundary still ends the run.
        (
            r#"<r><t>x<b/>y</t></r>"#,
            r#"(r nil (t nil "x" (b nil) "y"))"#,
        ),
        // CDATA is its own node in libxml2 and stays a separate string.
        (
            r#"<r><t><![CDATA[raw]]>tail</t></r>"#,
            r#"(r nil (t nil "raw" "tail"))"#,
        ),
        // Whitespace-only text between elements is still dropped.
        ("<r>\n  <t>v</t>\n</r>", r#"(r nil (t nil "v"))"#),
    ];
    for (input, expected) in cases {
        let parsed = parse_xml_region(input.as_bytes(), false).expect("parse");
        assert_eq!(
            crate::emacs_core::print::print_value(&parsed),
            *expected,
            "input: {input}"
        );
    }
}

/// Every expected value is what GNU Emacs returns for the page; where dropping
/// the comments outside the root element changes it, both values follow.
#[test]
fn html_pages_get_the_tree_of_libxml2() {
    crate::test_utils::init_test_tracing();
    let _ctx = make_ctx();
    let cases: &[(&[u8], &str)] = &[
        (
            b"<ul><li>a<li>b<ul><li>c</ul><li>d</ul>",
            "(html nil (body nil (ul nil (li nil \"a\") (li nil \"b\" (ul nil (li nil \"c\"))) (li nil \"d\"))))",
        ),
        (
            b"<p>a<p>b<div>c</div>d",
            "(html nil (body nil (p nil \"a\") (p nil \"b\") (div nil \"c\") \"d\"))",
        ),
        (
            b"<table><tr><td>a<td>b<tr><th>c<tbody><tr><td><table><tr><td>d</table>e</table>",
            "(html nil (body nil (table nil (tr nil (td nil \"a\") (td nil \"b\")) (tr nil (th nil \"c\")) (tbody nil (tr nil (td nil (table nil (tr nil (td nil \"d\"))) \"e\"))))))",
        ),
        (
            b"<dl><dt>a<dd>b<dt>c</dl><select><option>x<option selected>y</select>",
            "(html nil (body nil (dl nil (dt nil \"a\") (dd nil \"b\") (dt nil \"c\")) (select nil (option nil \"x\") (option ((selected . \"selected\")) \"y\"))))",
        ),
        (
            b"<b><i>a</b>b</i><div><span>c</div>d</span></foo>",
            "(html nil (body nil (b nil (i nil \"a\")) \"b\" (div nil (span nil \"c\")) \"d\"))",
        ),
        (
            b"<div><td>a</div></td>b",
            "(html nil (body nil (div nil (td nil \"a\") \"b\")))",
        ),
        (
            b"<ul>\n <li>\n  a <b>b</b> <i>c</i>\n </li>\n</ul>\n",
            "(html nil (body nil (ul nil (li nil \"\n  a \" (b nil \"b\") \" \" (i nil \"c\") \"\n \") \"\n\")))",
        ),
        (
            b"<INPUT Checked Value=a data-x value=b foo='' /><br/><p/>a",
            "(html nil (body nil (input ((checked . \"checked\") (value . \"a\") (foo . \"\"))) (br nil) (p nil) \"a\"))",
        ),
        (
            b"<html lang=en><head><title>a &amp; <b></title><script>if (a<b) \"</b>\"</script></head><body class=x>c</body></html>\n<!-- d -->",
            "(top nil (html ((lang . \"en\")) (head nil (title nil \"a & <b>\") (script nil \"if (a<b) \\\"</b>\\\"\")) (body ((class . \"x\")) \"c\")) (comment nil \" d \")) (html ((lang . \"en\")) (head nil (title nil \"a & <b>\") (script nil \"if (a<b) \\\"</b>\\\"\")) (body ((class . \"x\")) \"c\"))",
        ),
        (
            b"<!-- a --><!doctype html><?pi x><link href=a>b<body id=x>c</body><body>d",
            "(top nil (comment nil \" a \") (comment nil \"?pi x\") (html nil (head nil (link ((href . \"a\")))) (body nil \"bcd\"))) (html nil (head nil (link ((href . \"a\")))) (body nil \"bcd\"))",
        ),
        (
            b"a &lt b &ampamp; &notit; &#x41;&#66;&foo; < c <3 &nbsp;",
            "(html nil (body nil \"a < b &amp; ¬it; AB&foo; < c <3 \u{a0}\"))",
        ),
        (
            b"<a href=\"?a=1&copy=2&lt;&amp\">&copy2</a>",
            "(html nil (body nil (a ((href . \"?a=1&copy=2<&\")) \"©2\")))",
        ),
        (
            b"<script><!-- <script>a</script> b --></script>c<style></p></STYLE ><textarea>\n<p>&gt;</textarea>",
            "(html nil (head nil (script nil \"<!-- <script>a</script> b -->\")) (body nil \"c\" (style nil \"</p>\") (textarea nil \"\n<p>>\")))",
        ),
        (
            b"<p>a\xc1\x80\xc0\xafb\r\nc\rd\0e</p>",
            "(html nil (body nil (p nil \"a����b\nc\nde\")))",
        ),
        (
            b"<!-->a<!--b--!>c<!d>e</ f>g<!--h",
            "(top nil (comment nil \"\") (html nil (body nil \"a\" (comment nil \"b\") \"c\" (comment nil \"d\") \"e\" (comment nil \" f\") \"g\" (comment nil \"h\")))) (html nil (body nil \"a\" (comment nil \"b\") \"c\" (comment nil \"d\") \"e\" (comment nil \" f\") \"g\" (comment nil \"h\")))",
        ),
        (
            b"a</html>b",
            "(top nil (html nil (body nil \"a\")) (html nil \"b\")) (html nil (body nil \"a\"))",
        ),
        (
            b"<frameset><frame></frameset>",
            "(html nil (frameset nil (frame nil)))",
        ),
        (
            b"<!-- a -->",
            "nil",
        ),
        (
            b"<!--a--><!--b-->",
            "(top nil (comment nil \"a\") (comment nil \"b\")) nil",
        ),
        (
            b" \n",
            "nil",
        ),
        (
            b"a <",
            "(html nil (body nil \"a <\"))",
        ),
        (
            b"a<b",
            "(html nil (body nil \"a\"))",
        ),
    ];
    for (page, expected) in cases {
        let print = |discard_comments| {
            crate::emacs_core::print::print_value(&parse_html_region(page, discard_comments))
        };
        let (all, root) = (print(false), print(true));
        let actual = if all == root {
            all
        } else {
            format!("{all} {root}")
        };
        assert_eq!(
            actual,
            *expected,
            "page: {:?}",
            String::from_utf8_lossy(page)
        );
    }
}

/// Every expected value is what GNU Emacs returns for the document; where
/// dropping the comments outside the root element changes it, both values
/// follow.
#[test]
fn xml_documents_get_the_tree_of_libxml2() {
    crate::test_utils::init_test_tracing();
    let _ctx = make_ctx();
    let cases: &[(&str, &str)] = &[
        (
            "<p>a <b>b</b> <i>c</i>\n</p>",
            "(p nil \"a \" (b nil \"b\") \" \" (i nil \"c\") \"\n\")",
        ),
        (
            "<r> <a> </a> <b>\n<c/> </b>\n<d/>x<e/> </r>",
            "(r nil (a nil \" \") (b nil (c nil)) (d nil) \"x\" (e nil) \" \")",
        ),
        (
            "<r><a xml:space='preserve'> <b/> <c> <d/></c></a> <e/></r>",
            "(r nil (a ((space . \"preserve\")) \" \" (b nil) \" \" (c nil \" \" (d nil))) (e nil))",
        ),
        (
            "<r><![CDATA[x]]> <a/><![CDATA[]]></r>",
            "(r nil \"x\" (a nil) \"\")",
        ),
        (
            "<r>&#32;<!---->\t</r>",
            "(r nil \" \" (comment nil \"\") \"\t\")",
        ),
        (
            "<r>a\r\nb<a t='1\r2'/></r>",
            "(r nil \"a\nb\" (a ((t . \"1 2\"))))",
        ),
        (
            "<?xml-stylesheet x?><!-- a --><r><?pi x?>b</r><?y?>",
            "(top nil (comment nil \" a \") (r nil nil \"b\") nil) (r nil nil \"b\")",
        ),
        ("<?x?><r/>", "(r nil)"),
        (
            "<!DOCTYPE r><!-- a --><r/>",
            "(top nil (comment nil \" a \") (r nil)) (r nil)",
        ),
        (
            "<!DOCTYPE html PUBLIC \"a\" \"b\"><r t='x&nbsp;y'>x&nbsp;y <b/> </r>",
            "(r ((t . \"xy\")) \"x\" nil \"y \" (b nil) \" \")",
        ),
        (
            "<!DOCTYPE r [<!ENTITY foo 'bar'>]><r>&foo;b</r>",
            "(r nil nil \"b\")",
        ),
        ("<!DOCTYPE r><r>&foo;</r>", "nil"),
        ("<r/>x", "nil"),
        ("<r/><s/>", "nil"),
        ("x<r/>", "nil"),
        ("<r><s></r></s>", "nil"),
        ("<r a=1/>", "nil"),
        ("<r a='1' a='2'/>", "nil"),
        ("<r a='<'/>", "nil"),
        ("<r a='&foo;'/>", "nil"),
        ("<r>a]]>b</r>", "nil"),
        ("<r><!-- a -- b --></r>", "nil"),
        ("<r><1/></r>", "nil"),
        ("<r><!DOCTYPE r></r>", "nil"),
        ("<!-- a -->", "nil"),
        ("<r>", "nil"),
    ];
    for (document, expected) in cases {
        let print = |discard_comments| {
            let tree = parse_xml_region(document.as_bytes(), discard_comments);
            crate::emacs_core::print::print_value(&tree.unwrap_or(Value::NIL))
        };
        let (all, root) = (print(false), print(true));
        let actual = if all == root {
            all
        } else {
            format!("{all} {root}")
        };
        assert_eq!(actual, *expected, "document: {document:?}");
    }
}

fn make_ctx() -> crate::emacs_core::eval::Context {
    crate::test_utils::new_context()
}
