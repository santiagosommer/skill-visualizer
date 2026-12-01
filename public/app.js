import { buildHierarchy, renderHierarchy } from "./hierarchy.js";
import { esc, markdown, diff } from "./render-content.js";
import { searchSkills } from "./skill-search.js";

const $ = (query, root = document) => root.querySelector(query);
const icons = {
  library: '<path d="M4 4h5v16H4zm11 0h5v16h-5zM10 5l4-1 4 15-4 1"/>',
  search: '<circle cx="10.5" cy="10.5" r="6.5"/><path d="m16 16 4 4"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  refresh:
    '<path d="M20 7v5h-5M4 17v-5h5M6 7a7 7 0 0 1 12-2l2 3M4 16l2 3a7 7 0 0 0 12-2"/>',
  folder: '<path d="M3 7V5h6l2 2h10v13H3z"/>',
  file: '<path d="M6 3h8l4 4v14H6zM14 3v5h5M9 12h6M9 16h6"/>',
  archive: '<path d="M3 4h18v5H3zM5 9v11h14V9M9 13h6"/>',
  layers: '<path d="m12 3 10 5-10 5L2 8zM3 12l9 5 9-5M3 16l9 5 9-5"/>',
  star: '<path d="m12 3 2.8 5.8 6.4.9-4.6 4.5 1.1 6.4-5.7-3-5.7 3 1.1-6.4L2.8 9.7l6.4-.9z"/>',
  back: '<path d="m14 5-7 7 7 7M7 12h14"/>',
  filters: '<path d="M4 7h16M4 17h16"/><circle cx="9" cy="7" r="2" fill="var(--bg)"/><circle cx="15" cy="17" r="2" fill="var(--bg)"/>',
  chevron: '<path d="m7 10 5 5 5-5"/>',
  close: '<path d="m6 6 12 12M6 18 18 6"/>',
  settings: '<circle cx="12" cy="12" r="3"/><path d="M12 2v3m0 14v3M2 12h3m14 0h3M5 5l2 2m10 10 2 2m0-14-2 2M7 17l-2 2"/>',
};
const icon = (name) =>
  `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${icons[name] || icons.file}</svg>`;
const scopeName = (scope) =>
  ({
    personal: "Personal",
    project: "Project",
    plugin: "Plugin",
    system: "System",
    global: "Global",
  })[scope] || scope;
const shortPath = (value) =>
  String(value || "")
    .replace(/^\/Users\/[^/]+\//, "~/")
    .replace(/^\/home\/[^/]+\//, "~/");
const date = (value) =>
  new Intl.DateTimeFormat("en", {
    dateStyle: "medium",
    timeStyle: "short",
  }).format(new Date(value));
const state = {
  data: {
    skills: [],
    instructions: [],
    projects: [],
    archives: [],
    warnings: [],
  },
  view: "tree",
  expanded: new Set(),
  expandAll: false,
  collapseAll: false,
  collapsed: new Set(),
  treeKey: null,
  pluginFiles: new Map(),
  pluginRevision: 0,
  scan: { status: "idle", revision: -1 },
  section: "personal",
  filter: "all",
  pluginOrigin: "custom",
  query: "",
  source: "",
  category: "",
  tag: "",
  projectId: "",
  mapDirectory: "",
  selected: null,
  detail: null,
  file: "",
  loaded: null,
  draft: "",
  editing: false,
  tab: "content",
  history: [],
  loading: false,
  token: "",
  request: 0,
  filtersOpen: false,
  connectionsTab: null,
  listScroll: 0,
  lastSelected: null,
  listWindowScroll: 0,
};
const dialog = $("#dialog");
const skillDialog = $("#skill-dialog");
function transitionRegion(selector) {
  if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  $(selector)?.animate(
    [{ opacity: 0.65, transform: "translateY(3px)" }, { opacity: 1, transform: "translateY(0)" }],
    { duration: 160, easing: "cubic-bezier(0.25, 1, 0.5, 1)" },
  );
}

let toastTimer;
let dialogAction = null;
let dialogContext = null;
let dialogInvoker = null;
let actionInvoker = null;

async function api(path, payload) {
  const options =
    payload === undefined
      ? {}
      : {
          method: "POST",
          headers: {
            "Content-Type": "application/json",
            "x-session-token": state.token,
          },
          body: JSON.stringify(payload),
        };
  const response = await fetch(`/api/${path}`, options);
  const result = await response.json();
  if (!response.ok) {
    const error = new Error(
      result.error || "The operation could not be completed.",
    );
    Object.assign(error, result, { status: response.status });
    throw error;
  }
  return result;
}

function notify(message, error = false) {
  const toast = $("#toast");
  toast.textContent = message;
  toast.className = error ? "error" : "";
  toast.hidden = false;
  $("#announcer").textContent = message;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(
    () => {
      toast.hidden = true;
    },
    error ? 7000 : 4000,
  );
}

function dirty() {
  return state.editing && state.loaded && state.draft !== state.loaded.content;
}
function metadataDirty() {
  const form = $("#metadata-form");
  const item = state.detail?.item;
  if (!form || !item) return false;
  return (
    form.elements.category.value.trim() !== (item.category || "") ||
    form.elements.tags.value
      .split(",")
      .map((value) => value.trim())
      .filter(Boolean)
      .join(",") !== (item.tags || []).join(",") ||
    form.elements.favorite.checked !== !!item.favorite
  );
}

function canLeave() {
  return (
    (!dirty() && !metadataDirty()) ||
    window.confirm("You have unsaved changes. Discard them and continue?")
  );
}
function skillItem(item) {
  return item && Object.hasOwn(item, "description");
}

function itemSource(item) {
  return skillItem(item) ? item.source : item.client || item.source;
}

function copiedSource(origin) {
  const sourcePath = String(origin.path || "").replaceAll("\\", "/");
  if (
    origin.source === "Compartida" &&
    /\/\.agents\/skills\//.test(sourcePath)
  ) {
    return "Shared";
  }
  if (/\/\.(codex|claude)\/plugins\/cache\//.test(sourcePath)) {
    return (
      {
        "Plugin Codex · caché": "Codex plugin · cache",
        "Plugin Claude · caché": "Claude plugin · cache",
        "Plugin · caché": "Plugin · cache",
      }[origin.source] || origin.source
    );
  }
  return origin.source;
}

function inProject(item, projectId) {
  return item.projectId === projectId || item.projectIds?.includes(projectId);
}

const sections = [
  ["personal", "My skills", "library"],
  ["projects", "Projects", "folder"],
  ["instructions", "Instructions", "file"],
  ["plugins", "Plugins & system", "layers"],
  ["retired", "Retired", "archive"],
];

function projectPickerVisible() {
  return state.section === "projects" && !state.projectId;
}

function hasHierarchy() {
  return ["projects", "instructions", "plugins"].includes(state.section);
}

function headingInfo() {
  return {
    title: state.section === "projects" && state.projectId
      ? state.data.projects.find((project) => project.id === state.projectId)?.name || "Project"
      : sections.find(([key]) => key === state.section)?.[1] || "My skills",
    search: {
      personal: "Search my skills…",
      projects:
        state.view === "tree"
          ? "Search project files…"
          : "Search project skills…",
      instructions: "Search instructions…",
      plugins: "Search plugins and system skills…",
      retired: "Search retired skills…",
    }[state.section],
  };
}

function rememberFocus(element = document.activeElement) {
  if (!element || element === document.body) return null;
  return {
    element,
    id: element.id,
    action: element.dataset.action,
    view: element.dataset.view,
    origin: element.dataset.origin,
    item: element.dataset.id,
    tab: element.dataset.tab,
    filter: element.dataset.filter,
    section: element.dataset.section,
    treeKey: element.dataset.treeKey,
  };
}

function focusElement(target) {
  if (target && !target.disabled && target.getClientRects().length) {
    target.focus({ preventScroll: true });
    return true;
  }
  return false;
}

function restoreFocus(saved) {
  if (!saved || dialog.open) return;
  if (saved.element?.isConnected && focusElement(saved.element)) return;
  if (saved.id && focusElement(document.getElementById(saved.id))) return;
  const target = [...document.querySelectorAll("[data-action]")].find(
    (element) =>
      element.dataset.action === saved.action &&
      element.dataset.view === saved.view &&
      element.dataset.origin === saved.origin &&
      element.dataset.id === saved.item &&
      element.dataset.tab === saved.tab &&
      element.dataset.filter === saved.filter &&
      element.dataset.section === saved.section &&
      element.dataset.treeKey === saved.treeKey,
  );
  if (focusElement(target)) return;
  focusElement($("#detail-title") || $("#section-title"));
}

function rememberList() {
  const list = $("#library-list");
  if (list?.getClientRects().length) state.listScroll = list.scrollTop;
}

function restoreList() {
  const list = $("#library-list");
  if (list) list.scrollTop = state.listScroll;
}

function focusRow(id) {
  const rows = [...document.querySelectorAll(".skill-row")];
  const row =
    rows.find(
      (item) =>
        item.dataset.id === id && item.dataset.treeKey === state.treeKey,
    ) || rows.find((item) => item.dataset.id === id);
  restoreList();
  return focusElement(row);
}

function syncEditingLayout() {
  const personal = state.section === "personal";
  const wasEditing = $(".layout")?.classList.contains("is-editing");
  if (state.editing && !wasEditing) rememberList();
  $(".layout")?.classList.toggle("is-editing", !personal && state.editing);
  $(".workspace")?.classList.toggle("showing-detail", !personal && !!state.selected);
  skillDialog.classList.toggle("is-editing", personal && state.editing);
  if (wasEditing && !state.editing) restoreList();
}

function visibleItems() {
  if (!state.data) return [];
  let items =
    state.section === "instructions"
      ? state.data.instructions
      : state.data.skills;
  if (state.section === "personal")
    items = items.filter((item) => item.scope === "personal");
  if (state.section === "plugins")
    items = items.filter((item) => ["plugin", "system"].includes(item.scope));
  if (state.section === "plugins" && state.pluginOrigin !== "all")
    items = items.filter((item) => state.pluginOrigin === "app" ? item.appProvided : !item.appProvided);
  if (state.section === "projects" && state.view === "tree")
    items = [...state.data.skills, ...state.data.instructions];
  if (state.section === "projects")
    items = items.filter(
      (item) => item.scope === "project" || item.projectIds?.length,
    );
  if (state.projectId && ["projects", "instructions"].includes(state.section))
    items = items.filter(
      (item) =>
        inProject(item, state.projectId) ||
        (state.section === "instructions" && item.scope === "global"),
    );
  if (state.filter === "favorites" && state.section === "personal")
    items = items.filter((item) => item.favorite);
  if (state.filter === "uncategorized" && state.section === "personal")
    items = items.filter((item) => !item.category);
  if (state.source)
    items = items.filter(
      (item) =>
        (state.section === "projects" ? item.source : itemSource(item)) ===
        state.source,
    );
  if (state.category)
    items = items.filter((item) => item.category === state.category);
  if (state.tag)
    items = items.filter((item) => (item.tags || []).includes(state.tag));
  if (state.section === "personal") return searchSkills(items, state.query);
  const terms = state.query.toLocaleLowerCase().split(/\s+/).filter(Boolean);
  if (terms.length)
    items = items.filter((item) => {
      const haystack = [
        item.name,
        item.description,
        item.content,
        item.path,
        item.category,
        item.plugin?.name,
        item.plugin?.version,
        item.plugin?.client,
        ...(item.tags || []),
      ]
        .join(" ")
        .toLocaleLowerCase();
      return terms.every((term) => haystack.includes(term));
    });
  return [...items].sort((a, b) => a.name.localeCompare(b.name, "en"));
}

function options(values, selected, placeholder) {
  return `<option value="">${esc(placeholder)}</option>${[
    ...new Set(values.filter(Boolean)),
  ]
    .sort((a, b) => a.localeCompare(b, "en"))
    .map(
      (value) =>
        `<option value="${esc(value)}" ${selected === value ? "selected" : ""}>${esc(value)}</option>`,
    )
    .join("")}`;
}

function searchField(placeholder) {
  return `<div class="search-wrap">${icon("search")}<label class="sr-only" for="search">${esc(placeholder.replace("…", ""))}</label><input id="search" type="search" placeholder="${esc(placeholder)}" value="${esc(state.query)}" autocomplete="off"><span class="search-shortcut" aria-hidden="true">/</span></div>`;
}

function render() {
  if (!state.data) return;
  rememberList();
  const savedFocus = rememberFocus();
  const info = headingInfo();
  const personal = state.section === "personal";
  const nav = ([section, title, symbol]) =>
    `<button class="nav-button ${state.section === section ? "active" : ""}" data-action="nav" data-section="${section}" ${state.section === section ? 'aria-current="page"' : ""}>${icon(symbol)}<span>${title}</span></button>`;
  const createAction = {
    personal: ["new-skill", "Create skill"],
    projects: projectPickerVisible() ? ["add-project", "Add project"] : null,
    instructions: ["new-instruction", "Create instructions"],
  }[state.section];
  const project = state.section === "projects" && state.data.projects.find((item) => item.id === state.projectId);
  $("#app").innerHTML = `
    <div class="layout ${!personal && state.editing ? "is-editing" : ""}">
      <aside class="sidebar" aria-label="Main navigation">
        <div class="brand"><span class="brand-icon" aria-hidden="true">▥</span><span>Skill Library</span></div>
        <nav class="desktop-navigation">${sections.map(nav).join("")}</nav>
        <label class="mobile-sections"><span class="sr-only">Sections</span><select id="section-select">${sections.map(([key, label]) => `<option value="${key}" ${state.section === key ? "selected" : ""}>${label}</option>`).join("")}</select></label>
        <div class="sidebar-foot"><button class="ghost settings-button" data-action="library-settings" aria-label="Settings" title="Settings">${icon("settings")}<span>Settings</span></button></div>
      </aside>
      <main class="workspace ${!personal && state.selected ? "showing-detail" : ""}" id="main">
        <header class="topbar${personal ? " personal-topbar" : ""}">
          ${project ? `<div class="project-heading"><button class="ghost project-back" data-action="project-picker">${icon("back")}Projects</button><h1 id="section-title" tabindex="-1">${esc(info.title)}</h1><p class="project-path mono">${esc(shortPath(project.path))}</p></div>` : `<h1 id="section-title" tabindex="-1">${esc(info.title)}</h1>`}
          ${!personal && !projectPickerVisible() ? searchField(info.search) : ""}
          ${!projectPickerVisible() ? `<button class="refresh ghost" data-action="refresh" aria-label="Refresh files" title="Refresh files">${icon("refresh")}</button>` : ""}
          ${createAction ? `<button class="primary section-create" data-action="${createAction[0]}">${icon("plus")}${createAction[1]}</button>` : ""}
        </header>
        <div id="scan-status" class="discovery-status" role="status"></div>
        <div id="filters"></div>
        <div id="scan-warnings"></div>
        ${projectPickerVisible() ? '<div id="project-picker" class="project-picker wide-content" aria-label="Choose a project"></div>' : state.section === "retired" ? '<div id="archives" class="wide-content"></div>' : `<div class="content-split ${personal ? "personal-list" : state.selected ? "has-selection" : ""}"><div class="library-list" id="library-list" aria-label="Discovered files">${personal ? `<div class="library-search">${searchField(info.search)}</div>` : ""}<div id="library-results"></div></div>${personal ? "" : '<section class="detail" id="detail" aria-label="File details"></section>'}</div>`}
      </main>
    </div>`;
  renderScanStatus();
  renderFilters();
  renderList();
  renderDetail();
  restoreList();
  restoreFocus(savedFocus);
}

function renderFilters() {
  const target = $("#filters");
  if (!target) return;
  if (projectPickerVisible()) {
    target.innerHTML = "";
    return;
  }
  const search = $("#search");
  if (search) {
    search.placeholder = headingInfo().search;
    search.setAttribute("aria-label", headingInfo().search.replace("…", ""));
  }
  if (state.section === "retired") {
    target.innerHTML =
      '<div class="filter-status"><div id="active-filters" class="active-filters"></div><span class="count" id="result-count"></span></div>';
    renderActiveFilters();
    return;
  }
  const items =
    state.section === "instructions"
      ? state.data.instructions
      : state.data.skills.filter((item) =>
          state.section === "personal"
            ? item.scope === "personal"
            : state.section === "plugins"
              ? ["plugin", "system"].includes(item.scope)
              : item.scope === "project" || item.projectIds?.length,
        ).filter((item) => state.section !== "projects" || inProject(item, state.projectId));
  target.innerHTML = `<div class="filterbar">${hasHierarchy() ? `<div class="browse-controls">
    <div class="local-views" role="group" aria-label="File view"><button data-action="view" data-view="tree" aria-pressed="${state.view === "tree"}">Tree</button><button data-action="view" data-view="list" aria-pressed="${state.view === "list"}">List</button></div>
    ${state.view === "tree" ? '<div class="tree-expansion" role="group" aria-label="Tree expansion"><button data-action="expand-all">Expand all</button><button data-action="collapse-all">Collapse all</button></div>' : ""}
    </div>` : ""}
    ${
      state.section === "personal"
        ? `<div class="local-views library-views" role="group" aria-label="Library view">${[
            ["all", "All"],
            ["favorites", "Favorites"],
            ["uncategorized", "Uncategorized"],
          ]
            .map(
              ([key, label]) =>
                `<button data-action="local-filter" data-filter="${key}" aria-pressed="${state.filter === key}" class="${state.filter === key ? "active" : ""}">${label}</button>`,
            )
            .join("")}</div>`
        : ""
    }
    ${state.section === "plugins" ? `<div class="local-views library-views" role="group" aria-label="Plugin origin">${[["custom", "Custom & third-party"], ["app", "App-provided"], ["all", "All"]].map(([value, label]) => `<button data-action="plugin-origin" data-origin="${value}" aria-pressed="${state.pluginOrigin === value}">${label}</button>`).join("")}</div>` : ""}
    ${state.section === "instructions" ? `<label class="project-context">Project<select id="project-filter"><option value="">${state.section === "instructions" ? "All projects and global" : "All projects"}</option>${state.data.projects.map((project) => `<option value="${esc(project.id)}" ${state.projectId === project.id ? "selected" : ""}>${esc(project.name)}</option>`).join("")}</select></label>` : ""}
    <button class="filter-trigger" id="filter-trigger" data-action="toggle-filters" aria-expanded="${state.filtersOpen}" aria-controls="filter-fields">${icon("filters")}<span>Filters</span><span class="filter-count" hidden></span><span class="filter-chevron">${icon("chevron")}</span></button><div class="filter-fields" id="filter-fields" ${state.filtersOpen ? "" : "hidden"}><label>Source<select id="source-filter">${options(items.map(itemSource), state.source, "All sources")}</select></label>${
      state.section !== "instructions"
        ? `<label>Category<select id="category-filter">${options(
            items.map((item) => item.category),
            state.category,
            "All categories",
          )}</select></label><label>Tag<select id="tag-filter">${options(
            items.flatMap((item) => item.tags || []),
            state.tag,
            "All tags",
          )}</select></label>`
        : ""
    }</div>
  </div><div class="filter-status"><div id="active-filters" class="active-filters"></div><span class="count" id="result-count"></span></div>`;
  renderActiveFilters();

}

function renderActiveFilters() {
  const target = $("#active-filters");
  if (!target) return;
  const filterCount = [state.source, state.category, state.tag].filter(Boolean).length;
  const disclosure = $("#filter-trigger");
  const count = $(".filter-count", disclosure || document);
  disclosure?.classList.toggle("has-filters", filterCount > 0);
  if (count) {
    count.hidden = !filterCount;
    count.textContent = String(filterCount);
    count.setAttribute("aria-label", `${filterCount} active ${filterCount === 1 ? "filter" : "filters"}`);
  }
  const chips = [
    ["query", state.query ? `Search: ${state.query}` : ""],
    ["source", state.source ? `Source: ${state.source}` : ""],
    ["category", state.category ? `Category: ${state.category}` : ""],
    ["tag", state.tag ? `Tag: ${state.tag}` : ""],
  ].filter(([, label]) => label);
  target.innerHTML =
    chips
      .map(
        ([key, label]) =>
          `<button class="filter-chip" data-action="remove-filter" data-key="${key}" aria-label="Remove ${esc(label)}">${esc(label)}<span aria-hidden="true">×</span></button>`,
      )
      .join("") +
    (chips.length
      ? '<button class="clear-filters ghost" data-action="clear-filters">Clear filters</button>'
      : "");
}

function renderProjectPicker() {
  const target = $("#project-picker");
  if (!target) return;
  const projects = [...state.data.projects].sort((a, b) => a.name.localeCompare(b.name, "en") || a.path.localeCompare(b.path));
  target.innerHTML = projects.length
    ? `<ul class="project-choices">${projects.map((project) => `<li><button class="project-choice" data-action="open-project" data-id="${esc(project.id)}">${icon("folder")}<span class="project-choice-copy"><strong>${esc(project.name)}</strong><span class="project-path mono">${esc(shortPath(project.path))}</span></span><span class="project-choice-arrow">${icon("chevron")}</span></button></li>`).join("")}</ul>`
    : `<div class="empty project-empty"><h2>Add your first project</h2><p>Choose a repository folder to browse its skills and instructions.</p></div>`;
}

function renderList() {
  if (projectPickerVisible()) {
    renderProjectPicker();
    return;
  }
  if (state.section === "retired") {
    renderArchives();
    return;
  }
  const list = $("#library-results");
  if (!list) return;
  const items = visibleItems();
  if (hasHierarchy() && state.view === "tree") {
    $("#result-count").textContent =
      `${items.length} ${items.length === 1 ? "file" : "files"}`;
    const nodes = buildHierarchy(items, state.data.projects, {
      section: state.section,
      projectId: state.projectId,
      pluginFiles: state.pluginFiles,
    });
    if (state.section === "plugins")
      $("#result-count").textContent =
        `${items.length} ${items.length === 1 ? "skill" : "skills"} in ${nodes.length} ${nodes.length === 1 ? "group" : "groups"}`;
    list.innerHTML =
      `<p class="hierarchy-note">${state.section === "plugins" ? "Open a plugin to load its read-only files." : "Discovered files, not verified session loading."}</p>` +
      (nodes.length
        ? renderHierarchy(nodes, {
            selected: state.selected,
            expanded: state.expanded,
            collapsed: state.collapsed,
            expandAll: state.expandAll,
            collapseAll: state.collapseAll,
            filtered: !!(
              state.query ||
              state.source ||
              state.category ||
              state.tag
            ),
          })
        : `<div class="list-empty">${state.scan.status === "scanning" ? "Looking for skills and instructions…" : "No files match this view."}</div>`);
    return;
  }
  $("#result-count").textContent =
    `${items.length} ${state.section === "instructions" ? (items.length === 1 ? "file" : "files") : items.length === 1 ? "skill" : "skills"}`;
  if (!items.length) {
    list.innerHTML = `<div class="list-empty">${state.section === "projects" && !state.data.projects.length ? "Add a project to explore its skills." : state.scan.status === "scanning" ? "Looking for files…" : "No results match this view."}</div>`;
    return;
  }
  list.innerHTML = items
    .map(
      (item) =>
        `<button class="skill-row ${state.selected === item.id ? "selected" : ""}" data-action="select" data-id="${esc(item.id)}" aria-pressed="${state.selected === item.id}"><span class="row-title">${esc(item.name)}${item.favorite ? '<span class="star" aria-label="Favorite">★</span>' : ""}</span><span class="row-description ${skillItem(item) ? "" : "mono"}">${esc(skillItem(item) ? item.description || shortPath(item.locations?.[0] || item.path) : shortPath(item.locations?.[0] || item.path))}</span><span class="row-meta"><span>${esc(itemSource(item) || scopeName(item.scope))}</span>${state.section === "plugins" ? `<span class="pill">${item.appProvided ? "App-provided" : "Custom & third-party"}</span>` : ""}${!item.writable ? `<span class="pill readonly">${item.library?.status === "pending" ? "Pending registration" : "Read-only"}</span>` : ""}</span></button>`,
    )
    .join("");
}

function renderArchives() {
  const target = $("#archives");
  if (!target) return;
  const items = state.data.archives.filter((item) =>
    `${item.name} ${item.originalPath}`
      .toLocaleLowerCase()
      .includes(state.query.toLocaleLowerCase()),
  );
  if ($("#result-count"))
    $("#result-count").textContent =
      `${items.length} ${items.length === 1 ? "skill" : "skills"}`;
  target.innerHTML = items.length
    ? items
        .map(
          (item) =>
            `<div class="archive-row"><div><h3>${esc(item.name)}</h3><p>${esc(shortPath(item.originalPath))}</p><small>Retired on ${esc(date(item.retiredAt))}</small></div><button data-action="restore-skill" data-id="${esc(item.id)}">Restore skill</button></div>`,
        )
        .join("")
    : `<div class="empty"><h2>No retired skills</h2><p>Retired personal skills can be restored here.</p></div>`;
}

function detailSelector() {
  return state.section === "personal" ? "#skill-detail" : "#detail";
}

const closeSkillButton = () => `<button type="button" class="icon-button ghost close-file" data-action="back" aria-label="Close skill" title="Close skill">${icon("close")}</button>`;

function renderDetail() {
  const personal = state.section === "personal";
  if ((!personal || !state.selected) && skillDialog.open) {
    skillDialog.close();
    $("#skill-detail").replaceChildren();
  }
  if (personal && !state.selected) return;
  const target = $(detailSelector());
  if (!target) return;
  const savedFocus = rememberFocus();
  syncEditingLayout();
  if (state.loading) {
    target.innerHTML = `${personal ? `<div class="skill-dialog-title detail-title-row"><h2 id="detail-title" tabindex="-1">Loading skill…</h2>${closeSkillButton()}</div>` : ""}<div class="tab-panel" aria-label="Loading file"><div class="skeleton short"></div><div class="skeleton"></div><div class="skeleton tall"></div></div>`;
    if (personal && !skillDialog.open) {
      skillDialog.showModal();
      focusElement($("#detail-title"));
    }
    return;
  }
  if (!state.detail) {
    target.innerHTML = `<div class="empty"><h2>Select ${state.section === "instructions" ? "an instruction file" : state.section === "projects" && state.view === "tree" ? "a file" : "a skill"}</h2><p>Read it here, then edit when you need to.</p></div>`;
    return;
  }
  const item = state.detail.item;
  const isSkill = skillItem(item);
  const registration = item.library?.status === "pending";
  const adoption = item.library?.adoptable;
  const primaryAction = item.writable ? ["edit", "Edit file"] :
    registration ? ["skill-connections", "Review registration"] :
    adoption ? ["skill-connections", "Review adoption"] :
    isSkill ? ["copy", "Create personal copy"] : null;
  const auxiliary = ["history", "similar"].includes(state.tab);
  const tabs = [
    ["content", "Content"],
    ["files", "Files"],
    ["details", "Details"],
    ...(!isSkill ? [["map", "Scope map"]] : []),
  ];
  const title = `<div class="detail-title-row${personal ? " skill-dialog-title" : ""}"><h2 id="detail-title" tabindex="-1">${esc(item.name)}</h2>${isSkill && !state.editing ? `<button class="icon-button ghost" data-action="favorite" aria-label="${item.favorite ? "Remove from favorites" : "Add to favorites"}" aria-pressed="${!!item.favorite}" title="${item.favorite ? "Remove from favorites" : "Add to favorites"}">${item.favorite ? "★" : "☆"}</button>` : ""}${personal ? closeSkillButton() : !state.editing ? `<button class="icon-button ghost close-file" data-action="back" aria-label="Close file" title="Close file">${icon("close")}</button>` : ""}</div>`;
  target.innerHTML = `${personal ? title : ""}<div class="detail-top">
    ${!personal && !state.editing ? `<button class="mobile-back ghost" data-action="back">${icon("back")}Back to list</button>` : ""}
    ${personal ? "" : title}
    <div class="detail-source">${esc(itemSource(item) || scopeName(item.scope))}${item.appProvided ? " · App-provided" : ""}${registration ? " · Pending registration" : !item.writable ? " · Read-only" : ""}</div>
    ${isSkill && item.description && !state.editing ? `<p class="detail-description">${esc(item.description.length > 220 ? `${item.description.slice(0, 220)}…` : item.description)}</p>${item.description.length > 220 ? `<details class="description-disclosure"><summary>Full description</summary><p>${esc(item.description)}</p></details>` : ""}` : ""}
    ${!state.editing ? `<div class="detail-actions">${primaryAction ? `<button class="primary" data-action="${primaryAction[0]}">${primaryAction[1]}</button>` : ""}${item.library?.status === "registered" ? '<button data-action="skill-connections">Manage clients</button>' : ""}<details class="more-actions"><summary>More actions</summary><div class="more-action-items"><button data-action="history">View history</button>${isSkill ? '<button data-action="similar">Find similar skills</button>' : ""}${isSkill && (item.writable || adoption) ? '<button data-action="copy">Create personal copy</button>' : ""}${item.scope === "personal" && item.writable ? '<button class="danger" data-action="retire">Retire skill</button>' : ""}</div></details></div>` : ""}
    </div>
    ${!state.editing && !auxiliary ? `<div class="tabs" role="tablist" aria-label="File information">${tabs.map(([key, label]) => `<button id="tab-${key}" class="tab ${state.tab === key ? "active" : ""}" data-action="tab" data-tab="${key}" role="tab" tabindex="${state.tab === key ? "0" : "-1"}" aria-selected="${state.tab === key}" aria-controls="tab-panel">${label}</button>`).join("")}</div>` : ""}
    <div class="tab-panel" id="tab-panel" ${!state.editing && !auxiliary ? `role="tabpanel" aria-labelledby="tab-${state.tab}" tabindex="0"` : 'role="region" aria-labelledby="detail-title"'}></div>`;
  renderTab();
  restoreFocus(savedFocus);
}

function fileLocations(item) {
  return `<section class="file-locations">${!skillItem(item) ? `<dl class="instruction-properties"><div><dt>Scope</dt><dd>${esc(scopeName(item.scope))}</dd></div><div><dt>Client</dt><dd>${esc(item.client || "Depends on configuration")}</dd></div></dl>` : ""}<h3>Original file</h3><p class="source-path mono">${esc(shortPath(item.path))}</p><h3 class="section-label">Discovered locations</h3><ul class="locations">${(item.locations?.length ? item.locations : [item.path]).map((path) => `<li>${esc(shortPath(path))}</li>`).join("")}</ul>${(item.locations || []).length > 1 ? '<p class="field-help">These links share one original. An edit affects every link.</p>' : ""}${item.copiedFrom ? `<h3 class="section-label">Copy source</h3><p><strong>${esc(item.copiedFrom.name)}</strong> · ${esc(copiedSource(item.copiedFrom))}</p><p class="source-path mono">${esc(shortPath(item.copiedFrom.path))}</p><p class="field-help">Copied on ${esc(date(item.copiedFrom.copiedAt))}. This is an independent copy.</p>` : ""}</section>`;
}

function skillConnections(item) {
  if (!item.library) return "";
  const copy = {
    native: ["Client or shared original", "Review adoption"],
    pending: ["Pending library registration", "Review registration"],
    registered: ["Personal library", "Manage clients"],
  };
  const [label, action] = copy[item.library.status] || [];
  if (!label) return "";
  return `<section class="file-locations"><h3>Connections</h3><p class="field-help">${label}</p>${item.library.status === "pending" || item.library.adoptable ? `<div><button data-action="skill-connections">${action}</button></div>` : ""}</section>`;
}

function renderTab() {
  const target = $("#tab-panel");
  if (!target || !state.detail) return;
  const item = state.detail.item;
  if (state.tab === "content") {
    if (!state.loaded) {
      target.innerHTML =
        '<div class="notice">Select a text file from the Files tab.</div>';
      return;
    }
    if (state.editing) {
      target.innerHTML = `<div class="editor-toolbar"><div><span class="mono">${esc(state.file)}</span><span class="edit-status ${dirty() ? "dirty" : ""}" id="edit-status">${dirty() ? "Unsaved changes" : "No changes"}</span></div><div class="editor-toolbar-actions"><button data-action="preview-draft">Preview</button><button data-action="cancel-edit">Cancel</button><button class="primary" data-action="review" ${dirty() ? "" : "disabled"}>Review changes</button></div></div><label class="sr-only" for="editor">Content of ${esc(state.file)}</label><textarea class="editor" id="editor" spellcheck="false" autocapitalize="off" autocomplete="off">${esc(state.draft)}</textarea>`;
    } else {
      target.innerHTML = `${state.file !== "SKILL.md" ? `<div class="editor-toolbar"><span class="mono">${esc(state.file)}</span></div>` : ""}<article class="markdown">${/\.md$/i.test(state.file) ? markdown(state.loaded.content) : `<pre><code>${esc(state.loaded.content)}</code></pre>`}</article>`;
    }
  } else if (state.tab === "files") {
    target.innerHTML = `<p class="field-help files-help">Scripts are shown as text, never executed.</p><div class="file-list">${state.detail.files.map((file) => `<button class="file-button ${state.file === file.path ? "current" : ""}" data-action="file" data-file="${esc(file.path)}"><span>${esc(file.path)}</span><small>${file.size < 1024 ? `${file.size} B` : `${(file.size / 1024).toFixed(1)} KB`}</small></button>`).join("")}</div>`;
  } else if (state.tab === "details") {
    target.innerHTML = `${skillConnections(item)}${skillItem(item) ? `<form id="metadata-form" class="detail-form"><label>Category<input name="category" list="categories" value="${esc(item.category || "")}" placeholder="For example, Development"></label><datalist id="categories">${[...new Set(state.data.skills.map((skill) => skill.category).filter(Boolean))].map((category) => `<option value="${esc(category)}">`).join("")}</datalist><label>Tags<input name="tags" value="${esc((item.tags || []).join(", "))}" placeholder="review, code, documentation"><span class="field-help">Separate tags with commas.</span></label><label class="checkbox-label"><input type="checkbox" name="favorite" ${item.favorite ? "checked" : ""}>Keep in favorites</label><p class="field-help">Organization is stored in this app.</p><div><button class="primary" type="submit">Save organization</button></div></form>` : ""}${fileLocations(item)}`;
  } else if (state.tab === "similar") {
    target.innerHTML = `<div class="auxiliary-heading"><button class="ghost" data-action="back-content">${icon("back")}Back to content</button><h3 id="detail-view-title" tabindex="-1">Similar skills</h3></div><p class="field-help files-help">Local text matches for your review. Files are never merged automatically.</p>${state.detail.similarities?.length ? state.detail.similarities.map((similar) => `<div class="similarity"><button class="ghost" data-action="select-any" data-id="${esc(similar.id)}">${esc(similar.name)}</button><p>${esc(similar.reason)}</p></div>`).join("") : '<div class="empty"><h3>No close matches found</h3><p>Text matching may miss skills with the same purpose.</p></div>'}`;
  } else if (state.tab === "history") {
    target.innerHTML = `<div class="auxiliary-heading"><button class="ghost" data-action="back-content">${icon("back")}Back to content</button><h3 id="detail-view-title" tabindex="-1">History</h3></div><p class="field-help files-help">${esc(state.file)} · Versions saved by this app.</p>${state.history.length ? state.history.map((revision) => `<div class="history-row"><div><p>${esc(date(revision.createdAt))}</p><small>${revision.content.length.toLocaleString("en")} ${revision.content.length === 1 ? "character" : "characters"}</small></div><button data-action="revision" data-id="${esc(revision.id)}">Review version</button></div>`).join("") : '<div class="empty"><h3>No saved versions yet</h3><p>Saving an edit preserves the previous version.</p></div>'}`;
  } else if (state.tab === "map") renderMap(target);
}

function renderMap(target) {
  const selected = state.detail.item;
  const project = state.data.projects.find(
    (item) => item.id === (state.projectId || selected.projectId),
  );
  const folder = project
    ? `${project.path.replace(/\/$/, "")}/${state.mapDirectory}`.replace(
        /\/$/,
        "",
      )
    : "";
  const imports =
    selected.imports || state.loaded?.content.match(/^\s*@[^\s]+/gm) || [];
  const items = state.data.instructions
    .filter(
      (item) =>
        item.scope === "global" || (project && inProject(item, project.id)),
    )
    .filter(
      (item) =>
        !state.mapDirectory ||
        item.scope === "global" ||
        (item.locations || [item.path]).some((location) => {
          const parent = location
            .replace(/\/[^/]+$/, "")
            .replace(/\/\.claude$/, "");
          return folder === parent || folder.startsWith(`${parent}/`);
        }),
    )
    .sort((a, b) =>
      a.scope === "global" && b.scope !== "global"
        ? -1
        : b.scope === "global" && a.scope !== "global"
          ? 1
          : a.path.split("/").length - b.path.split("/").length ||
            a.path.localeCompare(b.path),
    );
  target.innerHTML = `<p class="scope-status">Discovered scope. Session loading is not verified.</p><h3>${project ? esc(project.name) : "Global instructions"}</h3><p class="field-help">${project ? "From global defaults to project folders." : "Select a project to see its files alongside global instructions."}</p><div class="instruction-map section-label">${project ? `<label>Working directory<input id="map-directory" value="${esc(state.mapDirectory)}" placeholder="Leave blank to see the whole project"></label><div><button data-action="map-filter">View folder scope</button></div><p class="field-help">Choose a folder to see its ancestor instructions.</p>` : ""}${items.map((item) => `<div class="instruction-node ${item.scope === "project" ? "nested" : ""}"><strong>${esc(scopeName(item.scope))} · ${esc(item.client || "Client depends on configuration")}</strong><p>${esc(shortPath(item.path))}</p><button data-action="select" data-id="${esc(item.id)}">${esc(item.name)}</button></div>`).join("")}</div><details class="scope-help"><summary>How scope works</summary><p>Loading depends on the client, version, configuration, and working directory.</p><p>Codex uses global instructions and instructions along the project path. Claude has its own rules for CLAUDE.md, AGENTS.md, and imports. A file in a nested folder does not necessarily apply to every folder.</p></details>${
    imports.length
      ? `<h3>Declared imports</h3><ul class="locations">${imports.map((value) => `<li>${esc(value.trim())}</li>`).join("")}</ul><p class="field-help">References found in the text; loading is not verified.</p>`
      : ""
  }`;
}

async function refresh({ preserve = true } = {}) {
  state.data = await api("overview");
  if (!preserve) resetDetail();
  if (
    state.selected &&
    ![...state.data.skills, ...state.data.instructions].some(
      (item) => item.id === state.selected,
    )
  )
    resetDetail();
  render();
}

function resetDetail() {
  state.request++;
  Object.assign(state, {
    selected: null,
    detail: null,
    loaded: null,
    file: "",
    draft: "",
    editing: false,
    tab: "content",
    loading: false,
  });
}

function closeDetail() {
  if (!canLeave()) return;
  const id = state.selected || state.lastSelected;
  resetDetail();
  render();
  if (!focusRow(id)) focusElement($("#search") || $("#section-title"));
  if (window.matchMedia("(max-width: 900px)").matches)
    window.scrollTo({ top: state.listWindowScroll, behavior: "instant" });
}

async function selectItem(id, any = false) {
  if (!canLeave()) return;
  rememberList();
  if (!state.selected) state.listWindowScroll = window.scrollY;
  state.lastSelected = id;
  if (any) {
    const item = [...state.data.skills, ...state.data.instructions].find(
      (entry) => entry.id === id,
    );
    if (item) {
      state.section = !skillItem(item)
        ? "instructions"
        : item.scope === "personal"
          ? "personal"
          : item.scope === "project"
            ? "projects"
            : "plugins";
      state.filter = "all";
      state.query = "";
      state.source = "";
      state.category = "";
      state.tag = "";
      state.projectId = item.projectId || "";
    }
  }
  resetDetail();
  state.selected = id;
  state.loading = true;
  const request = ++state.request;
  render();
  try {
    const detail = await api(`detail?id=${encodeURIComponent(id)}`);
    if (request !== state.request) return;
    state.detail = detail;
    const file =
      detail.files.find((item) => item.path === "SKILL.md") ||
      detail.files.find((item) => item.path === detail.item.name) ||
      detail.files[0];
    if (file) {
      const loaded = await api(
        `file?id=${encodeURIComponent(id)}&file=${encodeURIComponent(file.path)}`,
      );
      if (request !== state.request) return;
      state.file = file.path;
      state.loaded = loaded;
      state.draft = loaded.content;
    }
    state.loading = false;
    render();
    if (!skillDialog.open) transitionRegion(detailSelector());
    $("#announcer").textContent = `Opened ${detail.item.name}`;
    if (skillDialog.open) focusElement($("#detail-title", skillDialog));
    else if (window.matchMedia("(max-width: 900px)").matches) {
      window.scrollTo({ top: 0, behavior: "instant" });
      focusElement($("#detail-title"));
    } else focusRow(id);
  } catch (error) {
    if (request !== state.request) return;
    if (skillDialog.open) closeDetail();
    else {
      state.loading = false;
      render();
    }
    notify(error.message, true);
  }
}

async function selectFile(file) {
  if (!canLeave()) return;
  const id = state.selected,
    request = ++state.request;
  const loaded = await api(
    `file?id=${encodeURIComponent(id)}&file=${encodeURIComponent(file)}`,
  );
  if (request !== state.request) return;
  state.file = file;
  state.loaded = loaded;
  state.draft = loaded.content;
  state.editing = false;
  state.tab = "content";
  renderDetail();
  $("#announcer").textContent = `Opened ${file}`;
  focusElement($("#detail-title"));
}

function openDialog(
  title,
  body,
  footer = "",
  { wide = false, action = null, context = null } = {},
) {
  if (!dialog.open) dialogInvoker = actionInvoker || rememberFocus();
  dialog.classList.toggle("wide", wide);
  dialog.innerHTML = `<div class="dialog-header"><h2 id="dialog-title" tabindex="-1">${esc(title)}</h2><button class="icon-button ghost" data-dialog="close" aria-label="Close dialog">${icon("close")}</button></div><div class="dialog-body">${body}<div id="dialog-error" class="notice error" hidden role="alert"></div></div>${footer ? `<div class="dialog-footer">${footer}</div>` : ""}`;
  dialogAction = action;
  dialogContext = context;
  if (!dialog.open) dialog.showModal();
  else focusElement($("#dialog-title", dialog));
}

const cancelButton =
  '<button type="button" data-dialog="close">Cancel</button>';
const clientLabels = { codex: "Codex", claude: "Claude Code", kiro: "Kiro" };
const libraryStatus = {
  registered: "Registered",
  pending: "Pending review",
  missing: "Missing",
  owned: "Managed link",
  "owned-stale": "Link needs updating",
  "foreign-matching": "Existing link",
  "legacy-alias": "Existing alias",
  "native-move": "Native original",
  conflict: "Conflict",
  unsafe: "Path unavailable",
};
const linkAction = { create: "Create link", remove: "Remove link", retarget: "Replace link" };
const libraryRootActions = {
  create: {
    title: "Create library",
    activeTitle: "Create another library",
    help: "Choose the folder where the app will store skill folders and the library manifest.",
    review: "Review new library",
  },
  open: {
    title: "Open existing library",
    activeTitle: "Open another library",
    help: "Choose the folder that contains the existing .skill-library.json manifest and skills folder.",
    review: "Review existing library",
  },
  relocate: {
    title: "Relocate library",
    help: "Choose a destination on the same volume. The review will show which skills and links will move.",
    review: "Review relocation",
  },
};

function selectionFields(value = { mode: "all" }) {
  return `<label>Availability<select name="selection-mode"><option value="all" ${value.mode === "all" ? "selected" : ""}>All connected clients</option><option value="explicit" ${value.mode === "explicit" ? "selected" : ""}>Specific clients</option></select></label><fieldset class="client-options" data-client-options ${value.mode === "all" ? "hidden" : ""}><legend>Clients</legend>${Object.entries(clientLabels).map(([id, label]) => `<label class="checkbox-label"><input type="checkbox" name="selection-client" value="${id}" ${value.clients?.includes(id) ? "checked" : ""}>${label}</label>`).join("")}<small>Leave all unchecked to keep this skill in the library only.</small></fieldset>`;
}

function selectedClients(data) {
  return data.get("selection-mode") === "explicit"
    ? { mode: "explicit", clients: data.getAll("selection-client") }
    : { mode: "all" };
}

function libraryRootSettings({ root, error }) {
  const button = (action, primary) => {
    const { title, activeTitle } = libraryRootActions[action];
    return `<button type="button"${primary ? ' class="primary" autofocus' : ""} data-dialog="library-root" data-library-action="${action}">${root && activeTitle ? activeTitle : title}</button>`;
  };
  if (!root) return `<section class="library-settings-section library-root-settings"><h3>Personal library</h3><p class="field-help">Keep your skill folders and client preferences together.</p><div class="library-root-actions">${button("create", true)}${button("open")}</div></section>`;
  return `<section class="library-settings-section library-root-settings"><h3>Active library</h3><p class="source-path mono" id="library-active-path">${esc(root)}</p>${error ? `<p class="notice error">${esc(error)}</p>` : ""}<div class="library-root-actions">${button("open")}</div><div class="library-root-actions library-secondary-actions" role="group" aria-label="Secondary library actions">${button("relocate")}${button("create")}</div></section>`;
}

function showLibraryRootForm(action, root) {
  const { title, activeTitle, help, review } = libraryRootActions[action];
  const label = action === "relocate" ? "Destination folder" : "Library folder path";
  openDialog(root && activeTitle ? activeTitle : title,
    `<form class="library-form library-root-form" id="library-root-form"><p class="field-help">${help}</p><label>${label}<input name="path" placeholder="Enter a folder path" autocomplete="off" autocapitalize="off" spellcheck="false" aria-describedby="library-path-help" required></label><p class="field-help" id="library-path-help">Use an absolute path or start with <code>~/</code>.<br>Example path: <code>~/dotfiles/work/agents</code></p><div class="dialog-form-footer"><button type="button" data-dialog="library-settings-back">Back to Settings</button><button class="primary" type="submit">${review}</button></div></form>`,
    "", { action: "library-root-location", context: { action } });
  focusElement($("#library-root-form input", dialog));
}

const connectionTabs = [
  ["connected", "Connected"],
  ["not-connected", "Not connected"],
];

function connectionProfile(client) {
  const status = client.connected
    ? `<p>${client.automatic ? "Automatic links for new skills" : "Review each new link"}</p>`
    : "";
  const folderNotice = client.safe && !client.detected ? '<p>The client folder is missing.</p>' : "";
  const profileAction = client.safe && !client.connected
    ? `<button type="button" class="primary" data-dialog="client-profile" data-client="${client.id}">Connect ${esc(client.name)}</button>`
    : "";
  const disconnect = client.connected ? `<button data-dialog="disconnect-client" data-client="${client.id}">Disconnect</button>` : "";
  return `<div class="connection-row"><div><strong>${esc(client.name)}</strong>${status}${folderNotice}<p class="mono">${esc(client.path)}</p>${client.error ? `<p class="connection-error-text">${esc(client.error)}</p>` : ""}</div><div class="connection-actions">${profileAction}${disconnect}</div></div>`;
}

function clientConnections(clients) {
  const current = state.connectionsTab;
  const connectedCount = clients.filter(({ connected }) => connected).length;
  const canConnect = clients.some(({ connected, safe }) => !connected && safe);
  const shortcut = canConnect
    ? `<button type="button" class="primary" data-dialog="show-disconnected-clients" ${current === "connected" ? "" : "hidden"}>Connect a client</button>`
    : connectedCount > 0 && connectedCount === clients.length ? '<span class="connection-summary">All clients connected</span>' : "";
  const tabs = connectionTabs.map(([id, label]) =>
    `<button type="button" class="tab ${id === current ? "active" : ""}" id="clients-tab-${id}" role="tab" aria-selected="${id === current}" tabindex="${id === current ? 0 : -1}" aria-controls="clients-panel-${id}" data-dialog="connections-tab" data-group="${id}">${label} (${id === "connected" ? connectedCount : clients.length - connectedCount})</button>`
  ).join("");
  const panels = connectionTabs.map(([id]) => {
    const connected = id === "connected";
    const profiles = clients.filter((client) => client.connected === connected).map(connectionProfile).join("");
    const empty = connected ? "No clients are connected." : "All supported clients are connected.";
    const reviewLinks = connected && profiles ? '<div class="connection-panel-actions"><p class="field-help">To change access for a skill, open the skill and select <strong>Manage clients</strong>.</p><button type="button" class="ghost" data-dialog="reconcile-library">Review pending links</button></div>' : "";
    return `<div role="tabpanel" id="clients-panel-${id}" aria-labelledby="clients-tab-${id}" tabindex="0" ${id === current ? "" : "hidden"}>${profiles || `<p class="field-help">${empty}</p>`}${reviewLinks}</div>`;
  }).join("");
  return `<section class="library-settings-section"><div class="connection-heading"><h3>Client connections</h3>${shortcut}</div><div class="tabs connection-tabs" role="tablist" aria-label="Client connections">${tabs}</div>${panels}</section>`;
}

function selectConnectionsTab(id) {
  state.connectionsTab = id;
  const shortcut = $('[data-dialog="show-disconnected-clients"]', dialog);
  if (shortcut) shortcut.hidden = id !== "connected";
  for (const tab of dialog.querySelectorAll('[data-dialog="connections-tab"]')) {
    const active = tab.dataset.group === id;
    tab.classList.toggle("active", active);
    tab.setAttribute("aria-selected", String(active));
    tab.tabIndex = active ? 0 : -1;
    document.getElementById(tab.getAttribute("aria-controls")).hidden = !active;
    if (active) focusElement(tab);
  }
}

async function showLibrarySettings({ rootAction, client, source } = {}) {
  const settings = await api("library-settings");
  if (source && (!dialog.open || !dialog.contains(source))) return;
  const profile = settings.clients.find((entry) => entry.id === client);
  if (profile) state.connectionsTab = profile.connected ? "connected" : "not-connected";
  state.connectionsTab ??= settings.clients.some((entry) => entry.connected) ? "connected" : "not-connected";
  openDialog("Settings", `${settings.recovery ? `<p class="notice error">${esc(settings.recovery)}</p>` : ""}${libraryRootSettings(settings)}${settings.libraryId ? clientConnections(settings.clients) : ""}`, '<button data-dialog="close">Close</button>', { wide: true, context: { root: settings.root } });
  if (rootAction) {
    const target = $(`[data-library-action="${rootAction}"]`, dialog);
    const disclosure = target?.closest("details");
    if (disclosure) disclosure.open = true;
    focusElement(target);
  } else if (profile) {
    const action = $(`[data-dialog="client-profile"][data-client="${profile.id}"]`, dialog);
    focusElement(action || $(`#clients-tab-${state.connectionsTab}`, dialog));
  }
}

function showClientProfile(client, confirmed = false, importMode = "client") {
  const name = clientLabels[client];
  const imports = `<fieldset class="import-options">
    <legend>Where should ${name} skills be available?</legend>
    <label class="checkbox-label"><input type="radio" name="importMode" value="client" ${importMode === "client" ? "checked" : ""}><span><strong>Only ${name}</strong><small>You can enable other clients for each skill later.</small></span></label>
    <label class="checkbox-label"><input type="radio" name="importMode" value="all" ${importMode === "all" ? "checked" : ""}><span><strong>All connected clients</strong><small>Includes clients you connect later. You can turn off individual clients for each skill.</small></span></label>
    <p class="field-help">In the review, choose which skill folders to move to the library. Each gets a link at its original path. You can also connect without moving any skills.</p>
  </fieldset>`;
  const evidence = client === "claude" ? "" : `<div>
    <label for="client-compatibility">Have you confirmed that ${name} can load linked skills?</label>
    <select id="client-compatibility" name="status" aria-describedby="client-compatibility-help"><option value="trial">No, review each link</option><option value="confirmed"${confirmed ? " selected" : ""}>Yes, enable automatic links</option></select>
    <p class="field-help" id="client-compatibility-help">Automatic linking applies to new skills enabled for this client. You can approve pending links in Settings.</p>
  </div>`;
  openDialog(`Connect ${name}`, `<form class="library-form" id="client-connection-form">${imports}${evidence}<div class="dialog-form-footer"><button type="button" data-dialog="library-settings">Back to Settings</button><button class="primary" type="submit">Review connection</button></div></form>`, "", { action: "client-connection", context: { client } });
}

function skillLinkRows(skill, editable = false) {
  return skill.links.map((link) => {
    const preferred = skill.selection?.mode === "all" || skill.selection?.clients?.includes(link.client);
    const status = link.status === "missing"
      ? (link.desired ? "Link pending" : "No link")
      : link.status === "foreign-matching" ? "Existing link managed outside this app" : libraryStatus[link.status];
    const name = clientLabels[link.client];
    const label = editable
      ? `<label class="checkbox-label"><input type="checkbox" name="selection-client" value="${link.client}" ${preferred ? "checked" : ""}>${name}</label>`
      : `<strong>${name}</strong>`;
    return `<div class="connection-row"><div>${label}
      <p>${link.connected ? "Connected" : "Not connected"} · ${esc(status)}</p><p class="mono">${esc(link.path)}</p>${link.target ? `<p class="mono">→ ${esc(link.target)}</p>` : ""}</div></div>`;
  }).join("");
}

function policyFields(skill) {
  const all = skill.selection.mode === "all";
  return `<label>Availability<select name="selection-mode"><option value="all" ${all ? "selected" : ""}>All connected clients</option><option value="explicit" ${all ? "" : "selected"}>Specific clients</option></select></label>
    <fieldset class="policy-clients"><legend>Enable for these clients</legend>${skillLinkRows(skill, true)}</fieldset>
    <p class="field-help">Checked clients are selected for this skill, including when they connect later. Clear all clients to keep it only in the library. Link status shows the current files on disk. Runtime loading is unverified.</p>`;
}

async function showSkillConnections() {
  const { item } = state.detail;
  const settings = await api("library-settings");
  if (item.id !== state.selected) return;
  const skill = settings.skills.find(({ id }) => id === item.id);
  const action = { native: "adopt", pending: "register", registered: "policy" }[item.library.status];
  if (!action) return;
  if (action === "policy" && !skill?.selection) throw new Error("This skill is no longer registered. Refresh files.");
  const migration = action === "adopt" ? `<p>Review moving this whole skill folder to the active library.</p><p class="source-path mono">${esc(item.path)}</p><label class="checkbox-label"><input type="checkbox" name="migrate-aliases">Review existing client aliases</label>` : "";
  const fields = action === "policy" ? policyFields(skill) : selectionFields(skill?.selection || undefined);
  const locations = action === "register" && skill ? `<div><h3>Link locations</h3><p class="field-help">Runtime loading is unverified.</p>${skillLinkRows(skill)}</div>` : "";
  const title = action === "policy" ? `Manage clients for ${item.name}` : `${item.name} connections`;
  const reviewLabel = { adopt: "Review adoption", register: "Review registration", policy: "Review changes" }[action];
  openDialog(title, `<form class="library-form" id="skill-connection-form">${migration}${fields}${locations}<div class="dialog-form-footer">${cancelButton}${action === "policy" ? '<button type="button" data-dialog="reconcile-skill">Review pending links</button>' : ""}<button class="primary" type="submit">${reviewLabel}</button></div></form>`, "", { action: "skill-connection", context: { action, id: item.id }, wide: true });
}

function reviewRow(row) {
  const adopt = row.operation === "adopt";
  const operation = adopt ? "Move to library" : linkAction[row.operation];
  const label = row.enabled
    ? `<label class="checkbox-label"><input type="checkbox" name="review-row" value="${esc(row.id)}" ${row.checked !== false ? "checked" : ""} ${row.required ? "required" : ""} ${adopt ? "data-adoption" : ""}>${esc(row.label)}${operation ? ` · ${operation}` : ""}</label>`
    : `<strong>${esc(row.label)}${row.status ? ` · ${esc(libraryStatus[row.status] || row.status)}` : ""}</strong>`;
  return `<div class="connection-row review-row"><div>${label}<p class="mono">${esc(row.path || "")}</p>${row.target && row.operation !== "remove" ? `<p class="mono">→ ${esc(row.target)}</p>` : ""}${row.message ? `<p>${esc(row.message)}</p>` : ""}</div></div>`;
}

function adoptionRows(groups, children, trial) {
  if (!groups.length) return "";
  const byGroup = new Map(groups.map((row) => [row.id, []]));
  for (const row of children) byGroup.get(row.group)?.push(row);
  const rows = groups.map((row) => {
    const links = byGroup.get(row.id);
    return `<div class="import-group">${reviewRow(row)}${links.length ? `<fieldset class="import-links" ${row.checked === false ? "disabled" : ""}><legend>Links in other clients</legend>${links.map(reviewRow).join("")}</fieldset>` : ""}</div>`;
  }).join("");
  return `<section class="import-review"><div class="review-heading"><h3>Skills to move to the library</h3><button type="button" data-dialog="clear-adoptions">Select none</button></div><p class="field-help">Each selected folder moves to the path shown. The app creates a link at the original path as part of the move.${trial ? " For this trial connection, select each skill whose replacement link you approve." : ""}</p>${rows}</section>`;
}

function selectionLabel(value) {
  if (value.mode === "all") return "All connected clients, including clients connected later";
  return value.clients.map((id) => clientLabels[id]).join(", ") || "Library only";
}

async function showLibraryReview(input, source) {
  const review = await api("library-review", input);
  if (source && (!dialog.open || !dialog.contains(source))) return;
  if (input.action === "disconnect") {
    const name = clientLabels[input.client];
    const removals = review.rows.filter(({ operation, enabled }) => operation === "remove" && enabled);
    const fields = review.rows.filter(({ required, enabled }) => required && enabled).map(({ id }) =>
      `<input type="hidden" name="review-row" value="${esc(id)}">`).join("");
    const links = removals.length ? `<details class="section-label"><summary>Links to remove (${removals.length})</summary><ul class="locations">${removals.map(({ path }) => `<li class="mono">${esc(path)}</li>`).join("")}</ul></details>` : "<p>There are no managed links to remove.</p>";
    openDialog(`Disconnect ${name}`, `<form id="library-apply-form" class="library-form">${fields}<div><p>The app removes the links it manages for ${name} in the active library.</p><p>Your skills stay in the library. The app keeps links it does not manage.</p></div>${links}<div class="dialog-form-footer">${cancelButton}<button class="primary" type="submit">Disconnect</button></div></form>`, "", { action: "library-apply", context: { review, input } });
    return;
  }
  const titles = { create: "Create library", open: "Open library", relocate: "Relocate library", connect: "Connect client", policy: "Change client selection", adopt: "Adopt personal skill", register: "Register library skill", reconcile: "Review pending links" };
  const connection = input.action === "connect" ? review.rows.find(({ id, required, enabled }) => id === "client" && required && enabled) : null;
  const hiddenStatuses = { connect: ["owned"], policy: ["owned"], reconcile: ["owned", "foreign-matching"] };
  const changes = review.rows.filter((row) => row !== connection &&
    (row.enabled || !hiddenStatuses[input.action]?.includes(row.status)));
  const hasChoices = changes.some(({ enabled }) => enabled);
  const folder = connection ? `<div><input type="hidden" name="review-row" value="${esc(connection.id)}"><strong>${clientLabels[input.client]} skill folder</strong><p class="mono">${esc(connection.path)}</p></div>` : "";
  const groups = changes.filter((row) => row.operation === "adopt");
  const imports = adoptionRows(groups, changes.filter((row) => row.group), input.evidence?.status === "trial");
  const regular = changes.filter((row) => !row.group && row.operation !== "adopt");
  const rows = regular.map(reviewRow).join("");
  const linkHelp = connection && regular.length ? '<h3>Links for existing library skills</h3>' : "";
  const findings = review.inventory.length ? `<details class="section-label"><summary>${connection ? "Other skills and links" : "Existing skills and links"} (${review.inventory.length})</summary><ul class="locations">${review.inventory.map((item) => `<li>${esc(item.name)} · ${item.kind === "native" ? "Native skill" : "Existing link"}<br>${esc(item.path)}${item.message ? `<br>${esc(item.message)}` : ""}</li>`).join("")}</ul></details>` : "";
  const availability = groups.length ? (input.importMode === "all" ? selectionLabel({ mode: "all" }) : `Only ${clientLabels[input.client]}`) : input.selection && selectionLabel(input.selection);
  const scope = availability ? `<p><strong>${groups.length ? "Availability for imported skills" : "New availability"}</strong><br>${esc(availability)}</p>` : "";
  const applyLabel = connection ? "Save connection" : "Apply reviewed changes";
  const empty = !rows && !imports ? `<p class="field-help">${connection ? "There are no skill moves or link changes to select." : "There are no link changes to review."}</p>` : "";
  const back = input.importMode ? '<button type="button" data-dialog="import-options">Back</button>' : cancelButton;
  openDialog(titles[input.action], `<form id="library-apply-form" class="library-form">${folder}${scope}${imports}${linkHelp}${rows}${empty}${findings}<div class="dialog-form-footer">${back}${connection || hasChoices ? `<button class="primary" type="submit" ${connection ? "data-save-connection" : ""}>${applyLabel}</button>` : ""}</div></form>`, "", { action: "library-apply", context: { review, input }, wide: true });
  if (connection) updateConnectionSubmit();
}

async function newSkill(copy = false) {
  if (!canLeave()) return;
  const item = copy ? state.detail.item : null;
  const settings = await api("library-settings");
  if (!settings.libraryId) return showLibrarySettings();
  const available = settings.clients.filter(({ automatic, safe }) => automatic && safe).map(({ name }) => name);
  const targetSelect = `${selectionFields()}<p class="field-help">${available.length ? `Automatic links for ${esc(available.join(", "))}` : "Connect a compatible client in Settings to create links automatically."}</p>`;
  openDialog(
    copy ? "Create a personal copy" : "Create skill",
    `<form id="create-form"><label>Name<input name="name" required pattern="[a-z0-9]+(?:-[a-z0-9]+)*" maxlength="64" placeholder="review-documentation" value="${copy ? esc(`${item.name.replace(/[^a-z0-9-]/gi, "-").toLowerCase()}-personal`) : ""}"><span class="field-help">Use lowercase letters, numbers, and hyphens. This becomes the folder name.</span></label>${targetSelect}${copy ? `<div class="notice">Files will be copied from <strong>${esc(item.name)}</strong>. The copy will have its own content and retain a reference to its source.</div>` : `<label>When to use it<textarea name="description" rows="3" required placeholder="Use when reviewing technical documentation for clarity and accuracy."></textarea></label><label>Instructions<textarea name="body" rows="7" required placeholder="1. Read the full document.&#10;2. Identify its audience and purpose.&#10;3. Suggest specific changes."></textarea></label><button type="button" data-dialog="template">Insert template</button><details class="section-label"><summary>Instructions preview</summary><article class="markdown" id="create-preview">Write instructions to preview their formatting.</article></details><div><h3 class="section-label">Before creating another</h3><p id="create-scan-status" class="field-help">${state.scan.status === "scanning" ? "Discovery is still running. Similar skill suggestions may be incomplete." : ""}</p><div id="create-candidates" class="candidate-list">Enter a name or description to find similar skills.</div></div>`}<div class="dialog-form-footer">${cancelButton}<button class="primary" type="submit">${copy ? "Create copy" : "Create skill"}</button></div></form>`,
    "",
    { action: copy ? "copy" : "create", context: item?.id },
  );
}

function candidates() {
  const form = $("#create-form");
  const target = $("#create-candidates");
  if (!form || !target) return;
  const preview = $("#create-preview");
  if (preview) preview.innerHTML = markdown(form.elements.body.value);
  const text =
    `${form.elements.name.value} ${form.elements.description?.value || ""}`.toLowerCase();
  const terms = [
    ...new Set(text.split(/[^\p{L}\p{N}]+/u).filter((term) => term.length > 3)),
  ];
  const matches = state.data.skills
    .map((item) => ({
      item,
      score: terms.filter((term) =>
        `${item.name} ${item.description}`.toLowerCase().includes(term),
      ).length,
    }))
    .filter((item) => item.score > 0)
    .sort((a, b) => b.score - a.score)
    .slice(0, 5);
  const scanStatus = $("#create-scan-status");
  if (scanStatus)
    scanStatus.textContent =
      state.scan.status === "scanning"
        ? "Discovery is still running. Similar skill suggestions may be incomplete."
        : state.scan.status === "error"
          ? "Discovery could not finish. Similar skill suggestions may be incomplete."
          : "";
  target.innerHTML = terms.length
    ? matches.length
      ? matches
          .map(
            ({ item }) =>
              `<p><strong>${esc(item.name)}</strong> · ${esc((item.description || "").slice(0, 130))}</p>`,
          )
          .join("")
      : "No text matches found. You can continue."
    : "Enter a name or description to find similar skills.";
}

function newInstruction() {
  if (!canLeave()) return;
  openDialog(
    "Create instructions",
    `<form id="instruction-form"><div class="form-grid"><label>Scope<select name="scope" id="instruction-scope"><option value="global">Global</option><option value="project" ${state.projectId ? "selected" : ""}>Project or subfolder</option></select></label><label>Client<select name="client"><option value="codex">Codex · AGENTS.md</option><option value="claude">Claude · CLAUDE.md</option></select></label></div><div id="instruction-project-fields" ${state.projectId ? "" : "hidden"}><label>Project<select name="projectId">${state.data.projects.map((project) => `<option value="${esc(project.id)}" ${state.projectId === project.id ? "selected" : ""}>${esc(project.name)}</option>`).join("")}</select></label><label class="section-label">Subfolder<input name="directory" placeholder="Leave blank for the project root"><span class="field-help">Path relative to the project, such as src/frontend.</span></label></div><label>Instructions<textarea name="content" rows="10" required placeholder="# Working agreements&#10;&#10;- Write clearly.&#10;- Verify changes before completing the task."></textarea></label><div class="notice">If the file already exists, open it from the list to edit it. Creating a file never overwrites an existing one.</div><div class="dialog-form-footer">${cancelButton}<button class="primary" type="submit">Create file</button></div></form>`,
    "",
    { action: "instruction" },
  );
}

function reviewChanges() {
  if (!dirty()) return;
  openDialog(
    "Review changes",
    `<p class="mono">${esc(shortPath(state.loaded.path))}</p>${(state.detail.item.locations || []).length > 1 ? `<div class="notice warning">This original is shared across ${state.detail.item.locations.length} locations. All of them will reflect this change.</div>` : ""}${diff(state.loaded.content, state.draft)}`,
    `${cancelButton}<button class="primary" data-dialog="save">Save changes</button>`,
    { wide: true },
  );
}

async function saveChanges() {
  try {
    const result = await api("save", {
      id: state.selected,
      file: state.file,
      content: state.draft,
      version: state.loaded.version,
    });
    state.loaded = result;
    state.draft = result.content;
    state.editing = false;
    state.tab = "content";
    dialog.close();
    const id = state.selected,
      file = state.file;
    await refresh();
    state.detail = await api(`detail?id=${encodeURIComponent(id)}`);
    state.file = file;
    renderDetail();
    notify("Changes saved. The previous version is available in history.");
  } catch (error) {
    if (error.status === 409 && error.current) {
      openDialog(
        "The file changed outside the app",
        `<div class="notice warning">Your draft is intact. Review the current version before continuing.</div><p>Compare the current file with your draft:</p>${diff(error.current.content, state.draft)}`,
        `<button data-dialog="close">Back to draft</button><button class="primary" data-dialog="conflict-base">Use current version as base and review</button>`,
        { wide: true, context: error.current },
      );
    } else throw error;
  }
}

async function loadHistory() {
  if (metadataDirty() && !canLeave()) return;
  const selected = state.selected,
    file = state.file;
  const result = (
    await api(
      `history?id=${encodeURIComponent(state.selected)}&file=${encodeURIComponent(state.file)}`,
    )
  ).revisions;
  if (selected !== state.selected || file !== state.file) return;
  state.history = result;
  state.tab = "history";
  renderDetail();
  focusElement($("#detail-view-title"));
}

function reviewRevision(id) {
  const revision = state.history.find((item) => item.id === id);
  if (!revision) return;
  openDialog(
    "Review previous version",
    `<p>Version from ${esc(date(revision.createdAt))}. Loading it does not save changes yet.</p>${diff(state.loaded.content, revision.content)}`,
    `${cancelButton}<button class="primary" data-dialog="load-revision">Load into editor</button>`,
    { wide: true, context: revision },
  );
}

function retire() {
  if (!canLeave()) return;
  const item = state.detail.item;
  openDialog(
    `Retire ${item.name}`,
    `<p>Its files will be kept outside discovery locations. You can restore it from Retired.</p><h3>Affected locations</h3><ul class="locations">${(item.locations?.length ? item.locations : [item.path]).map((path) => `<li>${esc(shortPath(path))}</li>`).join("")}</ul><div class="notice">A session that has already loaded this skill may retain it until refreshed or restarted.</div>`,
    `${cancelButton}<button class="danger" data-dialog="retire">Retire skill</button>`,
    { context: item.id },
  );
}

async function handleAction(button) {
  const action = button.dataset.action;
  if (action === "library-settings" || action === "skill-connections") {
    if (!canLeave()) return;
    if (action === "library-settings") {
      state.connectionsTab = null;
      await showLibrarySettings();
    } else await showSkillConnections();
    return;
  }
  if (action === "open-project" || action === "project-picker") {
    if (!canLeave()) return;
    const previousProject = state.projectId;
    resetDetail();
    Object.assign(state, {
      projectId: action === "open-project" ? button.dataset.id : "",
      query: "", source: "", category: "", tag: "", mapDirectory: "",
      filtersOpen: false, expandAll: false, collapseAll: false, listScroll: 0,
    });
    state.expanded.clear();
    state.collapsed.clear();
    if (action === "open-project") state.expanded.add(`project:${state.projectId}`);
    render();
    if (action === "project-picker")
      focusElement([...document.querySelectorAll('[data-action="open-project"]')].find((item) => item.dataset.id === previousProject));
    else focusElement($("#section-title"));
    transitionRegion("#project-picker, .content-split");
    return;
  }
  if (action === "plugin-origin") {
    state.pluginOrigin = button.dataset.origin;
    renderFilters();
    renderList();
    transitionRegion("#library-list");
    return;
  }
  if (action === "toggle-filters") {
    state.filtersOpen = !state.filtersOpen;
    const fields = $("#filter-fields");
    fields.hidden = !state.filtersOpen;
    button.setAttribute("aria-expanded", String(state.filtersOpen));
    if (state.filtersOpen) transitionRegion("#filter-fields");
    return;
  }
  if (action === "expand-all" || action === "collapse-all") {
    state.expandAll = action === "expand-all";
    state.collapseAll = action === "collapse-all";
    state.expanded.clear();
    state.collapsed.clear();
    renderList();
    return;
  }
  if (action === "load-plugin") {
    await loadPluginFiles(button.dataset.root, button.dataset.id, true);
    return;
  }
  if (action === "plugin-file") {
    const result = await api(
      `plugin-file?id=${encodeURIComponent(button.dataset.id)}&file=${encodeURIComponent(button.dataset.file)}`,
    );
    openDialog(
      button.dataset.file,
      `<p class="field-help">Plugin file. Read-only.</p><article class="markdown">${/\.md$/i.test(button.dataset.file) ? markdown(result.content) : `<pre><code>${esc(result.content)}</code></pre>`}</article>`,
      '<button data-dialog="close">Close</button>',
      { wide: true },
    );
    return;
  }
  if (action === "view") {
    state.view = button.dataset.view;
    renderFilters();
    renderList();
    transitionRegion("#library-list");
    return;
  }
  if (action === "nav") {
    if (!canLeave()) return;
    resetDetail();
    Object.assign(state, {
      section: button.dataset.section,
      filter: button.dataset.filter || "all",
      source: "",
      category: "",
      tag: "",
      query: "",
      projectId: "",
      mapDirectory: "",
      filtersOpen: false,
      expandAll: false,
      collapseAll: false,
      listScroll: 0,
    });
    render();
    focusElement($("#section-title"));
    transitionRegion(".content-split, #archives, #project-picker");
  } else if (action === "select" || action === "select-any") {
    state.treeKey = button.dataset.treeKey || null;
    await selectItem(button.dataset.id, action === "select-any");
  } else if (action === "back") {
    closeDetail();
  } else if (action === "refresh") {
    await beginDiscovery(true);
    notify("Refreshing files in the background.");
    return;
  } else if (
    action === "clear-filters" ||
    action === "remove-filter" ||
    action === "local-filter"
  ) {
    const savedFocus = rememberFocus();
    if (action === "clear-filters")
      Object.assign(state, { query: "", source: "", category: "", tag: "" });
    else if (action === "remove-filter") state[button.dataset.key] = "";
    else state.filter = button.dataset.filter;
    if ($("#search")) $("#search").value = state.query;
    renderFilters();
    renderList();
    if (action === "local-filter") restoreFocus(savedFocus);
    else focusElement($("#search"));
  } else if (action === "new-skill") await newSkill();
  else if (action === "copy") await newSkill(true);
  else if (action === "new-instruction") newInstruction();
  else if (action === "add-project") {
    if (!canLeave()) return;
    openDialog(
      "Add project",
      `<form id="project-form"><label>Repository folder<input name="path" required placeholder="~/projects/my-project" autocomplete="off"></label><p class="field-help">The app will find skills and instructions in this project. Edits are saved to the original files.</p><div class="dialog-form-footer">${cancelButton}<button class="primary" type="submit">Add project</button></div></form>`,
      "",
      { action: "project" },
    );
  } else if (action === "map-filter") {
    state.mapDirectory = $("#map-directory")
      .value.trim()
      .replace(/^\.\//, "")
      .replace(/\/$/, "");
    if (
      state.mapDirectory.startsWith("/") ||
      state.mapDirectory.split("/").includes("..")
    ) {
      notify("Use a relative folder path within the project.", true);
      return;
    }
    renderTab();
  } else if (action === "tab") {
    if (metadataDirty() && !canLeave()) return;
    state.tab = button.dataset.tab;
    renderDetail();
    focusElement(document.getElementById(`tab-${state.tab}`));
    transitionRegion("#tab-panel");
  } else if (action === "similar") {
    if (metadataDirty() && !canLeave()) return;
    state.tab = "similar";
    renderDetail();
    focusElement($("#detail-view-title"));
  } else if (action === "back-content") {
    state.tab = "content";
    renderDetail();
    focusElement($("#tab-content"));
  } else if (action === "file") await selectFile(button.dataset.file);
  else if (action === "edit") {
    if (metadataDirty() && !canLeave()) return;
    if (!state.loaded) return;
    state.editing = true;
    state.tab = "content";
    renderDetail();
    $("#editor")?.focus();
  } else if (action === "cancel-edit") {
    if (!canLeave()) return;
    state.draft = state.loaded.content;
    state.editing = false;
    renderDetail();
    focusElement($('[data-action="edit"]'));
  } else if (action === "review") reviewChanges();
  else if (action === "preview-draft")
    openDialog(
      "Draft preview",
      `<article class="markdown">${/\.md$/i.test(state.file) ? markdown(state.draft) : `<pre><code>${esc(state.draft)}</code></pre>`}`,
      '<button data-dialog="close">Back to editor</button>',
      { wide: true },
    );
  else if (action === "history") await loadHistory();
  else if (action === "revision") reviewRevision(button.dataset.id);
  else if (action === "retire") retire();
  else if (action === "favorite") {
    if (metadataDirty() && !canLeave()) return;
    const item = state.detail.item;
    await api("metadata", {
      id: item.id,
      category: item.category || "",
      tags: item.tags || [],
      favorite: !item.favorite,
    });
    item.favorite = !item.favorite;
    await refresh();
    renderDetail();
    notify(item.favorite ? "Added to favorites." : "Removed from favorites.");
  } else if (action === "restore-skill") {
    const archive = state.data.archives.find(
      (item) => item.id === button.dataset.id,
    );
    openDialog(
      "Restore skill",
      `<p>Restoring <strong>${esc(archive.name)}</strong> to its original locations.</p><p class="mono">${esc(shortPath(archive.originalPath))}</p><p class="field-help">If a location is already occupied, the operation will stop to preserve both files.</p>`,
      `${cancelButton}<button class="primary" data-dialog="restore-skill">Restore skill</button>`,
      { context: archive.id },
    );
  }
}

document.addEventListener("click", async (event) => {
  const button = event.target.closest("[data-action]");
  if (!button || dialog.contains(button)) return;
  if (button.disabled) return;
  const savedFocus = rememberFocus(button);
  actionInvoker = savedFocus;
  button.disabled = true;
  try {
    await handleAction(button);
  } catch (error) {
    notify(error.message, true);
  } finally {
    button.disabled = false;
    actionInvoker = null;
    if (!dialog.open && document.activeElement === document.body)
      restoreFocus(savedFocus);
  }
});

document.addEventListener("input", (event) => {
  if (event.target.id === "search") {
    state.query = event.target.value;
    renderActiveFilters();
    renderList();
    if (state.section === "personal") {
      state.listScroll = 0;
      restoreList();
    }
  }
  if (event.target.id === "editor") {
    state.draft = event.target.value;
    const status = $("#edit-status");
    if (status) {
      status.textContent = `${dirty() ? "Unsaved changes" : "No changes"}`;
      status.classList.toggle("dirty", !!dirty());
    }
    const review = $('[data-action="review"]');
    if (review) review.disabled = !dirty();
  }
  if (event.target.closest("#create-form")) candidates();
});

document.addEventListener("change", async (event) => {
  if (event.target.id === "section-select") {
    const targetSection = event.target.value;
    if (!canLeave()) {
      event.target.value = state.section;
      return;
    }
    resetDetail();
    Object.assign(state, {
      section: targetSection,
      filter: "all",
      source: "",
      category: "",
      tag: "",
      query: "",
      projectId: "",
      mapDirectory: "",
      filtersOpen: false,
      expandAll: false,
      collapseAll: false,
      listScroll: 0,
    });
    render();
    focusElement($("#section-select"));
    transitionRegion(".content-split, #archives, #project-picker");
    return;
  }
  const map = {
    "source-filter": "source",
    "category-filter": "category",
    "tag-filter": "tag",
    "project-filter": "projectId",
  };
  if (map[event.target.id]) {
    const savedFocus = rememberFocus();
    state[map[event.target.id]] = event.target.value;
    if (event.target.id === "project-filter") state.mapDirectory = "";
    renderFilters();
    renderList();
    if (state.tab === "map") renderTab();
    restoreFocus(savedFocus);
  }
  if (event.target.id === "instruction-scope")
    $("#instruction-project-fields").hidden = event.target.value !== "project";
});

document.addEventListener("submit", async (event) => {
  if (event.target.id !== "metadata-form") return;
  event.preventDefault();
  const form = event.target,
    button = $('[type="submit"]', form);
  button.disabled = true;
  try {
    const payload = {
      id: state.selected,
      category: form.elements.category.value.trim(),
      tags: [
        ...new Set(
          form.elements.tags.value
            .split(",")
            .map((tag) => tag.trim())
            .filter(Boolean),
        ),
      ],
      favorite: form.elements.favorite.checked,
    };
    await api("metadata", payload);
    Object.assign(state.detail.item, payload);
    await refresh();
    notify("Organization saved.");
  } catch (error) {
    notify(error.message, true);
  } finally {
    button.disabled = false;
  }
});

dialog.addEventListener("submit", async (event) => {
  event.preventDefault();
  const form = event.target,
    button = $('[type="submit"]', form);
  if (!button || button.disabled) return;
  button.disabled = true;
  const data = new FormData(form);
  const payload = Object.fromEntries(data);
  const reviewingLocation = dialogAction === "library-root-location";
  try {
    let result;
    if (reviewingLocation) {
      await showLibraryReview({ action: dialogContext.action, path: payload.path }, form);
      return;
    }
    if (dialogAction === "client-connection") {
      await showLibraryReview({
        action: "connect", client: dialogContext.client,
        ...(payload.importMode ? { importMode: payload.importMode } : {}),
        ...(payload.status ? { evidence: { status: payload.status } } : {}),
      }, form);
      return;
    }
    if (dialogAction === "skill-connection") {
      await showLibraryReview({
        ...dialogContext, selection: selectedClients(data), migrateAliases: data.has("migrate-aliases"),
      }, form);
      return;
    }
    if (dialogAction === "library-apply") {
      const { review, input } = dialogContext;
      result = await api("library-apply", { token: review.token, rows: data.getAll("review-row") });
      dialog.close();
      if (["open", "create", "relocate"].includes(input.action)) resetDetail();
      await refresh({ preserve: !["open", "create", "relocate"].includes(input.action) });
      if (input.id && state.selected) await selectItem(input.id);
      else if (input.importMode && state.selected && data.getAll("review-row").includes(`adopt:${state.selected}`))
        await selectItem(state.selected);
      notify(result.pending.length ? "Changes applied. Some link paths changed and remain pending." : "Reviewed changes applied.");
      if (!input.id) await showLibrarySettings({ client: input.client });
      return;
    }
    delete payload["selection-mode"];
    delete payload["selection-client"];
    if (dialogAction === "create") result = await api("create-skill", { ...payload, selection: selectedClients(data) });
    else if (dialogAction === "copy")
      result = await api("copy-skill", { ...payload, id: dialogContext, selection: selectedClients(data) });
    else if (dialogAction === "project")
      result = await api("projects", payload);
    else if (dialogAction === "instruction")
      result = await api("create-instruction", payload);
    else return;
    const action = dialogAction;
    dialog.close();
    if (action === "project") {
      resetDetail();
      state.section = "projects";
      state.projectId = result.id;
      state.expanded.add(`project:${result.id}`);
      state.collapsed.delete(`project:${result.id}`);
      state.collapseAll = false;
      render();
      await beginDiscovery(true);
      notify("Project added. Discovering its files in the background.");
    } else {
      resetDetail();
      state.section = action === "instruction" ? "instructions" : "personal";
      state.filter = "all";
      state.query = "";
      state.source = "";
      state.category = "";
      state.tag = "";
      state.projectId = "";
      await refresh();
      await selectItem(result.id);
      notify(
        action === "instruction"
          ? "Instruction file created."
          : action === "copy"
            ? "Personal copy created."
            : "Skill created.",
      );
    }
  } catch (error) {
    if (!dialog.open || !dialog.contains(form)) {
      if (!dialog.open && !reviewingLocation && !["client-connection", "skill-connection"].includes(dialogAction)) notify(error.message, true);
      return;
    }
    const target = $("#dialog-error");
    target.textContent = error.message;
    target.hidden = false;
  } finally {
    button.disabled = false;
  }
});

dialog.addEventListener("click", async (event) => {
  const button = event.target.closest("[data-dialog]");
  if (!button || button.disabled) return;
  const action = button.dataset.dialog;
  if (action === "close") {
    dialog.close();
    return;
  }
  if (action === "connections-tab") {
    selectConnectionsTab(button.dataset.group);
    return;
  }
  if (action === "show-disconnected-clients") {
    selectConnectionsTab("not-connected");
    return;
  }
  if (action === "clear-adoptions") {
    for (const input of dialog.querySelectorAll("[data-adoption]")) {
      input.checked = false;
      updateImportLinks(input);
    }
    updateConnectionSubmit();
    return;
  }
  button.disabled = true;
  try {
    if (action === "library-settings") await showLibrarySettings({ client: dialogContext?.client, source: button });
    else if (action === "library-settings-back") await showLibrarySettings({ rootAction: dialogContext.action, source: button });
    else if (action === "import-options") {
      const { input } = dialogContext;
      showClientProfile(input.client, input.evidence?.status === "confirmed", input.importMode);
    } else if (action === "library-root") showLibraryRootForm(button.dataset.libraryAction, dialogContext.root);
    else if (action === "client-profile") showClientProfile(button.dataset.client);
    else if (action === "disconnect-client")
      await showLibraryReview({ action: "disconnect", client: button.dataset.client }, button);
    else if (action === "reconcile-library" || action === "reconcile-skill")
      await showLibraryReview({ action: "reconcile", ...(action === "reconcile-skill" ? { id: state.selected } : {}) }, button);
    else if (action === "template") {
      const field = $("#create-form").elements.body;
      if (
        !field.value.trim() ||
        window.confirm("Replace these instructions with the template?")
      ) {
        field.value =
          "# Goal\n\nDescribe the result this skill should produce.\n\n## Input\n\nList the information it needs.\n\n## Steps\n\n1. Review the input.\n2. Complete the task.\n3. Verify the result.\n\n## Expected output\n\nDescribe the delivery format and quality criteria.";
        candidates();
      }
    } else if (action === "save") await saveChanges();
    else if (action === "conflict-base") {
      state.loaded = dialogContext;
      dialog.close();
      renderDetail();
      reviewChanges();
    } else if (action === "load-revision") {
      if (!canLeave()) return;
      state.draft = dialogContext.content;
      state.editing = true;
      state.tab = "content";
      dialog.close();
      renderDetail();
      notify("Version loaded. Review the changes before saving.");
    } else if (action === "retire") {
      await api("retire", { id: dialogContext });
      dialog.close();
      resetDetail();
      await refresh();
      notify("Skill retired. You can restore it from Retired.");
    } else if (action === "restore-skill") {
      const result = await api("restore-skill", { archiveId: dialogContext });
      dialog.close();
      resetDetail();
      state.section = "personal";
      state.filter = "all";
      await refresh();
      await selectItem(result.id);
      notify("Skill restored.");
    }
  } catch (error) {
    if (!dialog.open || !dialog.contains(button)) {
      if (!dialog.open && ["restore-skill", "retire", "save"].includes(action)) notify(error.message, true);
      return;
    }
    const target = $("#dialog-error");
    target.textContent = error.message;
    target.hidden = false;
  } finally {
    button.disabled = false;
  }
});

function updateConnectionSubmit() {
  const button = $("[data-save-connection]", dialog);
  if (!button) return;
  const checked = $('input[name="review-row"][type="checkbox"]:enabled:checked', button.form);
  button.textContent = checked ? "Save connection and apply changes" : "Save connection";
}

function updateImportLinks(input) {
  const dependent = $("fieldset", input.closest(".import-group"));
  if (dependent) dependent.disabled = !input.checked;
}

dialog.addEventListener("change", (event) => {
  const input = event.target;
  if (input.hasAttribute("data-adoption")) updateImportLinks(input);
  if (input.name === "review-row") updateConnectionSubmit();
  if (!["selection-mode", "selection-client"].includes(input.name)) return;
  const form = input.form;
  if (dialogAction === "skill-connection" && dialogContext.action === "policy") {
    const mode = form.elements["selection-mode"];
    if (input === mode && mode.value === "all") {
      for (const client of form.querySelectorAll('[name="selection-client"]')) client.checked = true;
    } else if (input.name === "selection-client") {
      mode.value = "explicit";
    }
    $('[data-dialog="reconcile-skill"]', form).disabled = true;
  } else if (input.name === "selection-mode") {
    $("[data-client-options]", form).hidden = input.value !== "explicit";
  }
});

document.addEventListener("keydown", (event) => {
  if (
    event.key === "/" &&
    !dialog.open && !skillDialog.open &&
    !["INPUT", "TEXTAREA", "SELECT"].includes(document.activeElement?.tagName)
  ) {
    event.preventDefault();
    $("#search")?.focus();
  }
  if ((event.metaKey || event.ctrlKey) && event.key === "s" && state.editing) {
    event.preventDefault();
    if (!dialog.open) reviewChanges();
  }
  if (
    event.target.closest('[role="tablist"]') &&
    ["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)
  ) {
    const tabs = [
      ...event.target
        .closest('[role="tablist"]')
        .querySelectorAll('[role="tab"]'),
    ];
    const index = tabs.indexOf(event.target);
    const next =
      event.key === "Home"
        ? tabs[0]
        : event.key === "End"
          ? tabs.at(-1)
          : tabs[
              (index + (event.key === "ArrowRight" ? 1 : -1) + tabs.length) %
                tabs.length
            ];
    event.preventDefault();
    next.click();
  }
});

dialog.addEventListener("close", () => {
  const savedFocus = dialogInvoker;
  requestAnimationFrame(() => {
    if (!dialog.open) restoreFocus(savedFocus);
  });
});

skillDialog.addEventListener("cancel", (event) => {
  event.preventDefault();
  closeDetail();
});

window.addEventListener("beforeunload", (event) => {
  if (dirty() || metadataDirty()) {
    event.preventDefault();
    event.returnValue = "";
  }
});

let discoveryTimer;
let discoveryIntent = 0;

function renderScanStatus() {
  const target = $("#scan-status");
  if (!target) return;
  const warnings = $("#scan-warnings");
  const warningSignature = JSON.stringify(state.data.warnings || []);
  if (warnings && warnings.dataset.signature !== warningSignature) {
    warnings.dataset.signature = warningSignature;
    warnings.innerHTML = state.data.warnings?.length
      ? `<details class="scan-warnings"><summary>${state.data.warnings.length} scan warning${state.data.warnings.length === 1 ? "" : "s"}</summary><ul>${state.data.warnings.map((warning) => `<li>${esc(warning)}</li>`).join("")}</ul></details>`
      : "";
  }
  target.hidden = !["scanning", "error", "idle"].includes(state.scan.status);
  const statusContent =
    state.scan.status === "error"
      ? `${esc(state.scan.error || "Discovery stopped. Your current files are available.")} <button data-action="refresh">Retry scan</button>`
      : "Discovering files in the background. You can keep browsing.";
  if (target.innerHTML !== statusContent) target.innerHTML = statusContent;
}

function applyCatalog(result) {
  state.scan = result.scan;
  if (!result.unchanged) {
    if (result.scan.status === "scanning") {
      const combine = (key) => [
        ...new Map(
          [...state.data[key], ...result[key]].map((item) => [item.id, item]),
        ).values(),
      ];
      state.data = {
        ...result,
        skills: combine("skills"),
        instructions: combine("instructions"),
      };
    } else state.data = result;
    const savedFocus = rememberFocus();
    rememberList();
    const active = document.activeElement;
    if (!active?.closest("#filters")) renderFilters();
    else state.pendingFilters = true;
    renderList();
    restoreList();
    restoreFocus(savedFocus);
  }
  renderScanStatus();
  if (dialog.open && dialogAction === "create") candidates();
}

async function beginDiscovery(restart = false) {
  const intent = ++discoveryIntent;
  clearTimeout(discoveryTimer);
  if (restart) {
    state.pluginRevision++;
    state.pluginFiles.clear();
  }
  const result = restart
    ? await api("refresh-library", {})
    : await api("catalog");
  if (intent !== discoveryIntent) return;
  applyCatalog(result);
  const poll = async () => {
    if (intent !== discoveryIntent) return;
    try {
      const next = await api(`catalog?revision=${state.scan.revision}`);
      if (intent !== discoveryIntent) return;
      applyCatalog(next);
      if (next.scan.status === "scanning")
        discoveryTimer = setTimeout(poll, 400);
    } catch (error) {
      state.scan = { ...state.scan, status: "error", error: error.message };
      renderScanStatus();
    }
  };
  if (result.scan.status === "scanning") discoveryTimer = setTimeout(poll, 400);
}

document.addEventListener("focusout", (event) => {
  if (!state.pendingFilters || !event.target.closest("#filters")) return;
  setTimeout(() => {
    if (!document.activeElement?.closest("#filters")) {
      state.pendingFilters = false;
      renderFilters();
    }
  }, 0);
});

async function loadPluginFiles(key, id, retry = false) {
  if (!retry && state.pluginFiles.has(key)) return;
  const revision = state.pluginRevision;
  state.pluginFiles.set(key, { pending: true });
  const saved = rememberFocus();
  renderList();
  restoreFocus(saved);
  try {
    const result = await api(`plugin-files?id=${encodeURIComponent(id)}`);
    if (revision !== state.pluginRevision) return;
    state.pluginFiles.set(key, result);
  } catch (error) {
    if (revision !== state.pluginRevision) return;
    state.pluginFiles.set(key, { error: error.message });
  }
  const focus = rememberFocus();
  rememberList();
  renderList();
  restoreList();
  restoreFocus(focus);
}

document.addEventListener(
  "toggle",
  (event) => {
    const folder = event.target;
    if (!folder.isConnected || !folder.matches?.(".hierarchy-folder")) return;
    const key = folder.dataset.folder;
    if (folder.open && folder.dataset.pluginId && !state.pluginFiles.has(key)) {
      state.expanded.add(key);
      loadPluginFiles(key, folder.dataset.pluginId);
      return;
    }
    if (state.query || state.source || state.category || state.tag) return;
    if (folder.open) {
      state.expanded.add(key);
      state.collapsed.delete(key);
    } else {
      state.collapsed.add(key);
      state.expanded.delete(key);
    }
  },
  true,
);

async function start() {
  render();
  try {
    state.token = (await api("session")).token;
    render();
    await beginDiscovery();
  } catch (error) {
    $("#app").innerHTML =
      `<div class="connection-error"><span class="brand-icon" aria-hidden="true">▥</span><h1>Could not open the library</h1><p>${esc(error.message)}</p><button class="primary" id="retry">Try again</button></div>`;
    $("#retry").addEventListener("click", start);
  }
}

start();
