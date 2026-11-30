//! Just enough PHP reading for the admin controllers' route registrations.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use regex::Regex;

use crate::{InventoryRoute, RouteState};

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("a valid pattern"))
}

/// The byte offsets in `src` that are code: not inside a string literal or comment.
fn code_mask(src: &str) -> Vec<bool> {
    let b = src.as_bytes();
    let mut mask = vec![true; b.len()];
    let mut i = 0;
    while i < b.len() {
        let start = i;
        match b[i] {
            b'\'' | b'"' => {
                let quote = b[i];
                i += 1;
                while i < b.len() && b[i] != quote {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
                // The quotes themselves stay code, so a literal can be read back.
                for m in mask
                    .iter_mut()
                    .take(i.min(b.len()).saturating_sub(1))
                    .skip(start + 1)
                {
                    *m = false;
                }
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'#' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    i += 1;
                }
                i += 2;
            }
            _ => {
                i += 1;
                continue;
            }
        }
        for m in mask.iter_mut().take(i.min(b.len())).skip(start) {
            *m = false;
        }
    }
    mask
}

/// The text between the bracket at `open` and its match.
fn bracketed<'a>(src: &'a str, mask: &[bool], open: usize) -> Option<&'a str> {
    let b = src.as_bytes();
    let (o, c) = match b[open] {
        b'(' => (b'(', b')'),
        b'[' => (b'[', b']'),
        _ => return None,
    };
    let mut depth = 0;
    for i in open..b.len() {
        if !mask[i] {
            continue;
        }
        if b[i] == o {
            depth += 1;
        } else if b[i] == c {
            depth -= 1;
            if depth == 0 {
                return Some(&src[open + 1..i]);
            }
        }
    }
    None
}

/// `text` split at its top-level commas.
fn top_level(text: &str) -> Vec<&str> {
    let mask = code_mask(text);
    let b = text.as_bytes();
    let (mut depth, mut start, mut parts) = (0i32, 0, Vec::new());
    for i in 0..b.len() {
        if !mask[i] {
            continue;
        }
        match b[i] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b',' if depth == 0 => {
                parts.push(text[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    let last = text[start..].trim();
    if !last.is_empty() {
        parts.push(last);
    }
    parts
}

/// The body of `function <name>(…) { … }` in `src`.
fn function_body<'a>(src: &'a str, name: &str) -> Option<&'a str> {
    let mask = code_mask(src);
    let at = src.find(&format!("function {name}("))?;
    let open = (at..src.len()).find(|&i| mask[i] && src.as_bytes()[i] == b'{')?;
    let b = src.as_bytes();
    let mut depth = 0;
    for i in open..b.len() {
        if !mask[i] {
            continue;
        }
        match b[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&src[open + 1..i]);
                }
            }
            _ => {}
        }
    }
    None
}

/// The HTTP methods every `'methods' => …` in `text` names, in order, once each.
fn methods(text: &str) -> Vec<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = re(
        &RE,
        r#"'methods'\s*=>\s*(?:WP_REST_Server::([A-Z]+)|'([^']*)')"#,
    );
    let mut out: Vec<String> = Vec::new();
    for cap in re.captures_iter(text) {
        let names: Vec<String> = match (cap.get(1), cap.get(2)) {
            (Some(constant), _) => match constant.as_str() {
                "READABLE" => vec!["GET".into()],
                "CREATABLE" => vec!["POST".into()],
                "EDITABLE" => vec!["POST".into(), "PUT".into(), "PATCH".into()],
                "DELETABLE" => vec!["DELETE".into()],
                "ALLMETHODS" => ["GET", "POST", "PUT", "PATCH", "DELETE"]
                    .map(String::from)
                    .to_vec(),
                _ => Vec::new(),
            },
            (None, Some(list)) => list
                .as_str()
                .split(',')
                .map(|m| m.trim().to_uppercase())
                .filter(|m| !m.is_empty())
                .collect(),
            _ => Vec::new(),
        };
        for name in names {
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// A string literal's text, `'…'` or `"…"`.
fn literal(token: &str) -> Option<String> {
    let t = token.trim();
    let quoted =
        (t.starts_with('\'') && t.ends_with('\'')) || (t.starts_with('"') && t.ends_with('"'));
    (quoted && t.len() >= 2).then(|| t[1..t.len() - 1].replace("\\'", "'"))
}

/// One controller class, as read.
struct Class {
    file: String,
    name: String,
    parent: Option<String>,
    is_abstract: bool,
    source: String,
}

fn controller_name(file: &str) -> String {
    file.trim_start_matches("class-wp-rest-admin-")
        .trim_end_matches(".php")
        .trim_end_matches("-controller")
        .to_owned()
}

/// The class's `rest_base`: assigned in its constructor, or passed to its parent's constructor.
fn rest_base(class: &Class, classes: &BTreeMap<String, Class>) -> Option<String> {
    static ASSIGN: OnceLock<Regex> = OnceLock::new();
    static PARENT: OnceLock<Regex> = OnceLock::new();
    static TEMPLATE: OnceLock<Regex> = OnceLock::new();
    let constructor = function_body(&class.source, "__construct").unwrap_or_default();
    if let Some(cap) = re(&ASSIGN, r"\$this->rest_base\s*=\s*'([^']*)'").captures(constructor) {
        return Some(cap[1].to_owned());
    }
    let cap = re(
        &PARENT,
        r"parent::__construct\(\s*'([^']*)'\s*(?:,\s*'([^']*)'\s*)?\)",
    )
    .captures(constructor)?;
    if let Some(explicit) = cap.get(2) {
        return Some(explicit.as_str().to_owned());
    }
    let parent = classes.get(class.parent.as_ref()?)?;
    let parent_constructor = function_body(&parent.source, "__construct").unwrap_or_default();
    match re(
        &TEMPLATE,
        r#"\$this->rest_base\s*=[^;]*"([^"]*)\{\$page\}""#,
    )
    .captures(parent_constructor)
    {
        Some(template) => Some(format!("{}{}", &template[1], &cap[1])),
        None => Some(cap[1].to_owned()),
    }
}

/// The `'key' => value` entries of the array assigned to `$var` in `body`.
fn array_entries(body: &str, var: &str) -> Vec<(String, String)> {
    let mask = code_mask(body);
    let Some(at) = body.find(&format!("${var} = array(")) else {
        return Vec::new();
    };
    let open = at + format!("${var} = array").len();
    let Some(inner) = bracketed(body, &mask, open) else {
        return Vec::new();
    };
    top_level(inner)
        .into_iter()
        .filter_map(|entry| {
            let (key, value) = entry.split_once("=>")?;
            Some((literal(key)?, value.trim().to_owned()))
        })
        .collect()
}

/// The names of the functions `src` declares, in order.
fn function_names(src: &str) -> Vec<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let mask = code_mask(src);
    re(&RE, r"function\s+(\w+)\s*\(")
        .captures_iter(src)
        .filter(|c| mask[c.get(0).expect("the match").start()])
        .map(|c| c[1].to_owned())
        .collect()
}

/// The string variables `body` assigns (`$id = '/' . $this->rest_base . '/(?P<id>[\d]+)';`).
fn path_variables(body: &str) -> BTreeMap<String, String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r#"\$(\w+)\s*=\s*((?:'[^']*'|"[^"]*"|\$this->rest_base)(?:\s*\.\s*(?:'[^']*'|"[^"]*"|\$this->rest_base))*)\s*;"#)
        .captures_iter(body)
        .map(|c| (c[1].to_owned(), c[2].to_owned()))
        .collect()
}

/// The path expression `expr` as a route: literals, `$this->rest_base`, the loop key and local path variables.
fn resolve(
    expr: &str,
    base: &str,
    key: Option<(&str, &str)>,
    vars: &BTreeMap<String, String>,
    depth: u8,
) -> Option<String> {
    if depth > 4 {
        return None;
    }
    expr.split(" . ")
        .map(str::trim)
        .map(|piece| match piece {
            "$this->rest_base" => Some(base.to_owned()),
            other if literal(other).is_some() => literal(other),
            other => {
                let name = other.strip_prefix('$')?;
                match key {
                    Some((var, value)) if var == name => Some(value.to_owned()),
                    _ => resolve(vars.get(name)?, base, key, vars, depth + 1),
                }
            }
        })
        .collect()
}

/// The routes `body` (one function) registers, with `base` as the class's `rest_base`.
fn body_routes(file: &str, body: &str, base: &str) -> Vec<(String, Vec<String>)> {
    static FOREACH: OnceLock<Regex> = OnceLock::new();
    let mask = code_mask(body);
    let vars = path_variables(body);
    let loop_vars = re(
        &FOREACH,
        r"foreach\s*\(\s*\$(\w+)\s+as\s+\$(\w+)\s*=>\s*\$(\w+)\s*\)",
    )
    .captures(body);
    let mut out = Vec::new();
    let mut search = 0;
    while let Some(found) = body[search..].find("register_rest_route(") {
        let at = search + found;
        search = at + 1;
        if !mask[at] {
            continue;
        }
        let Some(args) = bracketed(body, &mask, at + "register_rest_route".len()) else {
            continue;
        };
        let args = top_level(args);
        let (Some(path), Some(definition)) = (args.get(1), args.get(2)) else {
            continue;
        };
        let key_var = loop_vars
            .as_ref()
            .map(|c| c[2].to_owned())
            .filter(|k| path.contains(&format!("${k}")));
        match (&loop_vars, key_var) {
            (Some(vars_cap), Some(key_var)) => {
                for (key, value) in array_entries(body, &vars_cap[1]) {
                    let own = methods(definition);
                    let methods = if own.is_empty() { methods(&value) } else { own };
                    match resolve(path, base, Some((&key_var, &key)), &vars, 0) {
                        Some(route) => out.push((route, methods)),
                        None => {
                            eprintln!("inventory: {file}: a route the scanner cannot read: {path}")
                        }
                    }
                }
            }
            _ => match resolve(path, base, None, &vars, 0) {
                Some(route) => out.push((route, methods(definition))),
                None => eprintln!("inventory: {file}: a route the scanner cannot read: {path}"),
            },
        }
    }
    out
}

/// The routes `class` itself registers (in any of its methods), and whether it inherits its parent's
/// (no `register_routes()` of its own, or one that calls `parent::register_routes()`).
fn own_routes(class: &Class, base: &str) -> (Vec<(String, Vec<String>)>, bool) {
    let inherits = function_body(&class.source, "register_routes")
        .is_none_or(|b| b.contains("parent::register_routes("));
    let mut out = Vec::new();
    for name in function_names(&class.source) {
        if let Some(body) = function_body(&class.source, &name) {
            out.extend(body_routes(&class.file, body, base));
        }
    }
    (out, inherits)
}

/// The routes of every concrete controller in `files`.
pub(crate) fn routes(files: &[(String, String)]) -> Vec<InventoryRoute> {
    static CLASS: OnceLock<Regex> = OnceLock::new();
    let class_re = re(
        &CLASS,
        r"(?m)^\s*(abstract\s+)?(?:final\s+)?class\s+(\w+)(?:\s+extends\s+(\w+))?",
    );
    let classes: BTreeMap<String, Class> = files
        .iter()
        .filter_map(|(file, source)| {
            let cap = class_re.captures(source)?;
            Some((
                cap[2].to_owned(),
                Class {
                    file: file.clone(),
                    name: cap[2].to_owned(),
                    parent: cap.get(3).map(|m| m.as_str().to_owned()),
                    is_abstract: cap.get(1).is_some(),
                    source: source.clone(),
                },
            ))
        })
        .collect();
    let mut ordered: Vec<&Class> = classes.values().collect();
    ordered.sort_by(|a, b| a.file.cmp(&b.file));
    let mut out = Vec::new();
    for class in ordered.into_iter().filter(|c| !c.is_abstract) {
        let Some(base) = rest_base(class, &classes) else {
            eprintln!(
                "inventory: {}: no rest_base found for {}",
                class.file, class.name
            );
            continue;
        };
        let mut found = Vec::new();
        let mut current = Some(class);
        // Own routes first, then each parent's while the class inherits them (no register_routes, or a call to
        // parent::register_routes()).
        let mut chain = Vec::new();
        while let Some(c) = current {
            let (own, inherits) = own_routes(c, &base);
            chain.push(own);
            current = if inherits {
                c.parent.as_ref().and_then(|p| classes.get(p))
            } else {
                None
            };
        }
        for own in chain.into_iter().rev() {
            found.extend(own);
        }
        for (path, methods) in found {
            out.push(InventoryRoute {
                controller: controller_name(&class.file),
                path,
                methods,
                state: RouteState::Pending,
            });
        }
    }
    out
}
