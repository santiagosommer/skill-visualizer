use serde_json::{json, Value};
use std::fs;
use std::sync::Arc;
use sv_adapters::filesystem::{self, io_fail, join};
use sv_adapters::store::{create_store, StoreOptions};
use sv_app::api::LibraryApi;
use sv_domain::{Fail, Outcome};

pub struct Sandbox {
    pub root: String,
    pub home: String,
    pub data: String,
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn create_sandbox() -> Outcome<Sandbox> {
    let base = std::env::temp_dir().to_string_lossy().into_owned();
    let root = join(&[
        &base,
        &format!(
            "skill-visualizer-demo-{}",
            &filesystem::random_uuid().replace('-', "")[..8]
        ),
    ]);
    fs::create_dir(&root).map_err(io_fail)?;
    let home = join(&[&root, "home"]);
    let data = join(&[&root, "data"]);
    Ok(Sandbox { root, home, data })
}

fn put(home: &str, relative: &str, content: &str) -> Outcome<()> {
    let target = join(&[home, relative]);
    fs::create_dir_all(filesystem::dirname(&target)).map_err(io_fail)?;
    fs::write(target, content).map_err(io_fail)
}

fn skill(name: &str, description: &str, body: &str) -> String {
    format!(
        "---\nname: {name}\ndescription: {}\n---\n\n# {name}\n\n{body}\n",
        serde_json::to_string(description).unwrap_or_default()
    )
}

fn reviewed(store: &dyn LibraryApi, input: Value) -> Outcome<Value> {
    let review = store.review_library(&input)?;
    let rows: Vec<Value> = review
        .get("rows")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter(|row| row.get("enabled").and_then(Value::as_bool) == Some(true))
                .filter_map(|row| row.get("id").cloned())
                .collect()
        })
        .unwrap_or_default();
    store.apply_library(
        &json!({ "token": review.get("token").cloned().unwrap_or(Value::Null), "rows": rows }),
    )
}

pub fn build_demo(sandbox: &Sandbox) -> Outcome<Arc<dyn LibraryApi>> {
    let home = sandbox.home.as_str();
    fs::create_dir_all(home).map_err(io_fail)?;
    put(home, ".agents/skills/review-pr/SKILL.md", &skill("review-pr", "Review code changes before publishing a pull request.", "## When to use it\n\nBefore publishing changes or when you need a second review.\n\n## Procedure\n\n1. Read the context and the complete diff.\n2. Check the expected behavior.\n3. Run the relevant tests.\n4. Report findings with evidence.\n\n## Result\n\nA brief review with files, line numbers, and specific risks."))?;
    put(
        home,
        ".agents/skills/review-pr/references/checklist.md",
        "# Review checklist\n\n- Behavior\n- Edge cases\n- Tests\n- Clarity\n",
    )?;
    put(home, ".claude/skills/write-documentation/SKILL.md", &skill("write-documentation", "Write clear, concise documentation for engineering teams.", "## Steps\n\n1. Identify who needs the document.\n2. Explain the purpose in one sentence.\n3. Use specific examples.\n4. Verify the included commands."))?;
    put(home, ".codex/skills/prepare-meeting/SKILL.md", &skill("prepare-meeting", "Prepare an agenda with context, decisions, and open questions.", "## Input\n\nObjective and participants.\n\n## Output\n\n- Brief agenda\n- Required decisions\n- Open questions"))?;
    put(home, ".agents/skills/refine-idea/SKILL.md", &skill("refine-idea", "Refine an idea through questions until its scope is clear.", "## Procedure\n\nAsk about the problem before proposing a solution.\n\nSummarize agreements and open questions after each round."))?;
    put(
        home,
        ".codex/plugins/cache/example/1.0/skills/audit-accessibility/SKILL.md",
        &skill(
            "audit-accessibility",
            "Review keyboard navigation, contrast, and interface labels.",
            "## Review\n\nCheck visible focus, semantics, and error states.",
        ),
    )?;
    put(
        home,
        ".codex/plugins/cache/example/1.0/.claude-plugin/plugin.json",
        "{\"name\":\"accessibility-tools\"}",
    )?;
    put(
        home,
        ".codex/plugins/cache/openai-curated-remote/sample-tools/1.0/skills/sample-review/SKILL.md",
        &skill(
            "sample-review",
            "Example app-provided skill.",
            "## Review\n\nRead the sample files.",
        ),
    )?;
    put(
        home,
        ".codex/plugins/cache/example/1.0/README.md",
        "# Accessibility tools\n\nSkills and resources for interface reviews.\n",
    )?;
    put(
        home,
        ".codex/AGENTS.md",
        "# Working agreements\n\nUse short sentences. Verify changes before delivery.\n",
    )?;
    put(
        home,
        ".claude/CLAUDE.md",
        "# Preferences\n\nExplain important decisions and preserve code names.\n",
    )?;
    put(
        home,
        "projects/my-app/AGENTS.md",
        "# My application\n\nRun `npm test` after changing the code.\n",
    )?;
    put(
        home,
        "projects/my-app/src/AGENTS.md",
        "# Application code\n\nKeep functions small and state explicit.\n",
    )?;
    put(
        home,
        "projects/my-app/.agents/skills/test-api/SKILL.md",
        &skill(
            "test-api",
            "Verify the project API endpoints and errors.",
            "## Steps\n\nCheck authorization, valid input, and error cases.",
        ),
    )?;
    std::os::unix::fs::symlink(
        join(&[home, ".agents/skills/review-pr"]),
        join(&[home, ".claude/skills/review-pr"]),
    )
    .map_err(io_fail)?;
    let store: Arc<dyn LibraryApi> = create_store(StoreOptions {
        home_dir: sandbox.home.clone(),
        data_dir: sandbox.data.clone(),
        transaction_checkpoint: None,
    })?;
    store.add_project(&json!({ "path": join(&[home, "projects/my-app"]) }))?;
    put(
        home,
        "dotfiles/work/agents/skills/pending-notes/SKILL.md",
        &skill(
            "pending-notes",
            "Organize scratch notes for a review.",
            "Group the notes by topic.",
        ),
    )?;
    reviewed(
        store.as_ref(),
        json!({ "action": "create", "path": "~/dotfiles/work/agents" }),
    )?;
    reviewed(
        store.as_ref(),
        json!({ "action": "connect", "client": "claude" }),
    )?;
    store.create_skill(&json!({ "name": "plan-release", "description": "Prepare a release checklist before merging changes.", "body": "## Checklist\n\n1. Confirm the version.\n2. Review release notes.\n3. Run tests." }))?;
    put(
        home,
        ".kiro/skills/summarize-logs/SKILL.md",
        &skill(
            "summarize-logs",
            "Summarize build logs for a handoff.",
            "Group errors by cause and list their first occurrence.",
        ),
    )?;
    let overview = store.overview()?;
    let skills = overview
        .get("skills")
        .and_then(Value::as_array)
        .ok_or_else(|| Fail::bad("The demo overview has no skills."))?;
    for item in skills {
        let id = item.get("id").cloned().unwrap_or(Value::Null);
        match item.get("name").and_then(Value::as_str) {
            Some("review-pr") => {
                store.metadata(&json!({ "id": id, "category": "Engineering", "tags": ["code", "review"], "favorite": true }))?;
            }
            Some("refine-idea") => {
                store.metadata(
                    &json!({ "id": id, "category": "Planning", "tags": ["ideas"], "favorite": true }),
                )?;
            }
            _ => {}
        }
    }
    Ok(store)
}
