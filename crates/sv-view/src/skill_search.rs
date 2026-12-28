use crate::collate::locale_compare;
use crate::text::{js_string_or_empty, utf16_len};
use regex::Regex;
use serde_json::Value;
use std::cmp::Ordering;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

fn normalize(value: &str) -> String {
    static MARKS: OnceLock<Regex> = OnceLock::new();
    static OTHER: OnceLock<Regex> = OnceLock::new();
    let lowered = value.nfkd().collect::<String>().to_lowercase();
    let stripped = MARKS
        .get_or_init(|| Regex::new(r"\p{M}").expect("valid pattern"))
        .replace_all(&lowered, "");
    let spaced = OTHER
        .get_or_init(|| Regex::new(r"[^\p{L}\p{N}]+").expect("valid pattern"))
        .replace_all(&stripped, " ");
    crate::text::js_trim(&spaced).to_string()
}

fn field(skill: &Value, key: &str) -> String {
    js_string_or_empty(skill.get(key))
}

fn compare_skills(a: &Value, b: &Value) -> Ordering {
    locale_compare(&field(a, "name"), &field(b, "name"), true)
        .then_with(|| locale_compare(&field(a, "path"), &field(b, "path"), true))
        .then_with(|| locale_compare(&field(a, "id"), &field(b, "id"), true))
}

fn within_one_edit(term: &str, word: &str) -> bool {
    let term: Vec<u16> = term.encode_utf16().collect();
    let word: Vec<u16> = word.encode_utf16().collect();
    if term.len().abs_diff(word.len()) > 1 {
        return false;
    }
    let (shorter, longer) = if term.len() <= word.len() {
        (&term, &word)
    } else {
        (&word, &term)
    };
    let mut index = 0;
    while index < shorter.len() && shorter[index] == longer[index] {
        index += 1;
    }
    let tail = |value: &[u16], from: usize| value.get(from..).unwrap_or(&[]).to_vec();
    if shorter.len() != longer.len() {
        return tail(shorter, index) == tail(longer, index + 1);
    }
    tail(shorter, index + 1) == tail(longer, index + 1)
        || (shorter.get(index) == longer.get(index + 1)
            && shorter.get(index + 1) == longer.get(index)
            && tail(shorter, index + 2) == tail(longer, index + 2))
}

fn relevance(skill: &Value, query: &str, terms: &[String]) -> Option<(u8, u32)> {
    let name = normalize(&field(skill, "name"));
    if name == query {
        return Some((0, 0));
    }
    if name.starts_with(query) {
        return Some((1, 0));
    }
    let words: Vec<&str> = name.split(' ').collect();
    let mut parts = vec![field(skill, "description"), field(skill, "category")];
    if let Some(tags) = skill.get("tags").and_then(Value::as_array) {
        parts.extend(tags.iter().map(|tag| js_string_or_empty(Some(tag))));
    }
    let metadata = normalize(&parts.join(" "));
    let mut text: Option<String> = None;
    let mut tier = 2;
    let mut total = 0;
    for term in terms {
        let matched = if words.contains(&term.as_str()) {
            2
        } else if words.iter().any(|word| word.starts_with(term.as_str())) {
            3
        } else if name.contains(term.as_str()) {
            4
        } else if metadata.contains(term.as_str()) {
            5
        } else if text
            .get_or_insert_with(|| {
                normalize(&format!(
                    "{} {}",
                    field(skill, "path"),
                    field(skill, "content")
                ))
            })
            .contains(term.as_str())
        {
            6
        } else if utf16_len(term) >= 4 && words.iter().any(|word| within_one_edit(term, word)) {
            7
        } else {
            return None;
        };
        tier = tier.max(matched);
        total += u32::from(matched);
    }
    Some((tier, total))
}

pub fn search_skills<'a>(skills: &[&'a Value], input: &str) -> Vec<&'a Value> {
    let query = normalize(input);
    if query.is_empty() {
        let mut all = skills.to_vec();
        all.sort_by(|a, b| compare_skills(a, b));
        return all;
    }
    let mut terms: Vec<String> = Vec::new();
    for term in query.split(' ') {
        if !terms.iter().any(|seen| seen == term) {
            terms.push(term.to_string());
        }
    }
    let mut scored: Vec<(u8, u32, &'a Value)> = skills
        .iter()
        .filter_map(|skill| {
            relevance(skill, &query, &terms).map(|(tier, total)| (tier, total, *skill))
        })
        .collect();
    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.cmp(&b.1))
            .then_with(|| compare_skills(a.2, b.2))
    });
    scored.into_iter().map(|(_, _, skill)| skill).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn names(skills: &[Value], query: &str) -> Vec<String> {
        let refs: Vec<&Value> = skills.iter().collect();
        search_skills(&refs, query)
            .into_iter()
            .map(|skill| skill["name"].as_str().unwrap().to_string())
            .collect()
    }

    fn ids(skills: &[Value], query: &str) -> Vec<String> {
        let refs: Vec<&Value> = skills.iter().collect();
        search_skills(&refs, query)
            .into_iter()
            .map(|skill| skill["id"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn name_matches_rank_ahead_of_metadata_instructions_and_typos() {
        let skills = vec![
            json!({"name": "check-grililng"}),
            json!({"name": "manual", "content": "Use grilling to check assumptions."}),
            json!({"name": "notes", "tags": ["grilling"]}),
            json!({"name": "dogrilling"}),
            json!({"name": "daily-grilling"}),
            json!({"name": "grilling-extra"}),
            json!({"name": "grilling"}),
        ];
        assert_eq!(
            names(&skills, "grilling"),
            [
                "grilling",
                "grilling-extra",
                "daily-grilling",
                "dogrilling",
                "notes",
                "manual",
                "check-grililng"
            ]
        );
    }

    #[test]
    fn search_normalizes_terms_and_requires_every_term_to_match() {
        let skills = vec![
            json!({"name": "review-diseño", "description": "Interface feedback"}),
            json!({"name": "design-pairing", "category": "Review"}),
            json!({"name": "design-audit", "description": "Check layouts"}),
        ];
        assert_eq!(names(&skills, "RÉVIEW / diséno"), ["review-diseño"]);
        assert_eq!(names(&skills, "design review"), ["design-pairing"]);
        assert!(names(&skills, "review operations").is_empty());
    }

    #[test]
    fn one_typo_per_name_term_handles_each_edit_type_and_excludes_short_or_distant_matches() {
        let skills = vec![json!({"name": "grilling"}), json!({"name": "code"})];
        for query in ["grililng", "griling", "grillling", "grilleng"] {
            assert_eq!(names(&skills, query), ["grilling"]);
        }
        for query in ["grxllxng", "cde", "codx deploy"] {
            assert!(names(&skills, query).is_empty());
        }
    }

    #[test]
    fn empty_queries_sort_alphabetically_and_equal_matches_have_a_stable_order() {
        let skills = vec![
            json!({"name": "review", "path": "/b", "id": "3"}),
            json!({"name": "audit", "id": "4"}),
            json!({"name": "review", "path": "/a", "id": "2"}),
            json!({"name": "review", "path": "/a", "id": "1"}),
        ];
        assert_eq!(ids(&skills, ""), ["4", "1", "2", "3"]);
        let mut reversed = skills.clone();
        reversed.reverse();
        assert_eq!(ids(&reversed, "review"), ["1", "2", "3"]);
    }

    #[test]
    fn instruction_text_is_searchable_after_edits() {
        let mut skill = json!({"name": "audit", "content": "Check accessibility."});
        assert_eq!(
            names(std::slice::from_ref(&skill), "accessibility"),
            ["audit"]
        );
        skill["content"] = json!("Check typography.");
        assert!(names(std::slice::from_ref(&skill), "accessibility").is_empty());
        assert_eq!(names(std::slice::from_ref(&skill), "typography"), ["audit"]);
    }
}
