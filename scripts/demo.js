import { mkdtemp, mkdir, writeFile, symlink, rm } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { createStore } from '../lib/store.js';
import { createApp } from '../server.js';

const sandbox = await mkdtemp(path.join(os.tmpdir(), 'skill-visualizer-demo-'));
const homeDir = path.join(sandbox, 'home');
const dataDir = path.join(sandbox, 'data');
async function put(relative, content) {
  const target = path.join(homeDir, relative);
  await mkdir(path.dirname(target), { recursive: true });
  await writeFile(target, content);
}
function skill(name, description, body) {
  return `---\nname: ${name}\ndescription: ${JSON.stringify(description)}\n---\n\n# ${name}\n\n${body}\n`;
}
await put('.agents/skills/review-pr/SKILL.md', skill('review-pr', 'Review code changes before publishing a pull request.', '## When to use it\n\nBefore publishing changes or when you need a second review.\n\n## Procedure\n\n1. Read the context and the complete diff.\n2. Check the expected behavior.\n3. Run the relevant tests.\n4. Report findings with evidence.\n\n## Result\n\nA brief review with files, line numbers, and specific risks.'));
await put('.agents/skills/review-pr/references/checklist.md', '# Review checklist\n\n- Behavior\n- Edge cases\n- Tests\n- Clarity\n');
await put('.claude/skills/write-documentation/SKILL.md', skill('write-documentation', 'Write clear, concise documentation for engineering teams.', '## Steps\n\n1. Identify who needs the document.\n2. Explain the purpose in one sentence.\n3. Use specific examples.\n4. Verify the included commands.'));
await put('.codex/skills/prepare-meeting/SKILL.md', skill('prepare-meeting', 'Prepare an agenda with context, decisions, and open questions.', '## Input\n\nObjective and participants.\n\n## Output\n\n- Brief agenda\n- Required decisions\n- Open questions'));
await put('.agents/skills/refine-idea/SKILL.md', skill('refine-idea', 'Refine an idea through questions until its scope is clear.', '## Procedure\n\nAsk about the problem before proposing a solution.\n\nSummarize agreements and open questions after each round.'));
await put('.codex/plugins/cache/example/1.0/skills/audit-accessibility/SKILL.md', skill('audit-accessibility', 'Review keyboard navigation, contrast, and interface labels.', '## Review\n\nCheck visible focus, semantics, and error states.'));
await put('.codex/plugins/cache/example/1.0/.claude-plugin/plugin.json', '{"name":"accessibility-tools"}');
await put('.codex/plugins/cache/openai-curated-remote/sample-tools/1.0/skills/sample-review/SKILL.md', skill('sample-review', 'Example app-provided skill.', '## Review\n\nRead the sample files.'));
await put('.codex/plugins/cache/example/1.0/README.md', '# Accessibility tools\n\nSkills and resources for interface reviews.\n');
await put('.codex/AGENTS.md', '# Working agreements\n\nUse short sentences. Verify changes before delivery.\n');
await put('.claude/CLAUDE.md', '# Preferences\n\nExplain important decisions and preserve code names.\n');
await put('projects/my-app/AGENTS.md', '# My application\n\nRun `npm test` after changing the code.\n');
await put('projects/my-app/src/AGENTS.md', '# Application code\n\nKeep functions small and state explicit.\n');
await put('projects/my-app/.agents/skills/test-api/SKILL.md', skill('test-api', 'Verify the project API endpoints and errors.', '## Steps\n\nCheck authorization, valid input, and error cases.'));
await symlink(path.join(homeDir, '.agents/skills/review-pr'), path.join(homeDir, '.claude/skills/review-pr'));
const store = await createStore({ homeDir, dataDir });
await store.addProject({ path: path.join(homeDir, 'projects/my-app') });
async function reviewed(input) {
  const review = await store.reviewLibrary(input);
  return store.applyLibrary({ token: review.token, rows: review.rows.filter((row) => row.enabled).map((row) => row.id) });
}
await put('dotfiles/work/agents/skills/pending-notes/SKILL.md', skill('pending-notes', 'Organize scratch notes for a review.', 'Group the notes by topic.'));
await reviewed({ action: 'create', path: '~/dotfiles/work/agents' });
await reviewed({ action: 'connect', client: 'claude' });
await store.createSkill({ name: 'plan-release', description: 'Prepare a release checklist before merging changes.', body: '## Checklist\n\n1. Confirm the version.\n2. Review release notes.\n3. Run tests.' });
await put('.kiro/skills/summarize-logs/SKILL.md', skill('summarize-logs', 'Summarize build logs for a handoff.', 'Group errors by cause and list their first occurrence.'));
const overview = await store.overview();
for (const item of overview.skills) {
  if (item.name === 'review-pr') await store.metadata({ id: item.id, category: 'Engineering', tags: ['code', 'review'], favorite: true });
  if (item.name === 'refine-idea') await store.metadata({ id: item.id, category: 'Planning', tags: ['ideas'], favorite: true });
}
const app = await createApp({ store, demo: true });
const port = Number(process.env.PORT ?? 4318);
app.on('error', async error => { process.stderr.write(`${error.message}\n`); await rm(sandbox, { recursive: true, force: true }); process.exit(1); });
app.listen(port, '127.0.0.1', () => process.stdout.write(`Isolated demo · http://127.0.0.1:${port}\nTest files: ${homeDir}\n`));
for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => app.close(async () => { await rm(sandbox, { recursive: true, force: true }); process.exit(0); }));
