#![allow(clippy::result_large_err)]
use crate::{Fail, Outcome};
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use unicode_normalization::UnicodeNormalization;

pub const CLIENT_NAMES: [(&str, &str); 3] = [
    ("codex", "Codex"),
    ("claude", "Claude Code"),
    ("kiro", "Kiro"),
];
pub const CLIENTS: [&str; 3] = ["codex", "claude", "kiro"];
pub const MANIFEST_NAME: &str = ".skill-library.json";

const PROTOTYPE_NAMES: [&str; 12] = [
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];

pub fn client_name(client: &str) -> &'static str {
    CLIENT_NAMES
        .iter()
        .find(|(id, _)| *id == client)
        .map(|(_, name)| *name)
        .unwrap_or("")
}

pub fn portable_name(value: &str) -> String {
    value.nfc().collect::<String>().to_lowercase()
}

pub fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Some(Value::String(text)) => !text.is_empty(),
        Some(_) => true,
    }
}

fn only(value: &Map<String, Value>, keys: &[&str]) -> bool {
    value.keys().all(|key| keys.contains(&key.as_str()))
}

fn identifier(value: Option<&Value>) -> bool {
    match value {
        Some(Value::String(text)) => {
            (1..=128).contains(&text.len())
                && text
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
                && !PROTOTYPE_NAMES.contains(&text.as_str())
        }
        _ => false,
    }
}

pub fn skill_folder(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let control = |c: char| (c as u32) < 0x20;
    if first == '.' || first == '/' || first == '\\' || control(first) {
        return false;
    }
    if chars.any(|c| c == '/' || c == '\\' || control(c)) {
        return false;
    }
    let lower = value.to_lowercase();
    ![
        "synced",
        "node_modules",
        "dist",
        "build",
        "venv",
        "coverage",
    ]
    .contains(&lower.as_str())
        && !lower.starts_with("anthropic-skills")
}

pub fn selection(value: Option<&Value>) -> Outcome<Value> {
    let all = json!({ "mode": "all" });
    let value = value.unwrap_or(&all);
    if let Value::Object(map) = value {
        let mode = map.get("mode").and_then(Value::as_str);
        if mode == Some("all") && only(map, &["mode"]) {
            return Ok(json!({ "mode": "all" }));
        }
        if mode == Some("explicit") && only(map, &["mode", "clients"]) {
            if let Some(Value::Array(list)) = map.get("clients") {
                let names: Vec<&str> = list.iter().filter_map(Value::as_str).collect();
                let unique: HashSet<&str> = names.iter().copied().collect();
                if names.len() == list.len()
                    && unique.len() == names.len()
                    && names.iter().all(|name| CLIENTS.contains(name))
                {
                    let ordered: Vec<Value> = CLIENTS
                        .iter()
                        .filter(|client| names.contains(client))
                        .map(|client| Value::String((*client).into()))
                        .collect();
                    return Ok(json!({ "mode": "explicit", "clients": ordered }));
                }
            }
        }
    }
    Err(Fail::bad(
        "Choose all connected clients or a list of specific clients.",
    ))
}

pub fn validate_manifest(value: &Value) -> Outcome<Value> {
    let invalid = || {
        Fail::coded(
            "The library manifest is invalid or uses an unsupported version.",
            409,
            "INVALID_MANIFEST",
        )
    };
    let Value::Object(map) = value else {
        return Err(invalid());
    };
    let version = map.get("version").and_then(Value::as_f64);
    if !only(map, &["version", "id", "skills"])
        || version != Some(1.0)
        || !identifier(map.get("id"))
    {
        return Err(invalid());
    }
    let Some(Value::Array(list)) = map.get("skills") else {
        return Err(invalid());
    };
    let mut ids = HashSet::new();
    let mut paths = HashSet::new();
    let mut skills = Vec::new();
    for skill in list {
        let Value::Object(entry) = skill else {
            return Err(invalid());
        };
        if !only(entry, &["id", "path", "selection"]) || !identifier(entry.get("id")) {
            return Err(invalid());
        }
        let Some(path) = entry.get("path").and_then(Value::as_str) else {
            return Err(invalid());
        };
        if !path.starts_with("skills/")
            || !skill_folder(&path[7..])
            || !entry.contains_key("selection")
        {
            return Err(invalid());
        }
        let id = entry["id"].as_str().unwrap_or_default().to_string();
        let key = portable_name(path);
        if ids.contains(&id) || paths.contains(&key) {
            return Err(invalid());
        }
        ids.insert(id);
        paths.insert(key);
        let chosen = selection(entry.get("selection")).map_err(|_| invalid())?;
        let mut next = entry.clone();
        next.insert("selection".into(), chosen);
        skills.push(Value::Object(next));
    }
    Ok(json!({ "version": 1, "id": map["id"].clone(), "skills": skills }))
}

pub fn automatic_compatibility(connection: Option<&Value>) -> bool {
    let Some(Value::Object(map)) = connection else {
        return false;
    };
    if let Some(status) = map.get("status") {
        if truthy(Some(status)) {
            return status.as_str() == Some("confirmed");
        }
    }
    match map.get("evidence") {
        Some(Value::Object(evidence)) => evidence.values().any(|fact| {
            truthy(fact.get("documented"))
                || fact.get("status").and_then(Value::as_str) == Some("confirmed")
        }),
        _ => false,
    }
}

pub fn selects_client(value: &Value, client: &str) -> bool {
    match value.get("mode").and_then(Value::as_str) {
        Some("all") => true,
        _ => value
            .get("clients")
            .and_then(Value::as_array)
            .is_some_and(|list| list.iter().any(|name| name.as_str() == Some(client))),
    }
}

pub fn targets(value: &Value, connected: &Value, reviewed: bool) -> Vec<&'static str> {
    CLIENTS
        .iter()
        .copied()
        .filter(|client| {
            let connection = connected.get(*client);
            truthy(connection)
                && (reviewed || automatic_compatibility(connection))
                && selects_client(value, client)
        })
        .collect()
}

pub fn js_trim(value: &str) -> &str {
    value.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
}

pub fn compatibility(client: &str, value: Option<&Value>, measured_at: &Value) -> Outcome<Value> {
    if !CLIENTS.contains(&client) {
        return Err(Fail::bad("Select a supported client."));
    }
    if client == "claude" {
        return Ok(json!({ "documented": true }));
    }
    let status = value
        .and_then(|item| item.get("status"))
        .and_then(Value::as_str)
        .filter(|status| ["trial", "confirmed"].contains(status));
    let (Some(status), Some(value)) = (status, value) else {
        return Err(Fail::bad("Answer the compatibility question."));
    };
    let surface = value.get("surface");
    let version = value.get("version");
    let surfaces: [&str; 2] = if client == "codex" {
        ["cli", "desktop"]
    } else {
        ["cli", "ide"]
    };
    if let Some(surface) = surface {
        if !surface
            .as_str()
            .is_some_and(|name| surfaces.contains(&name))
        {
            return Err(Fail::bad("Select a supported variant."));
        }
    }
    let mut trimmed = "";
    if let Some(version) = version {
        match version.as_str() {
            Some(text) if js_trim(text).encode_utf16().count() <= 80 => trimmed = js_trim(text),
            _ => return Err(Fail::bad("Enter a version of 80 characters or fewer.")),
        }
    }
    let mut result = Map::new();
    if let Some(surface) = surface
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
    {
        result.insert("surface".into(), Value::String(surface.into()));
    }
    if !trimmed.is_empty() {
        result.insert("version".into(), Value::String(trimmed.into()));
    }
    result.insert("status".into(), Value::String(status.into()));
    result.insert("recordedAt".into(), measured_at.clone());
    Ok(Value::Object(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn explicit(clients: &[&str]) -> Value {
        json!({ "mode": "explicit", "clients": clients })
    }

    #[test]
    fn selection_normalizes_and_rejects() {
        assert_eq!(selection(None).unwrap(), json!({ "mode": "all" }));
        assert_eq!(
            selection(Some(&explicit(&["kiro", "codex"]))).unwrap(),
            explicit(&["codex", "kiro"])
        );
        for bad in [
            Value::Null,
            json!({ "mode": "all", "x": 1 }),
            explicit(&["codex", "codex"]),
            explicit(&["other"]),
            json!({ "mode": "explicit" }),
            json!({ "mode": "explicit", "clients": [1] }),
        ] {
            assert!(selection(Some(&bad)).is_err());
        }
    }

    #[test]
    fn manifest_validation_is_strict() {
        let good = json!({ "version": 1, "id": "lib_1", "skills": [
            { "path": "skills/Alpha", "id": "a", "selection": { "mode": "explicit", "clients": ["kiro", "codex"] } }
        ] });
        let value = validate_manifest(&good).unwrap();
        assert_eq!(
            serde_json::to_string(&value).unwrap(),
            r#"{"version":1,"id":"lib_1","skills":[{"path":"skills/Alpha","id":"a","selection":{"mode":"explicit","clients":["codex","kiro"]}}]}"#
        );
        let cases = [
            json!({ "version": 2, "id": "x", "skills": [] }),
            json!({ "version": 1, "id": "__proto__", "skills": [] }),
            json!({ "version": 1, "id": "toString", "skills": [] }),
            json!({ "version": 1, "id": "x", "skills": [], "extra": 1 }),
            json!({ "version": 1, "id": "x", "skills": [{ "id": "a", "path": "skills/../o", "selection": { "mode": "all" } }] }),
            json!({ "version": 1, "id": "x", "skills": [{ "id": "a", "path": "skills/.hidden", "selection": { "mode": "all" } }] }),
            json!({ "version": 1, "id": "x", "skills": [{ "id": "a", "path": "skills/a" }] }),
            json!({ "version": 1, "id": "x", "skills": [{ "id": "a", "path": "skills/a", "selection": null }] }),
            json!({ "version": 1, "id": "x", "skills": [{ "id": "a", "path": "skills/Node_Modules", "selection": { "mode": "all" } }] }),
            json!({ "version": 1, "id": "x", "skills": [
                { "id": "a", "path": "skills/dup", "selection": { "mode": "all" } },
                { "id": "b", "path": "skills/DUP", "selection": { "mode": "all" } }] }),
            json!({ "version": 1, "id": "x", "skills": [
                { "id": "a", "path": "skills/one", "selection": { "mode": "all" } },
                { "id": "a", "path": "skills/two", "selection": { "mode": "all" } }] }),
            json!([]),
        ];
        for case in cases {
            let error = validate_manifest(&case).unwrap_err();
            assert_eq!(error.code.as_deref(), Some("INVALID_MANIFEST"));
            assert_eq!(error.status, Some(409));
        }
    }

    #[test]
    fn portable_names_fold_unicode() {
        assert_eq!(portable_name("Cafe\u{301}"), portable_name("CAF\u{e9}"));
        assert!(skill_folder("anthropic-x") && !skill_folder("Anthropic-Skills-x"));
        assert!(!skill_folder("..") && !skill_folder("a/b") && !skill_folder("a\u{1}"));
        assert!(skill_folder("a.b") && !skill_folder("Synced"));
    }

    #[test]
    fn compatibility_records_evidence() {
        let at = json!("2026-01-01T00:00:00.000Z");
        assert_eq!(
            compatibility("claude", None, &at).unwrap(),
            json!({ "documented": true })
        );
        assert!(compatibility("other", None, &at).is_err());
        assert!(compatibility("codex", None, &at).is_err());
        let value = json!({ "status": "trial", "surface": "cli", "version": "  1.2 " });
        assert_eq!(
            serde_json::to_string(&compatibility("codex", Some(&value), &at).unwrap()).unwrap(),
            r#"{"surface":"cli","version":"1.2","status":"trial","recordedAt":"2026-01-01T00:00:00.000Z"}"#
        );
        assert!(compatibility(
            "codex",
            Some(&json!({ "status": "trial", "surface": "ide" })),
            &at
        )
        .is_err());
        assert!(compatibility(
            "kiro",
            Some(&json!({ "status": "trial", "surface": "ide" })),
            &at
        )
        .is_ok());
        let long = "x".repeat(81);
        assert!(compatibility(
            "kiro",
            Some(&json!({ "status": "trial", "version": long })),
            &at
        )
        .is_err());
        assert!(compatibility(
            "kiro",
            Some(&json!({ "status": "trial", "version": 3 })),
            &at
        )
        .is_err());
    }

    #[test]
    fn targets_follow_compatibility() {
        let connected = json!({
            "codex": { "status": "confirmed", "evidence": {} },
            "kiro": { "status": "trial", "evidence": {} },
            "claude": { "evidence": { "documented": { "documented": true } } }
        });
        let all = json!({ "mode": "all" });
        assert_eq!(targets(&all, &connected, false), vec!["codex", "claude"]);
        assert_eq!(
            targets(&all, &connected, true),
            vec!["codex", "claude", "kiro"]
        );
        assert_eq!(
            targets(&explicit(&["kiro"]), &connected, true),
            vec!["kiro"]
        );
        assert!(automatic_compatibility(connected.get("claude")));
        assert!(!automatic_compatibility(None));
    }
}
