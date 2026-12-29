//! Stable ASCII identifiers. Only string literals contain the original JS keys.

use std::collections::BTreeSet;

fn words(name: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut word = String::new();
    let mut previous = ' ';
    let mut chars = name.chars().peekable();
    while let Some(ch) = chars.next() {
        let next_lower = chars.peek().is_some_and(char::is_ascii_lowercase);
        let boundary = !ch.is_ascii_alphanumeric()
            || (ch.is_ascii_uppercase() && (!previous.is_ascii_uppercase() || next_lower));
        if boundary && !word.is_empty() {
            result.push(std::mem::take(&mut word));
        }
        if ch.is_ascii_alphanumeric() {
            word.push(ch.to_ascii_lowercase());
        }
        previous = ch;
    }
    if !word.is_empty() {
        result.push(word);
    }
    result
}

pub fn component(name: &str, used: &mut BTreeSet<String>) -> String {
    let mut base = String::new();
    for mut word in words(name) {
        word[..1].make_ascii_uppercase();
        base.push_str(&word);
    }
    if !base.starts_with(char::is_alphabetic)
        || matches!(
            base.as_str(),
            "Self" | "Ok" | "Err" | "Some" | "None" | "Option"
        )
    {
        base.insert_str(0, "Component");
    }
    let mut candidate = base.clone();
    let mut index = 2;
    while used.contains(&candidate) || used.contains(&format!("{candidate}Row")) {
        candidate = format!("{base}{index}");
        index += 1;
    }
    used.insert(candidate.clone());
    used.insert(format!("{candidate}Row"));
    candidate
}

pub fn field(name: &str, used: &mut BTreeSet<String>) -> String {
    let mut base = words(name).join("_");
    if base.is_empty() {
        base.push_str("field");
    } else if !base.starts_with(char::is_alphabetic)
        || matches!(
            base.as_str(),
            "as" | "async"
                | "await"
                | "break"
                | "const"
                | "continue"
                | "crate"
                | "dyn"
                | "else"
                | "enum"
                | "extern"
                | "false"
                | "fn"
                | "for"
                | "if"
                | "impl"
                | "in"
                | "let"
                | "loop"
                | "match"
                | "mod"
                | "move"
                | "mut"
                | "pub"
                | "ref"
                | "return"
                | "self"
                | "static"
                | "struct"
                | "super"
                | "trait"
                | "true"
                | "type"
                | "unsafe"
                | "use"
                | "where"
                | "while"
                | "abstract"
                | "become"
                | "box"
                | "do"
                | "final"
                | "gen"
                | "macro"
                | "override"
                | "priv"
                | "try"
                | "typeof"
                | "unsized"
                | "virtual"
                | "yield"
        )
    {
        base.insert_str(0, "field_");
    }
    let mut candidate = base.clone();
    let mut index = 2;
    while !used.insert(candidate.clone()) {
        candidate = format!("{base}_{index}");
        index += 1;
    }
    candidate
}

pub fn literal(value: &str) -> String {
    format!("\"{}\"", value.escape_default())
}
