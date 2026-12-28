#![allow(clippy::result_large_err)]

use crate::{Fail, Outcome};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

pub const MAX_TEXT: usize = 2 * 1024 * 1024;

const WS: &str = r"\t\n\x0B\x0C\r \u{00a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}";

pub fn is_js_space(character: char) -> bool {
    matches!(
        character,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

pub fn js_trim(value: &str) -> &str {
    value.trim_matches(is_js_space)
}

pub fn utf16_len(value: &str) -> usize {
    value.chars().map(char::len_utf16).sum()
}

pub fn is_line_terminator(character: char) -> bool {
    matches!(character, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn front_regex() -> &'static Regex {
    static CELL: OnceLock<Regex> = OnceLock::new();
    CELL.get_or_init(|| {
        Regex::new(&format!(r"\A---[{WS}]*\r?\n((?s:.*?))\r?\n---(?:\r?\n|\z)")).expect("front")
    })
}

fn field_regex() -> &'static Regex {
    static CELL: OnceLock<Regex> = OnceLock::new();
    CELL.get_or_init(|| {
        Regex::new(&format!(
            r"\A(name|description):[{WS}]*([^\n\r\u{{2028}}\u{{2029}}]*)\z"
        ))
        .expect("field")
    })
}

fn block_regex() -> &'static Regex {
    static CELL: OnceLock<Regex> = OnceLock::new();
    CELL.get_or_init(|| Regex::new(&format!(r"\A[>|][-+]?[{WS}]*\z")).expect("block"))
}

fn parse_scalar(value: &str) -> String {
    let trimmed = js_trim(value);
    if trimmed.starts_with('"') {
        if let Ok(parsed) = serde_json::from_str::<String>(trimmed) {
            return parsed;
        }
    }
    let mut stripped = trimmed;
    if trimmed.chars().count() >= 2
        && trimmed.starts_with('\'')
        && trimmed.ends_with('\'')
        && !trimmed[1..trimmed.len() - 1]
            .chars()
            .any(is_line_terminator)
    {
        stripped = &trimmed[1..trimmed.len() - 1];
    }
    stripped.replace("''", "'")
}

pub fn frontmatter(content: &str, fallback: &str) -> Value {
    let mut result = Map::new();
    result.insert("name".into(), Value::String(fallback.into()));
    result.insert("description".into(), Value::String(String::new()));
    let Some(captures) = front_regex().captures(content) else {
        return Value::Object(result);
    };
    let block = captures.get(1).map_or("", |found| found.as_str());
    let lines: Vec<&str> = split_lines(block);
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        let Some(field) = field_regex().captures(line) else {
            continue;
        };
        let key = field[1].to_string();
        let raw = field.get(2).map_or("", |found| found.as_str());
        let value = if block_regex().is_match(raw) {
            let mut parts: Vec<&str> = Vec::new();
            while index < lines.len()
                && (lines[index].is_empty() || lines[index].starts_with(is_js_space))
            {
                parts.push(js_trim(lines[index]));
                index += 1;
            }
            parts.join(if raw.starts_with('>') { " " } else { "\n" })
        } else {
            parse_scalar(raw)
        };
        if !value.is_empty() {
            result.insert(key, Value::String(value));
        }
    }
    Value::Object(result)
}

fn split_lines(block: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let bytes = block.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\n' {
            let end = if index > start && bytes[index - 1] == b'\r' {
                index - 1
            } else {
                index
            };
            lines.push(&block[start..end]);
            start = index + 1;
        }
        index += 1;
    }
    lines.push(&block[start..]);
    lines
}

fn token_regex() -> &'static Regex {
    static CELL: OnceLock<Regex> = OnceLock::new();
    CELL.get_or_init(|| Regex::new(r"[\p{L}\p{N}]{3,}").expect("tokens"))
}

fn tokens(value: &str) -> HashSet<String> {
    let folded: String = value
        .to_lowercase()
        .nfd()
        .filter(|character| !('\u{0300}'..='\u{036f}').contains(character))
        .collect();
    token_regex()
        .find_iter(&folded)
        .map(|found| found.as_str().to_string())
        .collect()
}

fn text_of(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(flag)) => flag.to_string(),
        Some(Value::Number(number)) => number.to_string(),
        Some(other) => other.to_string(),
        None => "undefined".into(),
    }
}

fn head(value: &Value) -> String {
    let content = value.get("content").and_then(Value::as_str).unwrap_or("");
    let mut units = 0;
    let mut output = String::new();
    for character in content.chars() {
        units += character.len_utf16();
        if units > 6000 {
            break;
        }
        output.push(character);
    }
    output
}

fn words(value: &Value) -> HashSet<String> {
    tokens(&format!(
        "{} {} {}",
        text_of(value, "name"),
        text_of(value, "description"),
        head(value)
    ))
}

fn score_number(score: f64) -> Value {
    if score.fract() == 0.0 && score.abs() < 9e15 {
        Value::from(score as i64)
    } else {
        Value::from(score)
    }
}

pub fn similarities(item: &Value, items: &[Value]) -> Vec<Value> {
    if item.get("kind").and_then(Value::as_str) != Some("skill") {
        return Vec::new();
    }
    let a = words(item);
    let mut scored: Vec<(f64, Value)> = Vec::new();
    for other in items {
        if other.get("kind").and_then(Value::as_str) != Some("skill")
            || other.get("id") == item.get("id")
        {
            continue;
        }
        let (score, reason) = if other.get("hash") == item.get("hash") {
            (
                1.0,
                "Identical SKILL.md content; also review the supporting files.",
            )
        } else {
            let b = words(other);
            let overlap = a.iter().filter(|token| b.contains(*token)).count();
            let union = a.len() + b.len() - overlap;
            let score = overlap as f64 / union.max(1) as f64;
            if other.get("name") == item.get("name") {
                (score.max(0.7), "Same name, different content.")
            } else {
                (
                    score,
                    "Matching words in the name, description, and instructions.",
                )
            }
        };
        if score < 0.2 {
            continue;
        }
        let mut entry = Map::new();
        for key in ["id", "name"] {
            if let Some(value) = other.get(key) {
                entry.insert(key.into(), value.clone());
            }
        }
        entry.insert("reason".into(), Value::String(reason.into()));
        entry.insert("score".into(), score_number(score));
        scored.push((score, Value::Object(entry)));
    }
    scored.sort_by(|left, right| {
        right
            .0
            .partial_cmp(&left.0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    scored
        .into_iter()
        .take(10)
        .map(|(_, value)| value)
        .collect()
}

pub fn validate_text(content: &str) -> Outcome<()> {
    if content.len() > MAX_TEXT || content.contains('\0') {
        return Err(Fail::bad("Content is invalid or too large."));
    }
    Ok(())
}

pub fn validate_content(content: Option<&Value>) -> Outcome<()> {
    match content {
        Some(Value::String(text)) => validate_text(text),
        _ => Err(Fail::bad("Content is invalid or too large.")),
    }
}

pub fn json_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".into())
}

pub fn skill_content(
    name: &str,
    description: Option<&Value>,
    body: Option<&Value>,
) -> Outcome<String> {
    let invalid = || Fail::bad("Add a description and instructions for the skill.");
    let Some(Value::String(description)) = description else {
        return Err(invalid());
    };
    let Some(Value::String(body)) = body else {
        return Err(invalid());
    };
    if js_trim(description).is_empty()
        || utf16_len(description) > 4000
        || js_trim(body).is_empty()
        || body.len() > MAX_TEXT - 5000
    {
        return Err(invalid());
    }
    let content = format!(
        "---\nname: {name}\ndescription: {}\n---\n\n{}\n",
        json_string(js_trim(description)),
        js_trim(body)
    );
    validate_text(&content)?;
    Ok(content)
}

pub fn validate_destination(name: Option<&Value>, target: Option<&Value>) -> Outcome<()> {
    let valid_name = matches!(name, Some(Value::String(text))
    if utf16_len(text) <= 64
        && text.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        }));
    if !valid_name {
        return Err(Fail::bad(
            "Use a name of up to 64 characters with lowercase letters, numbers, and hyphens.",
        ));
    }
    match target {
        Some(Value::String(text)) if ["shared", "codex", "claude"].contains(&text.as_str()) => {
            Ok(())
        }
        _ => Err(Fail::bad("Invalid destination.")),
    }
}

fn substitute(replacement: &str, matched: &str, after: &str) -> String {
    let mut output = String::new();
    let characters: Vec<char> = replacement.chars().collect();
    let mut index = 0;
    while index < characters.len() {
        if characters[index] == '$' && index + 1 < characters.len() {
            match characters[index + 1] {
                '$' => {
                    output.push('$');
                    index += 2;
                    continue;
                }
                '&' => {
                    output.push_str(matched);
                    index += 2;
                    continue;
                }
                '`' => {
                    index += 2;
                    continue;
                }
                '\'' => {
                    output.push_str(after);
                    index += 2;
                    continue;
                }
                _ => {}
            }
        }
        output.push(characters[index]);
        index += 1;
    }
    output
}

fn name_line(block: &str) -> Option<(usize, usize)> {
    let mut previous_break = true;
    for (index, character) in block.char_indices() {
        if previous_break && block[index..].starts_with("name:") {
            let end = block[index + 5..]
                .char_indices()
                .find(|(_, next)| is_line_terminator(*next))
                .map_or(block.len(), |(offset, _)| index + 5 + offset);
            return Some((index, end));
        }
        previous_break = is_line_terminator(character);
    }
    None
}

pub fn copy_content(content: &str, name: &str, description: Option<&str>) -> String {
    let Some(front) = front_regex().captures(content) else {
        let description = description
            .filter(|text| !text.is_empty())
            .unwrap_or("Personal copy");
        return format!(
            "---\nname: {name}\ndescription: {}\n---\n\n{content}",
            json_string(description)
        );
    };
    let block = front.get(1).map_or("", |found| found.as_str());
    let whole = front.get(0).map_or("", |found| found.as_str());
    let fields = match name_line(block) {
        Some((start, end)) => format!("{}name: {name}{}", &block[..start], &block[end..]),
        None => format!("name: {name}\n{block}"),
    };
    let replacement = substitute(
        &format!("---\n{fields}\n---\n"),
        whole,
        &content[whole.len()..],
    );
    format!("{replacement}{}", &content[whole.len()..])
}

fn valid_text_field(value: &Value, limit: usize) -> bool {
    matches!(value, Value::String(text) if utf16_len(text) <= limit)
}

pub fn updated_metadata(previous: &Value, changes: &Value) -> Outcome<Value> {
    let category = changes.get("category");
    let tags = changes.get("tags");
    let favorite = changes.get("favorite");
    if category.is_some_and(|value| !valid_text_field(value, 100)) {
        return Err(Fail::bad("Invalid category."));
    }
    if let Some(tags) = tags {
        let valid = tags.as_array().is_some_and(|list| {
            list.len() <= 30 && list.iter().all(|tag| valid_text_field(tag, 80))
        });
        if !valid {
            return Err(Fail::bad("Invalid tags."));
        }
    }
    if favorite.is_some_and(|value| !value.is_boolean()) {
        return Err(Fail::bad("Invalid favorite value."));
    }
    let mut result = previous.as_object().cloned().unwrap_or_default();
    let present = |key: &str| previous.get(key).filter(|value| !value.is_null());
    let category = category
        .cloned()
        .or_else(|| present("category").cloned())
        .unwrap_or_else(|| Value::String(String::new()));
    let tags = match tags {
        None => match previous.get("tags") {
            Some(value) if truthy(value) => value.clone(),
            _ => json!([]),
        },
        Some(list) => {
            let mut seen = HashSet::new();
            let mut unique = Vec::new();
            for tag in list.as_array().into_iter().flatten() {
                let trimmed = js_trim(tag.as_str().unwrap_or(""));
                if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                    unique.push(Value::String(trimmed.into()));
                }
            }
            Value::Array(unique)
        }
    };
    let favorite = favorite
        .cloned()
        .or_else(|| present("favorite").cloned())
        .unwrap_or(Value::Bool(false));
    result.insert("category".into(), category);
    result.insert("tags".into(), tags);
    result.insert("favorite".into(), favorite);
    Ok(Value::Object(result))
}

pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number
            .as_f64()
            .is_some_and(|float| float != 0.0 && !float.is_nan()),
        Value::String(text) => !text.is_empty(),
        _ => true,
    }
}

fn managed_regexes() -> &'static (Regex, Regex) {
    static CELL: OnceLock<(Regex, Regex)> = OnceLock::new();
    CELL.get_or_init(|| {
        (
            Regex::new(r"(?i-u)(?:\A|/)\.system(?:/|\z)|(?:\A|/)synced(?:/|\z)|/\.(?:codex|claude|kiro)/plugins/")
                .expect("managed real"),
            Regex::new(r"(?i-u)(?:\A|/)\.system(?:/|\z)|(?:\A|/)synced(?:/|\z)")
                .expect("managed file"),
        )
    })
}

pub struct SourceAccessInput<'a> {
    pub file: &'a str,
    pub real: &'a str,
    pub scope: &'a str,
    pub writable: bool,
    pub within_project: bool,
    pub known_personal: bool,
}

pub struct SourceAccess {
    pub writable: bool,
    pub scope: String,
    pub external: bool,
}

pub fn source_access(input: &SourceAccessInput) -> SourceAccess {
    let (by_real, by_file) = managed_regexes();
    let managed = by_real.is_match(input.real) || by_file.is_match(input.file);
    let external = input.scope == "project" && !input.within_project && !input.known_personal;
    SourceAccess {
        writable: input.writable && !managed && !external,
        scope: if managed && input.scope != "plugin" {
            "system".into()
        } else {
            input.scope.into()
        },
        external,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_reads_scalars_and_blocks() {
        let content = "---\nname: 'it''s'\ndescription: >-\n  one\n  two\n---\nbody";
        let value = frontmatter(content, "fallback");
        assert_eq!(value["name"], "it's");
        assert_eq!(value["description"], "one two");
        let literal = frontmatter(
            "---\r\ndescription: |\r\n  a\r\n\r\n  b\r\nname: \"x\\u00e9\"\r\n---\r\n",
            "f",
        );
        assert_eq!(literal["description"], "a\n\nb");
        assert_eq!(literal["name"], "xé");
        assert_eq!(frontmatter("no front", "f")["name"], "f");
    }

    #[test]
    fn frontmatter_trims_javascript_whitespace_only() {
        let value = frontmatter("---\u{feff}\n\nname:\u{a0}\u{feff}a b\u{3000}\n---", "f");
        assert_eq!(value["name"], "a b");
    }

    #[test]
    fn copy_content_matches_string_replace_semantics() {
        let content = "---\nname: old\ndescription: $& $$ x\n---\nBody";
        assert_eq!(
            copy_content(content, "new-name", Some("d")),
            "---\nname: new-name\ndescription: ---\nname: old\ndescription: $& $$ x\n---\n $ x\n---\nBody"
        );
        assert_eq!(
            copy_content("plain", "n", None),
            "---\nname: n\ndescription: \"Personal copy\"\n---\n\nplain"
        );
        assert_eq!(
            copy_content("---\ndescription: d\n---\nB", "n", None),
            "---\nname: n\ndescription: d\n---\nB"
        );
    }

    #[test]
    fn similarities_score_and_order() {
        let make = |id: &str, name: &str, content: &str| json!({"id": id, "kind": "skill", "name": name, "description": "", "content": content, "hash": content});
        let item = make("a", "alpha", "review changed files carefully");
        let items = vec![
            item.clone(),
            make("b", "beta", "review changed files carefully"),
            make("c", "alpha", "unrelated words entirely"),
            make("d", "delta", "review changed files differently"),
        ];
        let result = similarities(&item, &items);
        assert_eq!(result[0]["id"], "b");
        assert_eq!(result[0]["score"], json!(1));
        assert_eq!(result[1]["id"], "c");
        assert_eq!(result[2]["id"], "d");
        assert!(result[2]["score"].as_f64().unwrap() >= 0.2);
    }

    #[test]
    fn metadata_keeps_key_order_and_dedupes_tags() {
        let previous = json!({"copiedFrom": {"name": "x"}, "favorite": true});
        let result = updated_metadata(&previous, &json!({"tags": [" a ", "a", "", "b"]})).unwrap();
        assert_eq!(
            serde_json::to_string(&result).unwrap(),
            r#"{"copiedFrom":{"name":"x"},"favorite":true,"category":"","tags":["a","b"]}"#
        );
        assert!(updated_metadata(&json!({}), &json!({"category": null})).is_err());
        assert!(updated_metadata(&json!({}), &json!({"favorite": "yes"})).is_err());
    }

    #[test]
    fn source_access_is_ascii_case_insensitive() {
        let access = source_access(&SourceAccessInput {
            file: "/h/.agents/skills/Synced/x/SKILL.md",
            real: "/h/.agents/skills/Synced/x/SKILL.md",
            scope: "personal",
            writable: true,
            within_project: true,
            known_personal: false,
        });
        assert!(!access.writable);
        assert_eq!(access.scope, "system");
    }

    #[test]
    fn skill_content_formats_description_like_json_stringify() {
        let content = skill_content(
            "n",
            Some(&json!(" a\u{2028}\"b\u{7f}\u{1f} ")),
            Some(&json!(" body ")),
        )
        .unwrap();
        assert_eq!(
            content,
            "---\nname: n\ndescription: \"a\u{2028}\\\"b\u{7f}\\u001f\"\n---\n\nbody\n"
        );
    }
}
