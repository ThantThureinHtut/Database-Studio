const sqlDialects = ["PostgreSQL", "MySQL", "Microsoft SQL Server", "SQLite"];
const editorDialects = {
  "PostgreSQL": { label: "PostgreSQL SQL", file: "query.sql", text: "SELECT * FROM customers;" },
  "MySQL": { label: "MySQL SQL", file: "query.sql", text: "SELECT * FROM customers LIMIT 25;" },
  "Microsoft SQL Server": { label: "T-SQL", file: "query.sql", text: "SELECT TOP (25) * FROM customers;" },
  "SQLite": { label: "SQLite SQL", file: "query.sql", text: "SELECT * FROM customers LIMIT 25;" },
  "MongoDB": { label: "MongoDB find (demo JSON)", file: "find.mongo.json", text: '{\n  "collection": "customers",\n  "projection": ["name", "email"],\n  "limit": 25\n}' },
  "Redis": { label: "Redis command", file: "query.redis.txt", text: "GET demo:greeting" },
};

function quoteSqlIdentifier(name, engine) {
  if (engine === "MySQL") return String.fromCharCode(96) + name + String.fromCharCode(96);
  if (engine === "Microsoft SQL Server") return "[" + name + "]";
  return '"' + name + '"';
}

function parsePortableSelect(source, engine) {
  if (!sqlDialects.includes(engine) || source.length > 4096) return null;
  const match = /^\s*select\s+(?:top\s*(?:\(\s*(\d+)\s*\)|(\d+))\s+)?([^\r\n;]+?)\s+from\s+(\S+?)(?:\s+limit\s+(\d+))?\s*;?\s*$/i.exec(source);
  if (!match) return null;
  const [, topGroup, topBare, projection, table, limit] = match;
  const top = topGroup ?? topBare;
  if ((top && engine !== "Microsoft SQL Server") || (limit && engine === "Microsoft SQL Server")) return null;
  const unquote = token => {
    const q = quoteSqlIdentifier("", engine);
    const raw = token.startsWith(q[0]) && token.endsWith(q[1]) ? token.slice(1, -1) : token;
    // Require a conservative, case-stable identifier subset.
    return /^[a-z_][a-z0-9_]{0,62}$/.test(raw) ? raw : null;
  };
  const object = unquote(table);
  const fields = projection.trim() === "*" ? null : projection.split(",").map(value => unquote(value.trim()));
  const bound = top ?? limit;
  if (!object || (fields && (fields.length > 64 || fields.some(value => !value)))) return null;
  if (bound !== undefined && (!Number.isSafeInteger(Number(bound)) || Number(bound) > 100000)) return null;
  return { object, fields, limit: bound === undefined ? null : Number(bound) };
}

function translateQuery(source, from, to, mappingConfirmed = false) {
  if (from === to) return { error: "Choose a different target dialect." };
  if (!sqlDialects.includes(from) || ![...sqlDialects, "MongoDB"].includes(to)) {
    return { error: "This route has no supported mapping. Use the target's native editor." };
  }
  const query = parsePortableSelect(source, from);
  if (!query) return { error: "Supported input is one SELECT with simple identifiers and an optional TOP or LIMIT. Filters, joins, writes and scripts are outside this preview." };
  const notes = ["Check that the target uses the same table and column names."];
  if (query.limit !== null) notes.push("Without ORDER BY, the chosen rows can differ between engines.");
  if (to === "MongoDB") {
    if (!mappingConfirmed) return { error: "Confirm the table maps to a collection and the column names map to top-level fields." };
    if (!query.fields || query.limit === 0 || new Set(query.fields).size !== query.fields.length) {
      return { error: "MongoDB preview requires distinct named fields and a positive limit when supplied." };
    }
    const projection = Object.fromEntries(query.fields.map(field => [field, 1]));
    if (!query.fields.includes("_id")) projection._id = 0;
    const limit = query.limit === null ? "" : ".limit(" + query.limit + ")";
    return {
      text: "db.getCollection(" + JSON.stringify(query.object) + ").find({}, " + JSON.stringify(projection) + ")" + limit + ";",
      notes: [...notes, "Verify BSON types and missing fields on the target. SQL rows and MongoDB documents may have different shapes."],
    };
  }
  const quote = name => quoteSqlIdentifier(name, to);
  const top = to === "Microsoft SQL Server" && query.limit !== null ? "TOP (" + query.limit + ") " : "";
  const limit = to !== "Microsoft SQL Server" && query.limit !== null ? " LIMIT " + query.limit : "";
  return { text: "SELECT " + top + (query.fields?.map(quote).join(", ") ?? "*") + " FROM " + quote(query.object) + limit + ";", notes };
}

const conversionDrafts = new Map();

function showConverter() {
  const source = queryDrafts.get(profileKey) ?? editorDialects[activeDb].text;
  const dialectOptions = sqlDialects.map(engine => '<option value="' + esc(engine) + '">' + esc(engine) + '</option>').join("");
  view.innerHTML = `<section class="conversion-panel">
    <h1>Convert query</h1><p>Preview a translation locally. The original query file stays open in the explorer.</p>
    <div class="bar"><label>Source dialect <select id="convert-from">${dialectOptions}</select></label>
    <label>Target dialect <select id="convert-to">${dialectOptions}<option>MongoDB</option></select></label></div>
    <label>Source query<textarea id="convert-source" maxlength="4096" spellcheck="false">${esc(sqlDialects.includes(activeDb) ? source : "SELECT name, email FROM customers;")}</textarea></label>
    <label><input type="checkbox" id="confirm-mapping"> For MongoDB, the target uses the same collection and field names</label>
    <button id="convert-preview" type="button">Preview translation</button>
    <button id="convert-copy" type="button" disabled>Copy output</button>
    <p id="convert-status" role="status"></p>
    <label>Output<textarea id="convert-output" readonly spellcheck="false"></textarea></label>
  </section>`;
  const panel = view.querySelector(".conversion-panel");
  const field = id => panel.querySelector("#convert-" + id);
  const draft = conversionDrafts.get(profileKey);
  field("from").value = draft?.from ?? (sqlDialects.includes(activeDb) ? activeDb : "PostgreSQL");
  field("to").value = draft?.to ?? (field("from").value === "MySQL" ? "Microsoft SQL Server" : "MySQL");
  if (draft) field("source").value = draft.source;
  const mapping = panel.querySelector("#confirm-mapping");
  if (mapping.parentElement) mapping.parentElement.hidden = field("to").value !== "MongoDB";
  field("preview").onclick = () => {
    const result = translateQuery(field("source").value, field("from").value, field("to").value, panel.querySelector("#confirm-mapping").checked);
    field("output").value = result.text ?? "";
    field("copy").disabled = !result.text;
    field("status").textContent = result.error ?? result.notes.join(" ");
  };
  panel.addEventListener("input", event => {
    if (event?.target?.id === "convert-from" || event?.target?.id === "convert-to") mapping.checked = false;
    if (mapping.parentElement) mapping.parentElement.hidden = field("to").value !== "MongoDB";
    conversionDrafts.set(profileKey, { from: field("from").value, to: field("to").value, source: field("source").value });
    field("output").value = "";
    field("status").textContent = "";
    field("copy").disabled = true;
  });
  field("copy").onclick = async () => {
    try {
      await navigator.clipboard.writeText(field("output").value);
      field("status").textContent = "Copied.";
    } catch {
      field("output").select();
      field("status").textContent = "Output selected. Use your system copy shortcut.";
    }
  };
}
