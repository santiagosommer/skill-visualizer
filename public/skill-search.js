const normalize = (value = "") => String(value ?? "").normalize("NFKD")
  .toLocaleLowerCase("en").replace(/\p{M}/gu, "").replace(/[^\p{L}\p{N}]+/gu, " ").trim();

const compareSkills = (a, b) => a.name.localeCompare(b.name, "en") ||
  (a.path || "").localeCompare(b.path || "", "en") || (a.id || "").localeCompare(b.id || "", "en");

const indexedText = new WeakMap();

function searchableText(skill) {
  const { path, content } = skill;
  const cached = indexedText.get(skill);
  if (cached && cached.path === path && cached.content === content) return cached.text;
  const text = normalize([path, content].join(" "));
  indexedText.set(skill, { path, content, text });
  return text;
}

function withinOneEdit(term, word) {
  if (Math.abs(term.length - word.length) > 1) return false;
  const [shorter, longer] = term.length <= word.length ? [term, word] : [word, term];
  let index = 0;
  while (index < shorter.length && shorter[index] === longer[index]) index++;
  if (shorter.length !== longer.length) return shorter.slice(index) === longer.slice(index + 1);
  return shorter.slice(index + 1) === longer.slice(index + 1) ||
    (shorter[index] === longer[index + 1] && shorter[index + 1] === longer[index] &&
      shorter.slice(index + 2) === longer.slice(index + 2));
}

function relevance(skill, query, terms) {
  const name = normalize(skill.name);
  if (name === query) return { tier: 0, total: 0 };
  if (name.startsWith(query)) return { tier: 1, total: 0 };
  const words = name.split(" ");
  const metadata = normalize([skill.description, skill.category, ...(skill.tags ?? [])].join(" "));
  let tier = 2;
  let total = 0;
  for (const term of terms) {
    let match;
    if (words.includes(term)) match = 2;
    else if (words.some((word) => word.startsWith(term))) match = 3;
    else if (name.includes(term)) match = 4;
    else if (metadata.includes(term)) match = 5;
    else if (searchableText(skill).includes(term)) match = 6;
    else if (term.length >= 4 && words.some((word) => withinOneEdit(term, word))) match = 7;
    else return null;
    tier = Math.max(tier, match);
    total += match;
  }
  return { tier, total };
}

export function searchSkills(skills, input) {
  const query = normalize(input);
  if (!query) return [...skills].sort(compareSkills);
  const terms = [...new Set(query.split(" "))];
  return skills.flatMap((skill) => {
    const score = relevance(skill, query, terms);
    return score ? [{ skill, ...score }] : [];
  }).sort((a, b) => a.tier - b.tier || a.total - b.total || compareSkills(a.skill, b.skill))
    .map(({ skill }) => skill);
}
