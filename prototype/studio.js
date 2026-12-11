/* Offline workbench presentation. All inputs and outcomes are demo fixtures. */
const studio = {
  profiles: new Map(),
  nextProfile: 1,
  tabs: new Map(),
  schemaMode: new Map(),
  explorer: new Map(),
  currentView: null,
  queryTimer: null,
};

const byId = id => document.getElementById(id);
const studioDialog = byId("workbench-dialog");
const objectMenu = byId("object-menu");
const tabStrip = byId("workspace-tabs");
const targetBar = byId("target-bar");
const isProtected = () => activeEnv.startsWith("Production");
const objectName = () => activeDb === "Redis" ? "Keyspace" : "customers";
const objectKind = () => catalogs[activeDb] ? "table" : activeDb === "MongoDB" ? "collection" : "key";

function identifyDemoProfile(profile, fresh) {
  profile.demoId = !fresh && savedProfile.demoId ? savedProfile.demoId : studio.nextProfile++;
}

function workspaceConnected(profile) {
  cancelDemoQuery();
  studio.profiles.set(profile.demoId, profile);
  studio.currentView = null;
  renderTabs();
  renderTarget();
  renderSavedProfiles(profile.demoId);
  configureExplorer();
}

function renderSavedProfiles(activeId) {
  byId("profile-list").replaceChildren(...[...studio.profiles.values()]
    .filter(entry => entry.demoId !== activeId)
    .map(entry => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "saved-connection";
      button.textContent = entry.profile;
      button.title = entry.engine + " · " + entry.environment;
      button.setAttribute("aria-label", "Open demo connection " + entry.profile + " · " + entry.engine);
      button.addEventListener("click", () => {
        savedProfile = entry;
        activeDb = entry.engine;
        activeEnv = entry.environment;
        activateConnection(entry);
        byId("engine").focus();
      });
      return button;
    }));
}

function disconnectDemo() {
  cancelDemoQuery();
  connected = false;
  pending = null;
  reviewedNative = null;
  preview = [];
  profileKey = "";
  studio.currentView = null;
  byId("connection-tree").hidden = true;
  byId("empty-tree").hidden = studio.profiles.size > 0;
  byId("activeEnvironment").textContent = "Disconnected";
  renderSavedProfiles();
  renderTabs();
  renderTarget();
  showWelcome();
  msg("Demo disconnected. Select a saved profile to reconnect.");
  byId("profile-list").querySelector("button")?.focus();
}

function renderTarget() {
  targetBar.hidden = !connected;
  if (!connected) return;
  targetBar.innerHTML = `<strong>${esc(connectionLabel)}</strong><span>${esc(activeDb)}</span>
    <span class="environment ${isProtected() ? "protected" : ""}">${esc(activeEnv)}</span>`;
}

function tabTitle(name) {
  const names = {
    data: objectName(), sql: editorDialects[activeDb].file,
    structure: catalogs[activeDb] ? (studio.schemaMode.get(profileKey) === "edit" ? "Table structure" : "New table") : activeDb === "MongoDB" ? "New document" : "New key",
    database: activeDb === "SQLite" ? "New database file" : "New database",
    collection: "New collection", seed: "Seed studio",
    convert: "Query converter", relationships: "Relationships",
  };
  return names[name];
}

function beforeWorkspaceView(name) {
  cancelDemoQuery();
  if (name === "seed" && (!catalogs[activeDb] || isProtected())) {
    msg("Seeding is available for local relational demos.");
    return false;
  }
  if (!tabTitle(name)) return false;
  const tabs = studio.tabs.get(profileKey) ?? new Set();
  tabs.add(name);
  studio.tabs.set(profileKey, tabs);
  studio.currentView = name;
  renderTabs();
  syncExplorerView(name);
  return true;
}

function renderTabs() {
  tabStrip.replaceChildren();
  const tabs = studio.tabs.get(profileKey) ?? new Set();
  tabStrip.hidden = tabs.size === 0;
  for (const name of tabs) {
    const tab = document.createElement("div");
    const select = document.createElement("button");
    const close = document.createElement("button");
    tab.className = "workspace-tab";
    select.type = close.type = "button";
    select.innerHTML = workspaceIcon(name === "data" ? "table" : "file") +
      '<span>' + esc(tabTitle(name)) + '</span>';
    select.id = "tab-" + name;
    select.setAttribute("role", "tab");
    select.setAttribute("aria-controls", "view");
    select.setAttribute("aria-selected", String(name === studio.currentView));
    select.tabIndex = name === studio.currentView || (!studio.currentView && name === [...tabs][0]) ? 0 : -1;
    if (name === studio.currentView) select.setAttribute("aria-current", "page");
    select.onclick = () => {
      if (name !== studio.currentView) {
        show(name);
        byId("tab-" + name).focus();
      }
    };
    close.textContent = "×";
    close.setAttribute("aria-label", "Close " + tabTitle(name));
    close.onclick = () => {
      tabs.delete(name);
      if (name === studio.currentView) {
        const next = [...tabs].at(-1);
        if (next) show(next);
        else activateConnection(savedProfile);
      } else renderTabs();
      (tabStrip.querySelector('[aria-current="page"]') ?? byId("browse-data")).focus();
    };
    tab.append(select, close);
    tabStrip.append(tab);
  }
  const activeTab = tabStrip.querySelector('[aria-selected="true"]');
  if (activeTab) {
    activeTab.closest(".workspace-tab").scrollIntoView({ block: "nearest", inline: "nearest" });
    view.setAttribute("aria-labelledby", activeTab.id);
  } else view.removeAttribute("aria-labelledby");
}

tabStrip.setAttribute("role", "tablist");
view.setAttribute("role", "tabpanel");
tabStrip.addEventListener("keydown", event => {
  const tab = event.target.closest("[role='tab']");
  if (!tab || !["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
  const names = [...studio.tabs.get(profileKey)];
  const index = [...tabStrip.querySelectorAll("[role='tab']")].indexOf(tab);
  const next = event.key === "Home" ? 0 : event.key === "End" ? names.length - 1 :
    (index + (event.key === "ArrowRight" ? 1 : names.length - 1)) % names.length;
  event.preventDefault();
  show(names[next]);
  byId("tab-" + names[next]).focus();
});

function cancelDemoQuery() {
  if (studio.queryTimer === null) return false;
  clearTimeout(studio.queryTimer);
  studio.queryTimer = null;
  const status = byId("query-result-status");
  const run = byId("run-demo");
  if (status) status.textContent = "Sample query cancelled.";
  if (run) run.textContent = "Run";
  return true;
}

function queueDemoQuery() {
  if (cancelDemoQuery()) return;
  const editor = byId("query-text");
  const status = byId("query-result-status");
  const run = byId("run-demo");
  const submitted = Object.freeze({
    value: editor.value, start: editor.selectionStart, end: editor.selectionEnd,
  });
  byId("query-grid").hidden = true;
  status.textContent = "Reading sample data…";
  run.textContent = "Stop";
  studio.queryTimer = setTimeout(() => {
    studio.queryTimer = null;
    run.textContent = "Run";
    runQuery(submitted);
  }, 120);
}

function openStudioDialog(title, content, trigger = document.activeElement) {
  studioDialog.innerHTML = `<h2 id="dialog-title">${esc(title)}</h2>${content}`;
  const close = studioDialog.querySelector("[data-close]");
  close.onclick = () => studioDialog.close();
  studioDialog.onclose = () => {
    if (studioDialog.open) return;
    if (trigger?.isConnected) trigger.focus();
    else (connected ? byId("browse-data") : byId("appearance-button")).focus();
  };
  if (!studioDialog.open) studioDialog.showModal();
  close.focus();
}

function reviewDemo(title, details, trigger, confirmation = "", object = objectName()) {
  const target = [connectionLabel, activeDb, activeEnv, object].join(" · ");
  openStudioDialog(title, `
    <p class="dialog-target">${esc(target)}</p>
    <pre>${esc(details)}</pre>
    <p class="dialog-feedback" role="status">This review uses sample data.</p>
    ${confirmation ? `<label>Type <code>${esc(confirmation)}</code> to continue
      <input data-confirm autocomplete="off" maxlength="128"></label>` : ""}
    <div class="dialog-actions"><button type="button" data-close>Cancel</button>
      <button class="${confirmation ? "danger" : "primary"}" type="button" data-finish ${confirmation ? "disabled" : ""}>Finish preview</button></div>`, trigger);
  const finish = studioDialog.querySelector("[data-finish]");
  const input = studioDialog.querySelector("[data-confirm]");
  if (input) input.oninput = () => { finish.disabled = input.value !== confirmation; };
  finish.onclick = () => {
    if (input && input.value !== confirmation) return;
    studioDialog.close();
    msg("Preview complete. The sample object is unchanged.");
  };
}

function editDemoRecord(id, trigger) {
  if (!canReviewDemoWrite()) return;
  const relational = Boolean(catalogs[activeDb]);
  const mongo = activeDb === "MongoDB";
  const record = relational ? rows.find(row => row[0] === id) : nativeRows().get(id);
  if (!record) return msg("Select a sample record first.");
  const values = relational ? { name: record[1], email: record[2] } : mongo ? record : record.value;
  const value = typeof values === "string" ? values : JSON.stringify(values, null, 2);
  const target = [connectionLabel, activeDb, activeEnv].join(" · ");
  const label = relational ? "row" : mongo ? "document" : "key";
  openStudioDialog("Edit " + label, `<p class="dialog-target">${esc(target)} · ${esc(id)}</p>
    <form id="edit-demo-record">
      ${relational ? `<label>Name<input name="name" required maxlength="100" value="${esc(record[1])}"></label>
        <label>Email<input name="email" type="email" required maxlength="254" value="${esc(record[2])}"></label>` :
      `<label>${mongo ? "Document JSON" : esc(record.type) + " value"}<textarea name="value" maxlength="4096" required>${esc(value)}</textarea></label>`}
      <p class="dialog-feedback" role="status"></p>
      <div class="dialog-actions"><button type="button" data-close>Cancel</button><button class="primary">Review edit</button></div>
    </form>`, trigger);
  byId("edit-demo-record").onsubmit = event => {
    event.preventDefault();
    const form = event.currentTarget;
    let next;
    if (relational) next = { name: form.elements.name.value.trim(), email: form.elements.email.value };
    else if (!mongo) next = decodeDemoValue(record.type, form.elements.value.value);
    else {
      try {
        const parsed = JSON.parse(form.elements.value.value);
        if (parsed && typeof parsed === "object" && !Array.isArray(parsed) && !Object.hasOwn(parsed, "_id")) next = parsed;
      } catch {
        // Invalid JSON is handled by the form feedback below.
      }
    }
    if (next === undefined || (relational && !next.name)) {
      form.querySelector(".dialog-feedback").textContent = "Enter a valid typed value and keep the record identity unchanged.";
      return;
    }
    reviewDemo("Review " + label + " edit", `${id}\n\nBefore\n${value}\n\nAfter\n${JSON.stringify(next, null, 2)}`, trigger);
  };
}

function canReviewDemoWrite() {
  if (!isProtected()) return true;
  msg("Blocked: this demo profile is read only.");
  return false;
}

function reviewObjectDelete(trigger) {
  if (!canReviewDemoWrite() || activeDb === "Redis") return;
  reviewDemo("Delete " + objectKind(), "Selected object: " + objectName() + "\nThis operation would remove the object and its contents.", trigger, objectName());
}

function reviewRecordDelete(id, trigger) {
  if (!canReviewDemoWrite()) return;
  const relational = Boolean(catalogs[activeDb]);
  const record = relational ? rows.find(row => row[0] === id) : nativeRows().get(id);
  if (!record) return msg("Select a sample record first.");
  const kind = relational ? "row" : activeDb === "MongoDB" ? "document" : "key";
  reviewDemo("Delete " + kind, "Selected " + kind + ": " + id + "\n\n" + JSON.stringify(record, null, 2), trigger, id);
}

function openObjectMenu(trigger, event, id) {
  closeObjectMenu(false);
  closeMenu(false);
  const record = id !== undefined;
  const actions = [];
  const add = (label, run) => actions.push({ label, run });
  if (record) {
    add("Inspect value", () => {
      const value = catalogs[activeDb] ? rows.find(row => row[0] === id) : nativeRows().get(id);
      openStudioDialog("Sample record", `<p class="dialog-target">${esc(id)}</p><pre>${esc(JSON.stringify(value, null, 2))}</pre><div class="dialog-actions"><button type="button" data-close>Done</button></div>`, trigger);
    });
    if (!isProtected()) {
      add("Edit value…", () => editDemoRecord(id, trigger));
      add("Review deletion…", () => reviewRecordDelete(id, trigger));
    }
  } else {
    add("Browse data", () => show("data"));
    if (catalogs[activeDb]) add("Relationships", () => show("relationships"));
    if (!isProtected()) {
      const relational = Boolean(catalogs[activeDb]);
      add(relational ? "Add row…" : activeDb === "MongoDB" ? "Add document…" : "Add key…", () => relational ? openRow() : show("structure"));
      if (relational) add("Edit table structure…", () => openTableStructure("edit"));
      if (activeDb !== "Redis") add("Review object deletion…", () => reviewObjectDelete(trigger));
    }
  }
  for (const { label, run } of actions) {
    const item = document.createElement("button");
    item.type = "button";
    item.setAttribute("role", "menuitem");
    item.textContent = label;
    item.onclick = () => {
      closeObjectMenu(true);
      run();
      if (!trigger.isConnected && !studioDialog.open) view.querySelector("input, button")?.focus();
    };
    objectMenu.append(item);
  }
  objectMenu.trigger = trigger;
  trigger.setAttribute("aria-expanded", "true");
  objectMenu.hidden = false;
  const bounds = trigger.getBoundingClientRect();
  const x = event?.type === "contextmenu" ? event.clientX : bounds.left;
  const y = event?.type === "contextmenu" ? event.clientY : bounds.bottom;
  objectMenu.style.left = Math.max(0, Math.min(x, innerWidth - objectMenu.offsetWidth - 8)) + "px";
  objectMenu.style.top = Math.max(0, Math.min(y, innerHeight - objectMenu.offsetHeight - 8)) + "px";
  activateMenuItem(objectMenu, objectMenu.firstElementChild, true);
}

function closeObjectMenu(restore) {
  if (objectMenu.hidden) return;
  objectMenu.hidden = true;
  objectMenu.replaceChildren();
  objectMenu.trigger?.setAttribute("aria-expanded", "false");
  if (restore) objectMenu.trigger?.focus();
}

function openTableStructure(mode) {
  if (!canReviewDemoWrite()) return;
  studio.schemaMode.set(profileKey, mode);
  show("structure");
}

const systemAppearance = window.matchMedia("(prefers-color-scheme: dark)");

function syncColorTheme() {
  const mode = document.documentElement.dataset.appearance;
  document.documentElement.dataset.theme = mode === "system"
    ? (systemAppearance.matches ? "dark" : "light") : mode;
}

function setAppearance(mode) {
  document.documentElement.dataset.appearance = mode;
  syncColorTheme();
  byId("appearance-button").textContent = { system: "System", light: "Light", dark: "Dark" }[mode];
  window.webkit?.messageHandlers?.uiAppearance?.postMessage(mode);
}
setAppearance("dark");
systemAppearance.addEventListener("change", syncColorTheme);

const explorerButton = byId("explorer-button");
const narrowWorkspace = window.matchMedia("(max-width: 680px)");
function showExplorer(visible) {
  byId("explorer").hidden = !visible;
  explorerButton.setAttribute("aria-expanded", String(visible));
}
showExplorer(!narrowWorkspace.matches);
explorerButton.onclick = () => showExplorer(explorerButton.getAttribute("aria-expanded") !== "true");

byId("appearance-button").onclick = event => {
  const trigger = event.currentTarget;
  openStudioDialog("Appearance", `<fieldset class="appearance-options"><legend>Color theme</legend>
    ${["system", "light", "dark"].map(mode => `<label><input type="radio" name="appearance" value="${mode}"
      ${mode === (document.documentElement.dataset.appearance) ? "checked" : ""}> ${mode[0].toUpperCase() + mode.slice(1)}</label>`).join("")}
    </fieldset><div class="dialog-actions"><button type="button" data-close>Done</button></div>`, trigger);
  studioDialog.querySelector("fieldset").onchange = change => setAppearance(change.target.value);
};

const workspaceIcons = {
  database: '<ellipse cx="12" cy="5" rx="8" ry="3"/><path d="M4 5v14c0 4 16 4 16 0V5M4 12c0 4 16 4 16 0"/>',
  folder: '<path d="M3 6h7l2 3h9v11H3z"/>',
  tables: '<rect x="3" y="3" width="15" height="15" rx="1"/><path d="M3 8h15M8 8v10M8 21h13V8"/>',
  table: '<rect x="3" y="4" width="18" height="16" rx="1"/><path d="M3 9h18M3 14h18M9 9v11"/>',
  file: '<path d="M6 3h8l4 4v14H6zM13 3v5h5M9 12h6M9 16h6"/>',
  column: '<rect x="7" y="3" width="10" height="18" rx="1"/><path d="M7 9h10"/>',
};

function workspaceIcon(name) {
  return '<svg class="workspace-icon" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">' +
    (workspaceIcons[name] ?? workspaceIcons.file) + '</svg>';
}

const explorer = byId("connection-tree");

function visibleExplorerNodes() {
  return [...explorer.querySelectorAll("[data-tree-node]")].filter(node => !node.closest("[hidden]"));
}

function selectExplorerNode(node, focus = false) {
  for (const item of explorer.querySelectorAll("[data-tree-node]")) {
    const selected = item === node;
    item.setAttribute("aria-selected", String(selected));
    item.tabIndex = selected ? 0 : -1;
  }
  if (focus) node.focus({ preventScroll: true });
  const state = studio.explorer.get(profileKey);
  if (state) state.selected = node.id;
}

function toggleExplorerBranch(id) {
  const node = byId(id);
  const group = byId(node.getAttribute("aria-controls"));
  group.hidden = !group.hidden;
  node.setAttribute("aria-expanded", String(!group.hidden));
  node.closest(".explorer-row").querySelector(".tree-disclosure").textContent = group.hidden ? "›" : "⌄";
  const state = studio.explorer.get(profileKey);
  if (state) state.closed[node.id] = group.hidden;
  selectExplorerNode(node, true);
}

function syncExplorerView(name) {
  byId("query-tree-row").hidden = byId("query-node").hidden;
  const node = name === "data" ? byId("browse-data") : name === "sql" ? byId("query-node") : null;
  if (!node || node.hidden) return;
  for (let group = node.closest("[role='group']"); group; group = group.parentElement.closest("[role='group']")) {
    group.hidden = false;
    const owner = explorer.querySelector('[aria-controls="' + group.id + '"]' + '[data-tree-node]');
    owner.setAttribute("aria-expanded", "true");
    owner.closest(".explorer-row").querySelector(".tree-disclosure").textContent = "⌄";
    const state = studio.explorer.get(profileKey);
    if (state) state.closed[owner.id] = false;
  }
  selectExplorerNode(node);
}

function configureExplorer() {
  let state = studio.explorer.get(profileKey);
  if (!state) {
    state = { selected: "engine", closed: {} };
    studio.explorer.set(profileKey, state);
  }
  const relational = Boolean(catalogs[activeDb]);
  byId("objects-node").textContent = relational ? "Tables" : activeDb === "MongoDB" ? "Collections" : "Keys";
  byId("browse-data").textContent = activeDb === "Redis" ? "demo:greeting" : "customers";
  const columns = relational ? [["id", "integer"], ["name", "text"], ["email", "text"]] :
    activeDb === "MongoDB" ? [["_id", "string"], ["name", "string"], ["email", "string"]] :
    [["type", "String"], ["value", "text"]];
  byId("column-children").innerHTML = columns.map(([name, type], index) =>
    '<div class="explorer-row column-row"><span class="tree-disclosure"></span>' +
    '<span class="tree-icon">' + workspaceIcon("column") + '</span>' +
    '<button type="button" id="column-' + index + '" role="treeitem" data-tree-node="column" aria-level="5" aria-selected="false" tabindex="-1">' +
    '<span>' + name + '</span><small>' + type + '</small></button></div>').join("");
  for (const node of explorer.querySelectorAll("[data-tree-node][aria-controls]")) {
    const closed = Boolean(state.closed[node.id]);
    byId(node.getAttribute("aria-controls")).hidden = closed;
    node.setAttribute("aria-expanded", String(!closed));
    node.closest(".explorer-row").querySelector(".tree-disclosure").textContent = closed ? "›" : "⌄";
  }
  // Columns start collapsed, and retain the user's choice for this profile.
  if (state.closed["browse-data"] === undefined) {
    byId("column-children").hidden = true;
    byId("browse-data").setAttribute("aria-expanded", "false");
    byId("browse-data").closest(".explorer-row").querySelector(".tree-disclosure").textContent = "›";
  }
  byId("query-tree-row").hidden = byId("query-node").hidden;
  const selected = byId(state.selected);
  selectExplorerNode(selected && !selected.closest("[hidden]") ? selected : byId("engine"));
}

explorer.addEventListener("click", event => {
  const node = event.target.closest("[data-tree-node]");
  if (node) selectExplorerNode(node);
});

explorer.addEventListener("keydown", event => {
  const node = event.target.closest("[data-tree-node]");
  if (!node || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const nodes = visibleExplorerNodes();
  const index = nodes.indexOf(node);
  const expanded = node.getAttribute("aria-expanded");
  let next;
  switch (event.key) {
    case "ArrowDown": next = nodes[Math.min(index + 1, nodes.length - 1)]; break;
    case "ArrowUp": next = nodes[Math.max(index - 1, 0)]; break;
    case "Home": next = nodes[0]; break;
    case "End": next = nodes.at(-1); break;
    case "ArrowRight":
      if (expanded === "false") {
        if (node.id === "engine") toggleTree();
        else toggleExplorerBranch(node.id);
      } else if (expanded === "true") next = nodes[index + 1];
      break;
    case "ArrowLeft":
      if (expanded === "true") {
        if (node.id === "engine") toggleTree();
        else toggleExplorerBranch(node.id);
      } else {
        next = nodes.slice(0, index).reverse().find(item => Number(item.getAttribute("aria-level")) < Number(node.getAttribute("aria-level")));
      }
      break;
    default: return;
  }
  event.preventDefault();
  if (next) {
    selectExplorerNode(next, true);
    next.scrollIntoView({ block: "nearest" });
  }
});

for (const glyph of document.querySelectorAll("[data-icon]")) {
  glyph.innerHTML = workspaceIcon(glyph.dataset.icon);
}

// A menu has one active item. Pointer motion transfers both focus and highlight.
function activateMenuItem(menu, item, keyboard = false) {
  for (const button of menu.querySelectorAll("[role='menuitem']")) {
    button.classList.toggle("is-active", button === item);
  }
  menu.dataset.keyboard = String(keyboard);
  item?.focus({ preventScroll: true });
}

function prepareMenu(menu) {
  menu.addEventListener("pointerover", event => {
    const item = event.target.closest("[role='menuitem']");
    if (item && !item.hidden) activateMenuItem(menu, item);
  });
  menu.addEventListener("pointerleave", () => {
    if (menu.dataset.keyboard === "true") return;
    for (const item of menu.querySelectorAll(".is-active")) item.classList.remove("is-active");
  });
  menu.addEventListener("keydown", event => {
    if (event.key === "Escape" || event.key === "Tab") {
      if (menu.id === "connection-menu") closeMenu(true);
      else closeObjectMenu(true);
      if (event.key === "Escape") event.preventDefault();
      return;
    }
    const items = [...menu.querySelectorAll("[role='menuitem']:not([hidden])")];
    const index = items.indexOf(document.activeElement);
    const next = { ArrowDown: (index + 1) % items.length,
      ArrowUp: (index + items.length - 1) % items.length, Home: 0, End: items.length - 1 }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    activateMenuItem(menu, items[next], true);
  });
}
prepareMenu(byId("connection-menu"));
prepareMenu(objectMenu);

const objectButton = byId("object-actions");
objectButton.onclick = () => openObjectMenu(objectButton);

function menuSource(target) {
  if (target.closest(".object-node")) return { trigger: objectButton };
  const row = target.closest("[data-record]");
  if (row) return { trigger: row.querySelector("[data-record-menu]"), id: row.dataset.record };
  return {};
}

document.addEventListener("contextmenu", event => {
  const { trigger, id } = menuSource(event.target);
  if (!trigger) return;
  event.preventDefault();
  openObjectMenu(trigger, event, id);
});

document.addEventListener("click", event => {
  if (!event.target.closest("#object-menu, #object-actions, [data-record-menu]")) closeObjectMenu(false);
});

document.addEventListener("keydown", event => {
  if (objectMenu.hidden) {
    if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) return;
    const { trigger, id } = menuSource(event.target);
    if (!trigger) return;
    event.preventDefault();
    openObjectMenu(trigger, null, id);
    return;
  }
  if (event.key === "Escape" || event.key === "Tab") {
    closeObjectMenu(true);
    if (event.key === "Escape") event.preventDefault();
    return;
  }

});

function reviewTable(trigger) {
  if (!canReviewDemoWrite() || trigger.disabled) return;
  const editing = studio.schemaMode.get(profileKey) === "edit";
  const details = byId("preview-sql").textContent;
  reviewDemo(editing ? "Review table structure" : "Review table creation", details, trigger, "", schemaDraft().name);
}

function openAddRow() {
  const trigger = document.activeElement;
  openStudioDialog("Add row", `<p class="dialog-target">${esc(connectionLabel)} · customers</p>
    <form id="add-demo-row">
      <label>Name<input name="name" maxlength="100" required></label>
      <label>Email<input name="email" type="email" maxlength="254" required></label>
      <p class="dialog-feedback" role="status"></p>
      <div class="dialog-actions"><button type="button" data-close>Cancel</button><button class="primary">Review row</button></div>
    </form>`, trigger);
  byId("add-demo-row").onsubmit = event => {
    event.preventDefault();
    const form = event.currentTarget;
    const name = form.elements.name.value.trim();
    if (!name) {
      form.querySelector(".dialog-feedback").textContent = "Enter a sample name.";
      form.elements.name.focus();
      return;
    }
    const details = JSON.stringify({ name, email: form.elements.email.value }, null, 2);
    reviewDemo("Review new row", details, trigger);
  };
}

function showSeedWorkspace() {
  view.innerHTML = `<section class="seed-workspace">
    <h1>Seed studio</h1>
    <p class="notice">Synthetic data preview. Provider requests and API key entry are disabled.</p>
    <form id="seed-preview-form">
      <div class="bar">
        <label>Provider <select name="provider"><option>Local preview</option><option>OpenAI</option><option>Gemini</option><option>Claude</option></select></label>
        <label>Scope <select name="scope"><option value="single">Single table</option><option value="related">Related tables</option></select></label>
        <label>Rows per table <input name="count" type="number" min="1" max="20" value="3" required></label>
      </div>
      <details><summary>Schema preview</summary><pre data-schema>customers (id, name, email)</pre></details>
      <p id="seed-feedback" role="status"></p>
      <button class="primary">Generate local preview</button>
    </form>
    <section id="seed-results" aria-label="Synthetic sample rows"></section>
  </section>`;
  const form = byId("seed-preview-form");
  const output = byId("seed-results");
  form.oninput = () => {
    form.querySelector("[data-schema]").textContent = form.elements.scope.value === "related"
      ? "customers (id, name, email) → orders (id, customer_id)" : "customers (id, name, email)";
    output.replaceChildren();
    byId("seed-feedback").textContent = "";
  };
  form.onsubmit = event => {
    event.preventDefault();
    if (!canReviewDemoWrite()) return;
    const count = Number(form.elements.count.value);
    if (!Number.isInteger(count) || count < 1 || count > 20) return;
    const customers = Array.from({ length: count }, (_, index) => ({
      id: index + 1, name: "Sample customer " + (index + 1), email: "sample" + (index + 1) + "@example.test",
    }));
    const related = form.elements.scope.value === "related";
    const orders = customers.map(({ id }) => ({ id, customer_id: id }));
    const details = JSON.stringify(related ? { customers, orders } : { customers }, null, 2);
    output.innerHTML = `<h2>Sample data · ${count * (related ? 2 : 1)} rows</h2><pre>${esc(details)}</pre>
      <button type="button">Review seed plan</button>`;
    output.querySelector("button").onclick = event => reviewDemo("Review synthetic seed plan", details, event.currentTarget, "", related ? "customers → orders" : "customers");
    byId("seed-feedback").textContent = "Local preview ready. No schema was shared.";
  };
}

function showOutcomeGuide() {
  const examples = {
    "Not applied": "The operation was blocked before dispatch. Review the validation or permission message.",
    "Conflict": "The sample record changed after review. Keep the draft and compare it with a fresh record.",
    "Committed": "The database confirmed the change.",
    "Rolled back": "The database confirmed that the transaction was rolled back.",
    "Partial": "Only part of the operation was confirmed. Reconcile the affected records before preparing another change.",
    "Unknown": "The database response was lost. The change may have been applied. Check current data before starting a new review.",
  };
  openStudioDialog("Operation outcomes", `<p class="dialog-target">Sample messages for ${esc(connectionLabel)} · ${esc(activeEnv)}</p>
    <label>Outcome <select id="demo-outcome">${Object.keys(examples).map(key => "<option>" + key + "</option>").join("")}</select></label>
    <p id="outcome-example" class="notice" role="status"></p>
    <div class="dialog-actions"><button type="button" data-close>Done</button></div>`);
  const example = byId("demo-outcome");
  const update = () => { byId("outcome-example").textContent = examples[example.value]; };
  example.onchange = update;
  update();
}
