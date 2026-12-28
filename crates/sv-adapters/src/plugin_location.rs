#![allow(clippy::result_large_err)]

use crate::filesystem::{identifier, inside, join, relative};
use crate::source_roots::SourceRoot;
use serde_json::{json, Value};

const APP_PROVIDERS: [&str; 4] = [
    "openai-bundled",
    "openai-curated",
    "openai-curated-remote",
    "openai-primary-runtime",
];

pub fn plugin_location(file: &str, roots: &[SourceRoot]) -> Option<Value> {
    let cache = roots
        .iter()
        .find(|root| root.scope == "plugin" && inside(&root.path, file))?;
    let relative_path = relative(&cache.path, file);
    let parts: Vec<&str> = relative_path.split('/').collect();
    if parts.len() < 4 {
        return None;
    }
    let prefix = &parts[..if parts[2] == "skills" { 2 } else { 3 }];
    let mut pieces = vec![cache.path.as_str()];
    pieces.extend(prefix);
    let directory = join(&pieces);
    Some(json!({
        "id": identifier(&directory),
        "provider": if prefix.len() > 2 { prefix[0] } else { "" },
        "appProvided": cache.source.starts_with("Codex") && APP_PROVIDERS.contains(&prefix[0]),
        "name": if prefix.len() > 2 { prefix[prefix.len() - 2] } else { prefix[0] },
        "version": if prefix.len() > 1 { prefix[prefix.len() - 1] } else { "" },
        "client": if cache.source.starts_with("Claude") { "Claude" } else { "Codex" },
        "path": directory
    }))
}
