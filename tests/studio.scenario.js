async function verifyDataStudio() {
  const get = id => document.getElementById(id);
  const click = id => get(id).click();
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const results = [];
  const check = (name, condition) => { assert(condition, name); results.push(name); };
  const press = (target, key, shiftKey = false) => target.dispatchEvent(
    new KeyboardEvent("keydown", { key, shiftKey, bubbles: true, cancelable: true })
  );
  const chooseMenu = (id, text) => {
    const item = [...get(id).querySelectorAll("button:not([hidden])")].find(button => button.textContent.includes(text));
    assert(item, "Menu item missing: " + text);
    item.click();
  };
  const profile = (engine, production = false) => {
    document.querySelector(".explorer-heading button").click();
    fields.profile.value = engine + (production ? " protected" : " fixture");
    fields.engine.value = engine;
    fields.engine.dispatchEvent(new Event("change"));
    fields.environment.value = production ? "Production (read only)" : "Local / Test";
    if (engine === "SQLite") fields.file.value = "fixtures/sample.db";
    profileForm.requestSubmit();
    assert(!get("connect").open && activeDb === engine, "Profile did not open: " + engine);
  };
  const browse = () => click("browse-data");
  const chooseConnection = text => {
    click("connection-actions");
    chooseMenu("connection-menu", text);
  };
  try {
    const appearance = document.documentElement.dataset.appearance;
    check("New workbench uses charcoal by default", appearance === "dark" &&
      getComputedStyle(document.documentElement).getPropertyValue("--editor").trim() === "#141414");
    const opener = document.querySelector(".explorer-heading button");
    if (get("explorer").hidden) click("explorer-button");
    opener.focus();
    opener.click();
    check("Connection starts in the profile name", get("connect").open && document.activeElement === fields.profile);
    const chooseEngine = name => {
      fields.engine.value = name;
      fields.engine.dispatchEvent(new Event("change"));
    };
    chooseEngine("MySQL");
    check("Engine selector updates the connection defaults", fields.engine.value === "MySQL" &&
      fields.port.value === "3306");
    const formBounds = profileForm.querySelector(".profile-content").getBoundingClientRect();
    const bodyBounds = profileForm.querySelector(".profile-body").getBoundingClientRect();
    const nameBounds = fields.profile.getBoundingClientRect();
    const engineBounds = fields.engine.getBoundingClientRect();
    check("Connection uses one full-width form with aligned fields",
      Math.abs(formBounds.width - bodyBounds.width) < 1 &&
      Math.abs(nameBounds.left - engineBounds.left) < 1);
    const footerBounds = profileForm.querySelector(".profile-footer").getBoundingClientRect();
    const dialogBounds = get("connect").getBoundingClientRect();
    check("Connection actions stay inside the dialog", footerBounds.bottom <= dialogBounds.bottom &&
      footerBounds.top > engineBounds.bottom);
    check("Connection preview only shows the effective sample endpoint", get("profile-target").textContent === "mysql://localhost:3306");
    chooseEngine("SQLite");
    check("SQLite switches to the file form", !fields.file.closest("[data-file]").hidden && fields.host.closest("[data-fields]").hidden);
    chooseEngine("PostgreSQL");
    fields.port.value = "0";
    click("test-profile");
    check("Invalid port is marked and focused next to the active form", document.activeElement === fields.port &&
      fields.port.getAttribute("aria-invalid") === "true" && get("profile-feedback").textContent.includes("65535"));
    profileForm.querySelector('[data-address-mode="URL"]').click();
    check("URL mode switches the authoritative endpoint input", fields.mode.value === "URL" &&
      !fields.url.closest("[data-url]").hidden && fields.host.closest("[data-fields]").hidden);
    fields.url.value = "postgresql://localhost:5432/sample";
    click("test-profile");
    check("Checking an endpoint leaves the workspace unopened", get("connect").open && !connected &&
      get("profile-feedback").textContent.includes("No server"));
    get("connect").querySelector(".push").click();
    check("Cancel restores focus to the connection opener", !get("connect").open && document.activeElement === opener);
    click("explorer-button");
    check("Explorer can collapse without changing the workspace", get("explorer").hidden && !connected);
    click("explorer-button");

    for (const engine of ["PostgreSQL", "MySQL", "Microsoft SQL Server", "SQLite", "MongoDB", "Redis"]) {
      profile(engine);
      chooseConnection(engine === "Redis" ? "New command file" : "New query file");
      check(engine + " editor identity", get("target-bar").textContent.includes(engine) &&
        get("query-text").value === editorDialects[engine].text);
      runQuery();
      check(engine + " fixture results", !get("query-grid").hidden &&
        get("query-result-status").textContent.includes("local fixture") &&
        get("query-grid").querySelector("tbody").rows.length < 40);
      browse();
      check(engine + " record menu control", Boolean(view.querySelector("[data-record-menu]")));
    }

    profile("PostgreSQL");
    const tree = get("connection-tree");
    const selectedNodes = () => [...tree.querySelectorAll('[aria-selected="true"]')];
    check("Explorer shows namespace, tables and the sample object", !get("connection-children").hidden &&
      get("database-node").textContent === "public" && get("objects-node").textContent === "Tables" &&
      get("browse-data").textContent === "customers" && get("column-children").hidden);
    get("engine").focus();
    press(get("engine"), "ArrowRight");
    check("Tree Right enters the first child", document.activeElement === get("database-node"));
    press(get("database-node"), "ArrowLeft");
    check("Tree Left collapses a branch and keeps focus visible", get("database-children").hidden &&
      get("database-node").getAttribute("aria-expanded") === "false" && document.activeElement === get("database-node"));
    press(get("database-node"), "ArrowRight");
    press(get("database-node"), "ArrowDown");
    press(get("objects-node"), "ArrowDown");
    press(get("browse-data"), "ArrowRight");
    press(get("browse-data"), "ArrowRight");
    check("Tree exposes columns with one selection and one tab stop", !get("column-children").hidden &&
      document.activeElement === get("column-0") && selectedNodes().length === 1 &&
      tree.querySelectorAll('[data-tree-node][tabindex="0"]').length === 1);
    press(get("column-0"), "ArrowLeft");
    press(get("browse-data"), "ArrowLeft");
    check("Tree Left returns to the object then collapses columns", document.activeElement === get("browse-data") &&
      get("column-children").hidden);
    click("toggle-tree");
    click("connection-actions");
    const menu = get("connection-menu");
    const menuBounds = menu.getBoundingClientRect();
    const openerBounds = get("connection-actions").getBoundingClientRect();
    check("Keyboard and programmatic menu clicks anchor beside the opener", Math.abs(menuBounds.top - openerBounds.bottom) < 1 && menuBounds.left > 0);
    const queryItem = [...menu.children].find(item => item.textContent === "New query file");
    const databaseItem = [...menu.children].find(item => item.textContent === "Create database");
    databaseItem.dispatchEvent(new PointerEvent("pointerover", { bubbles: true }));
    check("Pointer hover transfers menu focus and removes the old highlight", document.activeElement === databaseItem &&
      databaseItem.classList.contains("is-active") && !queryItem.classList.contains("is-active") &&
      menu.querySelectorAll(".is-active").length === 1 &&
      getComputedStyle(queryItem).backgroundColor !== getComputedStyle(databaseItem).backgroundColor);
    press(databaseItem, "ArrowDown");
    check("Menu keyboard selection has one highlight", menu.querySelectorAll(".is-active").length === 1 &&
      document.activeElement.textContent === "Create table");
    press(document.activeElement, "Escape");
    check("Connection menu Escape restores its opener without expanding the tree", menu.hidden &&
      document.activeElement === get("connection-actions") && get("connection-children").hidden &&
      get("engine").getAttribute("aria-expanded") === "false");
    chooseConnection("New query file");
    check("Opening a query reveals its explorer path and selects only the query", !get("connection-children").hidden &&
      !get("query-tree-row").hidden && selectedNodes().length === 1 && selectedNodes()[0] === get("query-node"));
    browse();
    check("Browsing selects only the table and aligns its compact header", selectedNodes().length === 1 &&
      selectedNodes()[0] === get("browse-data") && view.querySelector(".data-toolbar").getBoundingClientRect().height <= 36);
    const dataTab = get("tab-data");
    dataTab.focus();
    press(dataTab, "Home");
    check("Tab keyboard navigation selects and focuses the query", document.activeElement === get("tab-sql") &&
      get("tab-sql").getAttribute("aria-selected") === "true" && get("view").getAttribute("aria-labelledby") === "tab-sql");
    press(get("tab-sql"), "End");
    check("Tab End activates the last tab with one selected tree item", document.activeElement === get("tab-data") &&
      selectedNodes().length === 1 && selectedNodes()[0] === get("browse-data"));
    click("tab-sql");
    check("Clicking a different tab keeps focus on the rebuilt active tab", document.activeElement === get("tab-sql"));
    click("connection-actions");
    click("object-actions");
    check("Opening an object menu dismisses the connection menu", menu.hidden && !get("object-menu").hidden);
    const objectItems = [...get("object-menu").children];
    objectItems[1].dispatchEvent(new PointerEvent("pointerover", { bubbles: true }));
    check("Object menus also keep one hover highlight", get("object-menu").querySelectorAll(".is-active").length === 1 &&
      document.activeElement === objectItems[1] && !objectItems[0].classList.contains("is-active"));
    press(document.activeElement, "Escape");
    click("connection-actions");
    get("query-text").dispatchEvent(new MouseEvent("click", { bubbles: true }));
    check("Clicking outside closes the connection menu", menu.hidden);
    check("Workspace uses compact aligned tree rows, tabs and toolbar controls", getComputedStyle(document.body).fontSize === "13px" &&
      [...tree.querySelectorAll(".explorer-row")].filter(row => !row.closest("[hidden]")).every(row => row.getBoundingClientRect().height === 27) &&
      get("workspace-tabs").getBoundingClientRect().height <= 32 &&
      get("run-demo").getBoundingClientRect().height === 26);
    click("connection-actions");
    click("engine");
    check("Clicking the connection name dismisses its menu", menu.hidden);
    click("connection-actions");
    click("connection-actions");
    check("Clicking the menu opener again dismisses it", menu.hidden);
    check("Workspace icons have compact fixed dimensions", [...document.querySelectorAll(".workspace-icon")]
      .filter(icon => !icon.closest("[hidden]")).every(icon => icon.getBoundingClientRect().width === 14 && icon.getBoundingClientRect().height === 14));
    const savedConnection = savedProfile;
    profile("SQLite");
    savedProfile = savedConnection;
    activeDb = savedConnection.engine;
    activeEnv = savedConnection.environment;
    activateConnection(savedConnection);
    const entryTab = get("workspace-tabs").querySelector('[role="tab"][tabindex="0"]');
    check("Returning to a saved profile keeps its tabs keyboard reachable", entryTab && get("workspace-tabs").querySelectorAll('[role="tab"][tabindex="0"]').length === 1);
    entryTab.focus();
    press(entryTab, "Home");
    check("Restored tabs open through keyboard navigation", document.activeElement === get("tab-sql") && get("query-text"));
    const gutterEditor = get("query-text");
    gutterEditor.value = "SELECT *\nFROM customers;";
    gutterEditor.dispatchEvent(new Event("input"));
    check("Query gutter follows the draft line count", get("query-gutter").textContent === "1\n2");
    browse();
    const row = view.querySelector("[data-record]");
    const rowMenu = row.querySelector("[data-record-menu]");
    row.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
    check("Right-click opens record menu", !get("object-menu").hidden);
    press(document.activeElement, "Escape");
    check("Escape restores focus", get("object-menu").hidden && document.activeElement === rowMenu);
    press(rowMenu, "F10", true);
    chooseMenu("object-menu", "Edit value");
    const form = get("edit-demo-record");
    form.elements.name.value = "Changed sample";
    form.requestSubmit();
    check("Edit review shows old and new values with target", get("workbench-dialog").textContent.includes("Changed sample") &&
      get("workbench-dialog").textContent.includes("Alex Tan") && get("workbench-dialog").textContent.includes("PostgreSQL"));
    get("workbench-dialog").querySelector("[data-finish]").click();
    check("Edit preview leaves fixture unchanged", rows[0][1] === "Alex Tan");

    click("object-actions");
    chooseMenu("object-menu", "Review object deletion");
    const confirm = get("workbench-dialog").querySelector("[data-confirm]");
    const finish = get("workbench-dialog").querySelector("[data-finish]");
    check("Destructive review starts on Cancel and requires object identity", finish.disabled && document.activeElement.hasAttribute("data-close"));
    confirm.value = "customers";
    confirm.dispatchEvent(new Event("input"));
    check("Exact confirmation unlocks preview", !finish.disabled);
    finish.click();
    check("Object preview leaves sample data unchanged", rows.length === 2);

    chooseConnection("Create table");
    view.querySelector('input[aria-label="Column 1 type"]').value = "TEXT";
    view.querySelector('input[aria-label="Column 1 type"]').dispatchEvent(new Event("input"));
    view.querySelector('button[onclick="appendColumn()"]').click();
    check("Schema editor adds a column and updates type-aware preview", view.querySelectorAll("tbody tr").length === 4 &&
      get("preview-sql").textContent.includes('"id" TEXT NOT NULL'));
    view.querySelector('button[aria-label="Remove column 4"]').click();
    click("review-table");
    check("Schema review shows target and preview", get("workbench-dialog").textContent.includes("orders"));
    get("workbench-dialog").querySelector("[data-close]").click();

    chooseConnection("New query file");
    const editor = get("query-text");
    editor.value = "SELECT email FROM customers;";
    editor.dispatchEvent(new Event("input"));
    click("run-demo");
    check("Run shows loading and cancellation", get("run-demo").textContent === "Stop" && get("query-result-status").textContent.includes("Reading"));
    click("run-demo");
    check("Cancellation leaves no pending result", /cancelled/.test(get("query-result-status").textContent) && studio.queryTimer === null);
    click("run-demo");
    await new Promise(resolve => setTimeout(resolve, 350));
    check("Sample request completes", get("query-grid").textContent.includes("alex@example.test"));
    chooseConnection("Convert query");
    get("convert-to").value = "MongoDB";
    get("convert-to").dispatchEvent(new Event("input", { bubbles: true }));
    click("convert-preview");
    check("MongoDB conversion requires confirmed mapping", get("convert-copy").disabled);
    get("confirm-mapping").click();
    click("convert-preview");
    check("Confirmed mapping shows copyable output", !get("convert-copy").disabled && get("convert-output").value.includes("getCollection"));
    get("convert-source").value = "SELECT name FROM customers;";
    get("convert-source").dispatchEvent(new Event("input", { bubbles: true }));
    check("Edited conversion input clears stale output", get("convert-copy").disabled && get("convert-output").value === "");

    chooseConnection("Relationships");
    const firstReference = view.querySelector("button.diagram-column[data-column]");
    firstReference.click();
    click("browse-related");
    check("Relationships expose related rows", !get("related-panel").hidden);

    chooseConnection("Seed studio");
    get("seed-preview-form").elements.scope.value = "related";
    get("seed-preview-form").requestSubmit();
    check("Seed workflow previews synthetic related data", get("seed-results").textContent.includes("customer_id") &&
      get("seed-feedback").textContent.includes("No schema was shared"));

    profile("PostgreSQL", true);
    click("connection-actions");
    check("Protected profile hides creation and seeding", [...get("connection-menu").querySelectorAll("button:not([hidden])")]
      .every(item => !/Create|Seed/.test(item.textContent)));
    press(document.activeElement, "Escape");
    openProfile();
    fields.environment.value = "Local / Test";
    get("connect").querySelector(".push").click();
    check("Cancelled profile edit preserves policy", activeEnv.startsWith("Production"));
    browse();
    view.querySelector("[data-record-menu]").click();
    check("Protected record menu is inspect-only", get("object-menu").children.length === 1);
    press(document.activeElement, "Escape");

    chooseConnection("Operation outcomes");
    get("demo-outcome").value = "Unknown";
    get("demo-outcome").dispatchEvent(new Event("change"));
    check("Unknown outcome explains verification without retry", get("outcome-example").textContent.includes("may have been applied") &&
      get("workbench-dialog").querySelectorAll("button").length === 1);
    get("workbench-dialog").querySelector("[data-close]").click();

    chooseConnection("Disconnect demo");
    check("Disconnect clears active target and retains demo profiles", !connected && get("target-bar").hidden && get("profile-list").children.length > 0);
    click("appearance-button");
    get("workbench-dialog").querySelector('[value="light"]').click();
    const color = (token) => getComputedStyle(document.documentElement).getPropertyValue(token).trim();
    check("Light appearance uses white surfaces and saturated accents", document.documentElement.dataset.theme === "light" &&
      color("--editor") === "#fff" && color("--primary") === "#105bdd" &&
      color("--danger") === "#c40019" && color("--purple") === "#6c27c9");
    get("workbench-dialog").querySelector('[value="system"]').click();
    check("System appearance follows the desktop media preference", document.documentElement.dataset.theme ===
      (window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light"));
    get("workbench-dialog").querySelector('[value="dark"]').click();
    check("Dark appearance uses white text and saturated accents", document.documentElement.dataset.appearance === "dark" &&
      document.documentElement.dataset.theme === "dark" && color("--text") === "#fff" &&
      color("--primary") === "#105bdd" && color("--danger") === "#ff5357" && color("--purple") === "#b88aff");
    get("workbench-dialog").querySelector("[data-close]").click();
    return { ok: true, checks: results };
  } catch (error) {
    return { ok: false, checks: results, error: error.message };
  }
}
