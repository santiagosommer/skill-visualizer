use crate::text::{is_js_space, js_trim};
use regex::{Captures, Regex};
use std::sync::OnceLock;

const WS: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";
const NL: &str = r"\n\r\x{2028}\x{2029}";

fn re(cell: &'static OnceLock<Regex>, pattern: impl FnOnce() -> String) -> &'static Regex {
    cell.get_or_init(|| Regex::new(&pattern()).expect("valid pattern"))
}

pub fn esc(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

fn inline(value: &str) -> String {
    static CODE: OnceLock<Regex> = OnceLock::new();
    static LINK: OnceLock<Regex> = OnceLock::new();
    static STRONG: OnceLock<Regex> = OnceLock::new();
    static EM: OnceLock<Regex> = OnceLock::new();
    static MARK: OnceLock<Regex> = OnceLock::new();
    let mut stash: Vec<String> = Vec::new();
    let escaped = esc(value);
    let out = re(&CODE, || "`([^`]+)`".to_string())
        .replace_all(&escaped, |caps: &Captures| {
            stash.push(format!("<code>{}</code>", &caps[1]));
            format!("\u{0}{}\u{0}", stash.len() - 1)
        })
        .into_owned();
    let out = re(&LINK, || format!(r"\[([^\]]+)\]\(([^{WS})]+)\)"))
        .replace_all(&out, |caps: &Captures| {
            let label = &caps[1];
            let href = &caps[2];
            let lower = href.to_ascii_lowercase();
            if lower.starts_with("http://") || lower.starts_with("https://") {
                format!(
                    "<a href=\"{href}\" target=\"_blank\" rel=\"noopener noreferrer\">{label}</a>"
                )
            } else {
                format!("{label} <code>{href}</code>")
            }
        })
        .into_owned();
    let out = re(&STRONG, || r"\*\*([^*]+)\*\*".to_string())
        .replace_all(&out, "<strong>${1}</strong>")
        .into_owned();
    let out = re(&EM, || r"\*([^*]+)\*".to_string())
        .replace_all(&out, "<em>${1}</em>")
        .into_owned();
    re(&MARK, || r"\x00([0-9]+)\x00".to_string())
        .replace_all(&out, |caps: &Captures| {
            caps[1]
                .parse::<usize>()
                .ok()
                .and_then(|index| stash.get(index).cloned())
                .unwrap_or_else(|| "undefined".to_string())
        })
        .into_owned()
}

struct List {
    kind: &'static str,
    items: Vec<String>,
}

fn flush(blocks: &mut Vec<String>, paragraph: &mut Vec<String>, list: &mut Option<List>) {
    if !paragraph.is_empty() {
        blocks.push(format!("<p>{}</p>", inline(&paragraph.join(" "))));
        paragraph.clear();
    }
    if let Some(list) = list.take() {
        let items: String = list
            .items
            .iter()
            .map(|item| format!("<li>{}</li>", inline(item)))
            .collect();
        blocks.push(format!("<{0}>{items}</{0}>", list.kind));
    }
}

fn starts_with_space_run(line: &str) -> &str {
    line.trim_start_matches(is_js_space)
}

pub fn markdown(text: &str) -> String {
    static FRONT: OnceLock<Regex> = OnceLock::new();
    static HEADING: OnceLock<Regex> = OnceLock::new();
    static BULLET: OnceLock<Regex> = OnceLock::new();
    static RULE: OnceLock<Regex> = OnceLock::new();
    let mut front = String::new();
    let mut content = text;
    if let Some(found) = re(&FRONT, || {
        r"^---\r?\n((?s:.)*?)\r?\n---(?:\r?\n|$)".to_string()
    })
    .captures(content)
    {
        let whole = found.get(0).expect("match");
        front = format!(
            "<details class=\"frontmatter\"><summary>View skill metadata</summary><pre><code>{}</code></pre></details>",
            esc(&found[1])
        );
        content = &content[whole.end()..];
    }
    let heading_re = re(&HEADING, || format!(r"^(#{{1,6}})[{WS}]+([^{NL}]+)"));
    let bullet_re = re(&BULLET, || {
        format!(r"^[{WS}]*(?:[-*+][{WS}]+|[0-9]+[.)][{WS}]+)([^{NL}]+)")
    });
    let rule_re = re(&RULE, || format!(r"^[{WS}]*(---+|\*\*\*+)[{WS}]*$"));
    let mut blocks: Vec<String> = Vec::new();
    let mut paragraph: Vec<String> = Vec::new();
    let mut code: Option<Vec<&str>> = None;
    let mut list: Option<List> = None;
    for line in content.split('\n') {
        if starts_with_space_run(line).starts_with("```") {
            if let Some(lines) = code.take() {
                blocks.push(format!(
                    "<pre><code>{}</code></pre>",
                    esc(&lines.join("\n"))
                ));
            } else {
                flush(&mut blocks, &mut paragraph, &mut list);
                code = Some(Vec::new());
            }
            continue;
        }
        if let Some(lines) = code.as_mut() {
            lines.push(line);
            continue;
        }
        let heading = heading_re.captures(line);
        let bullet = bullet_re.captures(line);
        if let Some(heading) = heading {
            flush(&mut blocks, &mut paragraph, &mut list);
            let level = heading[1].len().min(3);
            blocks.push(format!("<h{level}>{}</h{level}>", inline(&heading[2])));
        } else if rule_re.is_match(line) {
            flush(&mut blocks, &mut paragraph, &mut list);
            blocks.push("<hr>".to_string());
        } else if let Some(rest) = line.strip_prefix('>') {
            flush(&mut blocks, &mut paragraph, &mut list);
            let rest = match rest.chars().next() {
                Some(c) if is_js_space(c) => &rest[c.len_utf8()..],
                _ => rest,
            };
            blocks.push(format!("<blockquote>{}</blockquote>", inline(rest)));
        } else if let Some(bullet) = bullet {
            let kind = if starts_with_space_run(line).starts_with(|c: char| c.is_ascii_digit()) {
                "ol"
            } else {
                "ul"
            };
            if !paragraph.is_empty() || list.as_ref().is_some_and(|l| l.kind != kind) {
                flush(&mut blocks, &mut paragraph, &mut list);
            }
            list.get_or_insert_with(|| List {
                kind,
                items: Vec::new(),
            })
            .items
            .push(bullet[1].to_string());
        } else if js_trim(line).is_empty() {
            flush(&mut blocks, &mut paragraph, &mut list);
        } else {
            if list.is_some() {
                flush(&mut blocks, &mut paragraph, &mut list);
            }
            paragraph.push(line.to_string());
        }
    }
    flush(&mut blocks, &mut paragraph, &mut list);
    if let Some(lines) = code {
        blocks.push(format!(
            "<pre><code>{}</code></pre>",
            esc(&lines.join("\n"))
        ));
    }
    let body = if blocks.is_empty() {
        "<p class=\"muted\">This file is empty.</p>".to_string()
    } else {
        blocks.concat()
    };
    format!("{front}{body}")
}

fn unchanged(count: usize) -> String {
    format!(
        "… {count} unchanged {}",
        if count == 1 { "line" } else { "lines" }
    )
}

pub fn diff(old_text: &str, new_text: &str) -> String {
    let before: Vec<&str> = old_text.split('\n').collect();
    let after: Vec<&str> = new_text.split('\n').collect();
    let mut prefix = 0;
    let mut suffix = 0;
    while prefix < before.len() && prefix < after.len() && before[prefix] == after[prefix] {
        prefix += 1;
    }
    while suffix < before.len() - prefix
        && suffix < after.len() - prefix
        && before[before.len() - 1 - suffix] == after[after.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let mut lines = String::new();
    let mut add = |kind: &str, value: &str| {
        let marker = match kind {
            "add" => "+ ",
            "remove" => "− ",
            _ => "  ",
        };
        lines.push_str(&format!(
            "<span class=\"diff-line {kind}\">{marker}{}</span>",
            esc(value)
        ));
    };
    if prefix > 3 {
        add("same", &unchanged(prefix - 3));
    }
    for line in &before[prefix.saturating_sub(3)..prefix] {
        add("same", line);
    }
    for line in &before[prefix..before.len() - suffix] {
        add("remove", line);
    }
    for line in &after[prefix..after.len() - suffix] {
        add("add", line);
    }
    let tail = after.len() - suffix;
    for line in &after[tail..(tail + 3).min(after.len())] {
        add("same", line);
    }
    if suffix > 3 {
        add("same", &unchanged(suffix - 3));
    }
    let body = if lines.is_empty() {
        "<span class=\"diff-line same\">No changes.</span>".to_string()
    } else {
        lines
    };
    format!(
        "<div class=\"diff-legend\"><span>− Previous version</span><span>+ Proposed version</span></div><div class=\"diff\">{body}</div>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_escapes_html_and_does_not_turn_executable_urls_into_links() {
        let html = markdown(
            "---\nname: <script>alert(1)</script>\n---\n# Heading\n\n<img src=x onerror=alert(1)>\n\n[bad](javascript:alert) [safe](https://example.com)",
        );
        assert!(!html.contains("<script>"));
        assert!(!html.contains("<img"));
        assert!(!html.contains("href=\"javascript:"));
        assert!(html.contains("&lt;img"));
        assert!(html.contains(
            "href=\"https://example.com\" target=\"_blank\" rel=\"noopener noreferrer\""
        ));
    }

    #[test]
    fn review_differences_escape_user_content_and_distinguish_removed_and_added_lines() {
        let html = diff("keep\n<script>old</script>\nend", "keep\n<img src=x>\nend");
        assert!(html.contains("diff-line remove\">− &lt;script&gt;old&lt;/script&gt;"));
        assert!(html.contains("diff-line add\">+ &lt;img src=x&gt;"));
        assert!(!html.contains("<script>"));
        assert!(!html.contains("<img"));
    }

    #[test]
    fn markdown_blocks_match_the_reference_output() {
        assert_eq!(markdown(""), "<p class=\"muted\">This file is empty.</p>");
        assert_eq!(
            markdown("# T\r\n- a\n- b\n1. c\n> q\n---\n`x` **b** *i*\n```\ncode <\n```"),
            "<h1>T</h1><ul><li>a</li><li>b</li></ul><ol><li>c</li></ol><blockquote>q</blockquote><hr><p><code>x</code> <strong>b</strong> <em>i</em></p><pre><code>code &lt;</code></pre>"
        );
        assert_eq!(markdown("[x](ftp://a)"), "<p>x <code>ftp://a</code></p>");
    }

    #[test]
    fn diff_collapses_long_unchanged_runs() {
        let old = "1\n2\n3\n4\n5\n6\nold\n7\n8\n9\n10\n11";
        let new = "1\n2\n3\n4\n5\n6\nnew\n7\n8\n9\n10\n11";
        let html = diff(old, new);
        assert!(html.contains("… 3 unchanged lines"));
        assert!(
            diff("a", "a").contains("No changes.") || diff("a", "a").contains("diff-line same")
        );
    }
}
