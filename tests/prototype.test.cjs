const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const test = require("node:test");
const vm = require("node:vm");
const { execFileSync } = require("node:child_process");

const dir = path.join(__dirname, "../prototype");
const html = fs.readFileSync(path.join(dir, "index.html"), "utf8");
const connection = fs.readFileSync(path.join(dir, "connection.js"), "utf8");
const dialects = fs.readFileSync(path.join(dir, "dialects.js"), "utf8");
const nativeData = fs.readFileSync(path.join(dir, "native-data.js"), "utf8");
function loadWorkspace(context) {
  vm.runInContext(dialects, context);
  vm.runInContext(nativeData, context);
  vm.runInContext(html.match(/<script>([\s\S]*?)<\/script>/)[1], context);
}

test("prototype scripts and static event handlers parse", () => {
  new vm.Script(html.match(/<script>([\s\S]*?)<\/script>/)[1]);
  new vm.Script(connection);
  new vm.Script(dialects);
  new vm.Script(nativeData);
  new vm.Script(fs.readFileSync(path.join(dir, "studio.js"), "utf8"));
  for (const match of html.matchAll(/on(?:click|change)="([^"]+)"/g)) {
    if (!match[1].includes("${")) new vm.Script(match[1].replaceAll("&quot;", '"').replaceAll("\\'", "'"));
  }
});

test("profile validation rejects unsafe URLs, mismatched engines and invalid bounds", () => {
  const source = connection.slice(connection.indexOf("function validateProfile"), connection.indexOf("function checkProfile"));
  const validate = vm.runInNewContext(source + "\nvalidateProfile", { URL, engineOptions: { PostgreSQL: ["postgresql:", 5432] } });
  const p = { engine: "PostgreSQL", profile: "demo", mode: "URL", url: "postgresql://localhost:5432/shop", timeout: "10" };
  assert.equal(validate(p), null);
  for (const url of ["mysql://localhost", "postgresql://user:pass@localhost", "postgresql://localhost?sslmode=disable", "postgresql://localhost:0"]) {
    assert.ok(validate({ ...p, url }));
  }
  assert.ok(validate({ ...p, timeout: "61" }));
  assert.ok(validate({ ...p, engine: "SQLite", file: "" }));
});

const browser = process.env.DATASTUDIO_BROWSER;
test("offline workbench passes the browser integration scenarios", { skip: !browser || !fs.existsSync(browser) }, () => {
  const testUrl = execFileSync(process.execPath, [path.join(__dirname, "studio.browser.cjs")], { encoding: "utf8" }).trim();
  const temp = path.dirname(require("node:url").fileURLToPath(testUrl));
  try {
    const dom = execFileSync(browser, [
      "--headless", "--disable-gpu", "--disable-background-networking", "--no-first-run",
      "--user-data-dir=" + path.join(temp, "browser"), "--virtual-time-budget=2000",
      "--dump-dom", testUrl,
    ], { timeout: 20000, encoding: "utf8" });
    assert.match(dom, /<section id="browser-test-report">PASS — [0-9]+ browser checks/);
  } finally {
    fs.rmSync(temp, { recursive: true, force: true });
  }
});

test("applying a profile updates the demo policy while checks and cancelled edits leave it intact", () => {
  const data = { engine: "PostgreSQL", profile: "Test", mode: "Fields", host: "localhost", port: "5432", timeout: "10", environment: "Production (read only)" };
  const elements = new Map();
  const element = (id) => {
    if (!elements.has(id)) elements.set(id, { close() {}, addEventListener() {} });
    return elements.get(id);
  };
  const form = { elements: { engine: element("db") }, querySelectorAll: () => [], addEventListener() {} };
  const context = vm.createContext({
    URL, document: {
      querySelector: id => id === "#connection-form" ? form : element(id),
      getElementById: element,
    },
    FormData: function () { return Object.entries(data); },
    prompt: () => "customers",
  });
  loadWorkspace(context);
  vm.runInContext(connection, context);
  const run = code => vm.runInContext(code, context);
  run("checkProfile(false)");
  assert.equal(run("activeEnv"), "Local / Test");
  run("checkProfile(true)");
  data.environment = "Local / Test";
  run("checkProfile(false)");
  for (const action of ["add()", "remove()", "generate()", "apply()"]) {
    run(action);
    assert.match(element("status").textContent, /Blocked/);
  }
  assert.equal(run("rows.length"), 2);
  run('checkProfile(true); pending = {name:"Sample",email:"sample@example.test",engine:activeDb}; add()');
  assert.equal(run("rows.length"), 3);
});

test("designer updates types and SQL quoting when the engine changes", () => {
  const elements = new Map();
  function getElementById(id) {
    if (!elements.has(id)) elements.set(id, {});
    return elements.get(id);
  }
  const context = vm.createContext({ document: { getElementById } });
  const run = code => vm.runInContext(code, context);
  loadWorkspace(context);
  for (const [engine, type, title] of [
    ["PostgreSQL","TIMESTAMPTZ",'"orders"'], ["MySQL","DATETIME","`orders`"],
    ["Microsoft SQL Server","DATETIME2","[orders]"], ["SQLite","INTEGER",'"orders"'],
  ]) {
    run("connected = true; activeDb = " + JSON.stringify(engine) + "; show('structure')");
    assert.ok(getElementById("preview-sql").textContent.includes(title));
    assert.ok(getElementById("preview-sql").textContent.includes(type));
    run("editColumn(0,1,'invalid')");
    assert.match(getElementById("preview-sql").textContent, /Check column/);
  }
  run("activeDb = 'Redis'; show('structure')");
  assert.match(getElementById("view").innerHTML, /New key/);
  run("activeDb = 'MongoDB'; show('structure')");
  assert.match(getElementById("view").innerHTML, /New document/);
});

test("the workspace requires a connection and renders only the visible result window", () => {
  const elements = new Map();
  function getElementById(id) {
    if (!elements.has(id)) elements.set(id, { replaceChildren() {} });
    return elements.get(id);
  }
  const frames = [];
  const context = vm.createContext({
    document: { getElementById },
    requestAnimationFrame: callback => frames.push(callback),
  });
  const run = code => vm.runInContext(code, context);
  loadWorkspace(context);
  run("show('sql')");
  assert.match(getElementById("view").innerHTML, /Connect to a database/);
  run("activateConnection({ profile:'Local inventory', environment:activeEnv, engine:activeDb }); show('sql')");
  assert.equal(getElementById("engine").textContent, "Local inventory");
  assert.match(getElementById("view").innerHTML, /Local inventory/);
  Object.assign(getElementById("query-text"), {
    value: "SELECT name FROM customers;\nDROP TABLE customers;",
    selectionStart: 0,
    selectionEnd: 27,
  });
  const grid = getElementById("query-grid");
  const body = { isConnected: true };
  grid.querySelector = () => body;
  grid.clientHeight = 280;
  run("runQuery()");
  assert.equal(grid.hidden, false);
  assert.match(body.innerHTML, /Alex Tan/);
  const originalTable = grid.innerHTML;
  assert.ok((body.innerHTML.match(/aria-rowindex=/g) || []).length <= 21);
  grid.scrollTop = 28000;
  grid.onscroll();
  grid.onscroll();
  assert.equal(frames.length, 1);
  frames.shift()();
  assert.equal(grid.innerHTML, originalTable);
  assert.doesNotMatch(body.innerHTML, /Alex Tan/);
  assert.match(body.innerHTML, /Sample customer 1000/);
  Object.assign(getElementById("query-text"), { selectionEnd: 0 });
  run("runQuery()");
  assert.equal(grid.hidden, true);
  assert.match(getElementById("query-result-status").textContent, /No SQL was sent/);
});

test("foreign-key selection highlights only the chosen edge and its two endpoints", () => {
  function node(dataset = {}) {
    return {
      dataset,
      listeners: {},
      replaceChildren() {},
      classList: { toggle(name, enabled) { this[name] = enabled; } },
      setAttribute(name, value) { this[name] = value; },
      addEventListener(type, listener) { this.listeners[type] = listener; },
    };
  }
  const keys = [
    node({ column: "playlist_tracks.track_id", fk: "playlist_tracks.track_id" }),
    node({ column: "tracks.id" }),
    node({ column: "track_details.track_id", fk: "track_details.track_id" }),
    node({ column: "playlist_tracks.playlist_id", fk: "playlist_tracks.playlist_id" }),
  ];
  const edges = [node({edge:"entry-track"}), node({edge:"detail-track"}), node({edge:"entry-playlist"})];
  const panel = node();
  const picker = node();
  const status = node();
  panel.querySelector = selector => selector === ".relationship-status" ? status : picker;
  panel.querySelectorAll = selector => selector === "[data-column]" ? keys : edges;
  const view = { querySelector: () => panel };
  const context = vm.createContext({ view, activeDb: "PostgreSQL", connectionLabel: "Local", esc: text => text });
  const script = fs.readFileSync(path.join(dir, "relationships.js"), "utf8");
  vm.runInContext(script + "\nshowRelationships();", context);
  assert.match(view.innerHTML, /M:N.*Playlists/);
  assert.match(view.innerHTML, /<option>artists<\/option>/);
  const highlighted = nodes => nodes.filter(element => element.classList["is-related"]);
  panel.listeners.click({ target: { closest: () => keys[0] } });
  assert.deepEqual(highlighted(keys), [keys[0], keys[1]]);
  assert.deepEqual(highlighted(edges), [edges[0]]);
  assert.match(status.textContent, /playlist_tracks\.track_id references tracks\.id · 1:M/);
  panel.listeners.click({ target: { closest: () => keys[2] } });
  assert.deepEqual(highlighted(keys), [keys[1], keys[2]]);
  assert.deepEqual(highlighted(edges), [edges[1]]);
  assert.match(status.textContent, /1:1/);
  panel.listeners.keydown({ key: "Escape" });
  assert.deepEqual(highlighted(keys), []);
  assert.deepEqual(highlighted(edges), []);
});

test("related rows match the chosen foreign-key direction and clear on missing selection", () => {
  const script = fs.readFileSync(path.join(dir, "relationships.js"), "utf8");
  const context = vm.createContext({});
  const run = code => vm.runInContext(code, context);
  run(script);
  assert.equal(run('matchingMusicRows(relatedLookup(diagramLinks[1], "parent"), musicRows.tracks[0])[0].title'), "After Hours");
  assert.equal(run('matchingMusicRows(relatedLookup(diagramLinks[1], "children"), musicRows.albums[0]).map(row => row.id).join(",")'), "101,102");
  assert.equal(run('matchingMusicRows(relatedLookup(diagramLinks[1], "parent"), { album_id: null }).length'), 0);
  assert.equal(run('matchingMusicRows(relatedLookup(diagramLinks[1], "children"), undefined).length'), 0);
});

test("SQL translation respects each dialect and refuses unsupported semantics", () => {
  const run = code => vm.runInContext(code, vm.createContext({}));
  const steps = dialects + `
    const from = "Microsoft SQL Server";
    const sql = "SELECT TOP (5) [name], [email] FROM [customers];";
    const mysql = translateQuery(sql, from, "MySQL");
    const pg = translateQuery(sql, from, "PostgreSQL");
    const sqlite = translateQuery(sql, from, "SQLite");
    const roundTrip = translateQuery(mysql.text, "MySQL", from);
    const mongo = translateQuery(sql, from, "MongoDB", true);
    JSON.stringify({ mysql, pg, sqlite, roundTrip, mongo,
      blocked: [
        translateQuery(sql, from, "MongoDB"),
        translateQuery(sql, from, "Redis", true),
        translateQuery("SELECT * FROM customers LIMIT 0;", "MySQL", "MongoDB", true),
        translateQuery("SELECT name FROM customers LIMIT 3; DELETE FROM customers;", "MySQL", "SQLite"),
        translateQuery("SELECT name FROM customers WHERE id = 3;", "MySQL", "SQLite"),
        translateQuery("SELECT TOP (5) WITH TIES name FROM customers;", from, "SQLite"),
        translateQuery("SELECT name FROM customers LIMIT 4;", from, "SQLite"),
      ].every(result => result.error && !result.text)
    });
  `;
  const { mysql, pg, sqlite, roundTrip, mongo, blocked } = JSON.parse(run(steps));
  assert.equal(mysql.text, 'SELECT `name`, `email` FROM `customers` LIMIT 5;');
  assert.equal(pg.text, 'SELECT "name", "email" FROM "customers" LIMIT 5;');
  assert.equal(sqlite.text, pg.text);
  assert.equal(roundTrip.text, "SELECT TOP (5) [name], [email] FROM [customers];");
  assert.equal(mongo.text, 'db.getCollection("customers").find({}, {"name":1,"email":1,"_id":0}).limit(5);');
  assert.match(mongo.notes.join(" "), /BSON types/);
  assert.ok(blocked);
});

test("six engine profiles open the matching editor and sample rows", () => {
  const elements = new Map();
  function getElementById(id) {
    if (!elements.has(id)) elements.set(id, {
      replaceChildren() {}, clientHeight: 280,
      querySelector() { return this.body ??= { isConnected: true }; },
    });
    return elements.get(id);
  }
  const context = vm.createContext({ document: { getElementById } });
  loadWorkspace(context);
  const run = code => vm.runInContext(code, context);
  for (const [engine, filename, result] of [
    ["PostgreSQL", "query.sql", "Alex Tan"],
    ["MySQL", "query.sql", "Alex Tan"],
    ["Microsoft SQL Server", "query.sql", "Alex Tan"],
    ["SQLite", "query.sql", "Alex Tan"],
    ["MongoDB", "find.mongo.json", "Alex Tan"],
    ["Redis", "query.redis.txt", "Hello from Redis"],
  ]) {
    const name = JSON.stringify(engine);
    run(`activeDb = ${name}; activateConnection({ profile: ${name}, engine: ${name}, environment: activeEnv }); show('sql');`);
    assert.match(getElementById("view").innerHTML, new RegExp(filename.replaceAll(".", "\\.")));
    getElementById("query-text").value = run("editorDialects[activeDb].text");
    run("runQuery()");
    assert.equal(getElementById("query-grid").hidden, false, engine);
    assert.ok(getElementById("query-grid").body.innerHTML.includes(result), engine);
  }
});

test("native edits require a scoped review, reject duplicate keys and block production", () => {
  const elements = new Map();
  function getElementById(id) {
    if (!elements.has(id)) elements.set(id, {});
    return elements.get(id);
  }
  const context = vm.createContext({ document: { getElementById } });
  loadWorkspace(context);
  const run = code => vm.runInContext(code, context);
  run('connected = true; activeDb = "Redis"; profileKey = "local";');
  assert.equal(run('decodeDemoValue("Int32", "2147483648")'), undefined);
  assert.equal(run('decodeDemoValue("Hash", \'{"a":2}\')'), undefined);
  assert.equal(run('decodeDemoValue("Date", "2026-02-31T00:00:00.000Z")'), undefined);
  run('displayNativeReview("add", "demo:new", {type:"String", value:"test"}); applyNativeReview();');
  assert.equal(run('nativeRows().get("demo:new").value'), "test");
  run('displayNativeReview("add", "demo:new", {type:"String", value:"overwrite"}); applyNativeReview();');
  assert.equal(run('nativeRows().get("demo:new").value'), "test");
  run('reviewNativeDelete(1); activeEnv = "Production"; applyNativeReview();');
  assert.equal(run('nativeRows().has("demo:new")'), true);
  run('activeEnv = "Local / Test"; profileKey = "another"; applyNativeReview();');
  assert.equal(run('nativeRows().has("demo:new")'), false);
  run('profileKey = "local"; reviewNativeDelete(1); applyNativeReview();');
  assert.equal(run('nativeRows().has("demo:new")'), false);
});

test("relational deletion reviews the selected row and remains scoped to the profile", () => {
  const elements = new Map();
  function getElementById(id) {
    if (!elements.has(id)) elements.set(id, {});
    return elements.get(id);
  }
  const context = vm.createContext({ document: { getElementById } });
  loadWorkspace(context);
  const run = code => vm.runInContext(code, context);
  run('const open = name => activateConnection({profile:name,engine:activeDb,environment:activeEnv}); open("One");');
  run("remove(1)");
  assert.match(getElementById("view").innerHTML, /Delete customer 1 · Alex Tan/);
  assert.equal(run("rows.length"), 2);
  run('open("Two"); confirmRowDelete();');
  assert.equal(run("rows.length"), 2);
  run('open("One"); remove(1); confirmRowDelete();');
  assert.equal(run("rows.map(row => row[0]).join()"), "2");
  run('open("Two");');
  assert.equal(run("rows.map(row => row[0]).join()"), "1,2");
});

test("converter preview never replaces the draft and clears output when inputs change", async () => {
  const elements = new Map();
  const events = {};
  const panel = {
    querySelector(id) {
      if (!elements.has(id)) elements.set(id, { value: "", select() { this.selected = true; } });
      return elements.get(id);
    },
    addEventListener(name, callback) { events[name] = callback; },
  };
  const draft = "SELECT TOP (5) [name] FROM [customers];";
  const context = vm.createContext({
    queryDrafts: new Map([["local", draft]]),
    profileKey: "local",
    activeDb: "Microsoft SQL Server",
    view: { querySelector: () => panel },
    esc: value => value,
    navigator: { clipboard: { writeText: async () => { throw Error("Clipboard unavailable"); } } },
  });
  vm.runInContext(dialects + "\nshowConverter()", context);
  panel.querySelector("#convert-source").value = draft;
  panel.querySelector("#convert-preview").onclick();
  const output = panel.querySelector("#convert-output");
  const copy = panel.querySelector("#convert-copy");
  assert.match(output.value, /LIMIT 5/);
  assert.equal(copy.disabled, false);
  await copy.onclick();
  assert.equal(output.selected, true);
  assert.equal(context.queryDrafts.get("local"), draft);
  events.input();
  assert.equal(output.value, "");
  assert.equal(copy.disabled, true);
});
