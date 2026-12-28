#![allow(clippy::result_large_err)]

use crate::filesystem::join;

#[derive(Clone, Debug, PartialEq)]
pub struct SourceRoot {
    pub path: String,
    pub source: String,
    pub scope: String,
    pub writable: bool,
}

pub fn source_roots(home_dir: &str) -> Vec<SourceRoot> {
    [
        (".agents/skills", "Shared", "personal", true),
        (".codex/skills", "Codex", "personal", true),
        (".claude/skills", "Claude", "personal", true),
        (".kiro/skills", "Kiro", "personal", false),
        (
            ".codex/plugins/cache",
            "Codex plugin · cache",
            "plugin",
            false,
        ),
        (
            ".claude/plugins/cache",
            "Claude plugin · cache",
            "plugin",
            false,
        ),
    ]
    .into_iter()
    .map(|(folder, source, scope, writable)| SourceRoot {
        path: join(&[home_dir, folder]),
        source: source.into(),
        scope: scope.into(),
        writable,
    })
    .collect()
}
