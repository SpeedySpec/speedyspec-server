//! `WP_HTML_Doctype_Info`, ported line for line from WordPress 7.2-RC2 (`class-wp-html-doctype-info.php`).

use speedyspec_wp_html_contracts::{CompatMode, DoctypeInfo, DoctypeParsing};

/// `WP_HTML_Doctype_Info::from_doctype_token()` as a port.
#[derive(Clone, Copy, Debug, Default)]
pub struct Doctype;

impl DoctypeParsing for Doctype {
    fn from_doctype_token(&self, doctype_html: &[u8]) -> Option<DoctypeInfo> {
        from_doctype_token(doctype_html)
    }
}

/// HTML whitespace as the DOCTYPE states read it (`" \t\n\f\r"`).
const WHITESPACE: &[u8] = b" \t\n\x0c\r";

/// Public identifier prefixes that put a document in quirks mode, in WordPress's order.
const QUIRKS_PUBLIC_PREFIXES: &[&[u8]] = &[
    b"+//silmaril//dtd html pro v0r11 19970101//",
    b"-//as//dtd html 3.0 aswedit + extensions//",
    b"-//advasoft ltd//dtd html 3.0 aswedit + extensions//",
    b"-//ietf//dtd html 2.0 level 1//",
    b"-//ietf//dtd html 2.0 level 2//",
    b"-//ietf//dtd html 2.0 strict level 1//",
    b"-//ietf//dtd html 2.0 strict level 2//",
    b"-//ietf//dtd html 2.0 strict//",
    b"-//ietf//dtd html 2.0//",
    b"-//ietf//dtd html 2.1e//",
    b"-//ietf//dtd html 3.0//",
    b"-//ietf//dtd html 3.2 final//",
    b"-//ietf//dtd html 3.2//",
    b"-//ietf//dtd html 3//",
    b"-//ietf//dtd html level 0//",
    b"-//ietf//dtd html level 1//",
    b"-//ietf//dtd html level 2//",
    b"-//ietf//dtd html level 3//",
    b"-//ietf//dtd html strict level 0//",
    b"-//ietf//dtd html strict level 1//",
    b"-//ietf//dtd html strict level 2//",
    b"-//ietf//dtd html strict level 3//",
    b"-//ietf//dtd html strict//",
    b"-//ietf//dtd html//",
    b"-//metrius//dtd metrius presentational//",
    b"-//microsoft//dtd internet explorer 2.0 html strict//",
    b"-//microsoft//dtd internet explorer 2.0 html//",
    b"-//microsoft//dtd internet explorer 2.0 tables//",
    b"-//microsoft//dtd internet explorer 3.0 html strict//",
    b"-//microsoft//dtd internet explorer 3.0 html//",
    b"-//microsoft//dtd internet explorer 3.0 tables//",
    b"-//netscape comm. corp.//dtd html//",
    b"-//netscape comm. corp.//dtd strict html//",
    b"-//o'reilly and associates//dtd html 2.0//",
    b"-//o'reilly and associates//dtd html extended 1.0//",
    b"-//o'reilly and associates//dtd html extended relaxed 1.0//",
    b"-//sq//dtd html 2.0 hotmetal + extensions//",
    b"-//softquad software//dtd hotmetal pro 6.0::19990601::extensions to html 4.0//",
    b"-//softquad//dtd hotmetal pro 4.0::19971010::extensions to html 4.0//",
    b"-//spyglass//dtd html 2.0 extended//",
    b"-//sun microsystems corp.//dtd hotjava html//",
    b"-//sun microsystems corp.//dtd hotjava strict html//",
    b"-//w3c//dtd html 3 1995-03-24//",
    b"-//w3c//dtd html 3.2 draft//",
    b"-//w3c//dtd html 3.2 final//",
    b"-//w3c//dtd html 3.2//",
    b"-//w3c//dtd html 3.2s draft//",
    b"-//w3c//dtd html 4.0 frameset//",
    b"-//w3c//dtd html 4.0 transitional//",
    b"-//w3c//dtd html experimental 19960712//",
    b"-//w3c//dtd html experimental 970421//",
    b"-//w3c//dtd w3 html//",
    b"-//w3o//dtd w3 html 3.0//",
    b"-//webtechs//dtd mozilla html 2.0//",
    b"-//webtechs//dtd mozilla html//",
];

/// The HTML 4.01 frameset and transitional prefixes: quirks without a system identifier, limited quirks with one.
const HTML401_PREFIXES: &[&[u8]] = &[
    b"-//w3c//dtd html 4.01 frameset//",
    b"-//w3c//dtd html 4.01 transitional//",
];

/// The XHTML 1.0 frameset and transitional prefixes: limited quirks.
const XHTML10_PREFIXES: &[&[u8]] = &[
    b"-//w3c//dtd xhtml 1.0 frameset//",
    b"-//w3c//dtd xhtml 1.0 transitional//",
];

/// `WP_HTML_Doctype_Info`'s private constructor: the fields of a DOCTYPE token and the compatibility mode they
/// indicate.
pub fn doctype_info(
    name: Option<Vec<u8>>,
    public_identifier: Option<Vec<u8>>,
    system_identifier: Option<Vec<u8>>,
    force_quirks_flag: bool,
) -> DoctypeInfo {
    let indicated_compatibility_mode = compat_mode(
        name.as_deref(),
        public_identifier.as_deref(),
        system_identifier.as_deref(),
        force_quirks_flag,
    );
    DoctypeInfo {
        name,
        public_identifier,
        system_identifier,
        indicated_compatibility_mode,
    }
}

fn compat_mode(
    name: Option<&[u8]>,
    public_identifier: Option<&[u8]>,
    system_identifier: Option<&[u8]>,
    force_quirks_flag: bool,
) -> CompatMode {
    if force_quirks_flag {
        return CompatMode::Quirks;
    }
    if name == Some(b"html") && public_identifier.is_none() && system_identifier.is_none() {
        return CompatMode::NoQuirks;
    }
    if name != Some(b"html") {
        return CompatMode::Quirks;
    }
    let public = public_identifier.unwrap_or_default().to_ascii_lowercase();
    let system = system_identifier.unwrap_or_default().to_ascii_lowercase();
    if public == b"-//w3o//dtd w3 html strict 3.0//en//"
        || public == b"-/w3c/dtd html 4.0 transitional/en"
        || public == b"html"
    {
        return CompatMode::Quirks;
    }
    if system == b"http://www.ibm.com/data/dtd/v11/ibmxhtml1-transitional.dtd" {
        return CompatMode::Quirks;
    }
    if public.is_empty() {
        return CompatMode::NoQuirks;
    }
    let starts = |prefixes: &[&[u8]]| prefixes.iter().any(|p| public.starts_with(p));
    if starts(QUIRKS_PUBLIC_PREFIXES) {
        return CompatMode::Quirks;
    }
    if system.is_empty() && starts(HTML401_PREFIXES) {
        return CompatMode::Quirks;
    }
    if starts(XHTML10_PREFIXES) {
        return CompatMode::LimitedQuirks;
    }
    if !system.is_empty() && starts(HTML401_PREFIXES) {
        return CompatMode::LimitedQuirks;
    }
    CompatMode::NoQuirks
}

/// PHP's `strspn( $s, $mask, $at, $length )`, with `$length` reaching to `end` (or the string's end).
fn span(s: &[u8], at: usize, end: usize, accept: bool, set: &[u8]) -> usize {
    let end = end.min(s.len());
    if at >= end {
        return 0;
    }
    s[at..end]
        .iter()
        .take_while(|b| set.contains(b) == accept)
        .count()
}

/// `str_replace( "\0", "\u{FFFD}", … )`.
fn replace_nulls(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for &b in bytes {
        if b == 0 {
            out.extend_from_slice("\u{FFFD}".as_bytes());
        } else {
            out.push(b);
        }
    }
    out
}

/// `substr_compare( $s, $needle, $at, strlen( $needle ), true ) === 0`.
fn ascii_ci_at(s: &[u8], at: usize, needle: &[u8]) -> bool {
    s.get(at..at + needle.len())
        .is_some_and(|window| window.eq_ignore_ascii_case(needle))
}

/// Which identifier the parser goes on to read after the name.
enum Next {
    Public,
    System,
}

/// `WP_HTML_Doctype_Info::from_doctype_token()`: what the DOCTYPE token `doctype_html` says, or `None` when it is not
/// exactly one DOCTYPE token.
pub fn from_doctype_token(doctype_html: &[u8]) -> Option<DoctypeInfo> {
    let mut name = None;
    let mut public_id = None;
    let mut system_id = None;

    if doctype_html.len() < 10 || !ascii_ci_at(doctype_html, 0, b"<!DOCTYPE") {
        return None;
    }
    let mut end = doctype_html.len() - 1;
    let mut at = 9;
    if doctype_html[end] != b'>'
        || span(doctype_html, at, doctype_html.len(), false, b">") + at < end
    {
        return None;
    }

    // Newlines normalized as the tokenizer's input preprocessing does.
    let mut normalized = Vec::with_capacity(doctype_html.len());
    let mut i = 0;
    while i < doctype_html.len() {
        match doctype_html[i] {
            b'\r' => {
                normalized.push(b'\n');
                if doctype_html.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
            }
            b => normalized.push(b),
        }
        i += 1;
    }
    let html = normalized.as_slice();
    end = html.len() - 1;

    at += span(html, at, html.len(), true, WHITESPACE);
    if at >= end {
        return Some(doctype_info(name, public_id, system_id, true));
    }

    let name_length = span(html, at, end, false, WHITESPACE);
    name = Some(replace_nulls(
        &html[at..at + name_length].to_ascii_lowercase(),
    ));
    at += name_length;
    at += span(html, at, end, true, WHITESPACE);
    if at >= end {
        return Some(doctype_info(name, public_id, system_id, false));
    }
    if at + 6 >= end {
        return Some(doctype_info(name, public_id, system_id, true));
    }

    let mut next = if ascii_ci_at(html, at, b"PUBLIC") {
        Next::Public
    } else if ascii_ci_at(html, at, b"SYSTEM") {
        Next::System
    } else {
        return Some(doctype_info(name, public_id, system_id, true));
    };
    at += 6;
    at += span(html, at, end, true, WHITESPACE);
    if at >= end {
        return Some(doctype_info(name, public_id, system_id, true));
    }

    loop {
        let closer_quote = html[at];
        if closer_quote != b'"' && closer_quote != b'\'' {
            return Some(doctype_info(name, public_id, system_id, true));
        }
        at += 1;
        let identifier_length = span(html, at, end, false, &[closer_quote]);
        let identifier = Some(replace_nulls(&html[at..at + identifier_length]));
        at += identifier_length;
        let is_public = matches!(next, Next::Public);
        if is_public {
            public_id = identifier;
        } else {
            system_id = identifier;
        }
        if at >= end || html[at] != closer_quote {
            return Some(doctype_info(name, public_id, system_id, true));
        }
        if !is_public {
            return Some(doctype_info(name, public_id, system_id, false));
        }
        at += 1;
        at += span(html, at, end, true, WHITESPACE);
        if at >= end {
            return Some(doctype_info(name, public_id, system_id, false));
        }
        next = Next::System;
    }
}
