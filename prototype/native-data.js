const nativeTypes = {
  MongoDB: ["String", "Boolean", "Int32", "ObjectId", "Date"],
  Redis: ["String", "Hash", "List", "Set"],
};
const nativeFixtures = new Map();
let reviewedNative = null;

function nativeRows() {
  if (!nativeFixtures.has(profileKey)) {
    const fixture = activeDb === "MongoDB"
      ? [["demo-1", { name: "Alex Tan", email: "alex@example.test" }]]
      : [["demo:greeting", { type: "String", value: "Hello from Redis" }]];
    nativeFixtures.set(profileKey, new Map(fixture));
  }
  return nativeFixtures.get(profileKey);
}

function decodeDemoValue(type, raw) {
  if (type === "String") return raw;
  if (type === "Boolean" && /^(true|false)$/.test(raw)) return raw === "true";
  if (type === "Int32" && /^-?\d+$/.test(raw) && Number(raw) >= -2147483648 && Number(raw) <= 2147483647) return Number(raw);
  if (type === "ObjectId" && /^[a-f0-9]{24}$/i.test(raw)) return { $oid: raw.toLowerCase() };
  if (type === "Date" && /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z$/.test(raw)) {
    const date = new Date(raw);
    if (Number.isFinite(date.getTime()) && date.toISOString() === raw) return { $date: raw };
  }
  if (["Hash", "List", "Set"].includes(type)) {
    try {
      const value = JSON.parse(raw);
      if (type === "Hash" && value && typeof value === "object" && !Array.isArray(value) &&
          Object.keys(value).length && Object.values(value).every(v => typeof v === "string")) return value;
      if (type !== "Hash" && Array.isArray(value) && value.length && value.every(v => typeof v === "string")) {
        return type === "Set" ? [...new Set(value)] : value;
      }
    } catch {
      return undefined;
    }
  }
  return undefined;
}

function nativeObject() {
  const mongo = activeDb === "MongoDB";
  const types = nativeTypes[activeDb];
  view.innerHTML = `<small>${esc(connectionLabel)} / ${mongo ? "customers" : "Keys"}</small>
    <h1>${mongo ? "New document" : "New key"}</h1>
    <label>${mongo ? "Document ID (string)" : "Key name"}<input id="native-name" maxlength="64"></label>
    ${mongo ? '<label>Field name<input id="native-field" maxlength="63"></label>' : ''}
    <label>${mongo ? "BSON field type" : "Redis value type"}<select id="native-type">${types.map(type => '<option>' + type + '</option>').join("")}</select></label>
    <label>Value<textarea id="native-value" maxlength="2048"></textarea></label>
    <p>${mongo ? "Dates use UTC ISO format. ObjectId takes 24 hex characters." : "Hash takes a JSON object of strings. List and Set take JSON arrays of strings."}</p>
    <button onclick="reviewNative()">Review ${mongo ? "document" : "key"}</button>`;
}

function reviewNative() {
  const get = id => document.getElementById(id).value;
  const name = get("native-name").trim();
  const type = get("native-type");
  const raw = get("native-value");
  const mongo = activeDb === "MongoDB";
  const field = mongo ? get("native-field").trim() : null;
  if (!/^[A-Za-z0-9_:-]{1,64}$/.test(name) ||
      (mongo && (!/^[a-zA-Z_][a-zA-Z0-9_]{0,62}$/.test(field) || field === "_id")) ||
      !nativeTypes[activeDb].includes(type) || raw.length > 2048) return msg("Check the object name, field and value size.");
  const value = decodeDemoValue(type, raw);
  if (value === undefined) return msg("Enter a value matching the selected type.");
  const proposal = mongo ? { [field]: value } : { type, value };
  if (typeof reviewDemo === "function") {
    if (!canReviewDemoWrite()) return;
    if (nativeRows().has(name)) return msg("A sample record with this identity already exists.");
    return reviewDemo(mongo ? "Review document creation" : "Review key creation",
      JSON.stringify({ [name]: proposal }, null, 2), document.activeElement, "", name);
  }
  displayNativeReview("add", name, proposal);
}

function browseNative() {
  const mongo = activeDb === "MongoDB";
  const entries = [...nativeRows()];
  view.innerHTML = `<h1>${mongo ? "Customers collection" : "Redis keys"}</h1>
    ${activeEnv.startsWith("Production") ? '<p class="notice">Read-only profile</p>' : `<button onclick="show('structure')">${mongo ? "Add document" : "Add key"}</button>`}
    <table><thead><tr><th>${mongo ? "_id" : "Key"}</th><th>Value</th><th>Action</th></tr></thead><tbody>
    ${entries.map(([name, value]) => '<tr data-record="' + esc(name) + '"><td>' + esc(name) + '</td><td><code>' +
      esc(JSON.stringify(value)) + '</code></td><td><button type="button" data-record-menu aria-label="Record actions" aria-haspopup="menu" aria-expanded="false" onclick="openObjectMenu(this, null, this.closest(&quot;[data-record]&quot;).dataset.record)">⋯</button></td></tr>').join("")}
    </tbody></table><small>Local fixture</small>`;
}

function reviewNativeDelete(index) {
  const entry = [...nativeRows()][index];
  if (entry) displayNativeReview("delete", ...entry);
}

function displayNativeReview(action, name, value) {
  if (activeEnv.startsWith("Production")) return msg("Blocked: production read only");
  reviewedNative = { action, name, value, profile: profileKey };
  view.innerHTML = `<h1>Review ${action}</h1><p>${esc(connectionLabel)} · ${esc(activeDb)} · ${esc(activeEnv)}</p>
    <pre>${esc(JSON.stringify({ [name]: value }, null, 2))}</pre>
    <div class="bar"><button onclick="applyNativeReview()">Confirm demo ${action}</button><button onclick="show('data')">Cancel</button></div>`;
}

function applyNativeReview() {
  if (activeEnv.startsWith("Production")) return msg("Blocked: production read only");
  const plan = reviewedNative;
  reviewedNative = null;
  if (!plan || plan.profile !== profileKey) return msg("Review the change again for this connection.");
  const store = nativeRows();
  const found = store.get(plan.name);
  if (plan.action === "delete") {
    if (found !== plan.value) return msg("Value changed. Review again.");
    store.delete(plan.name);
  } else {
    if (found !== undefined || store.size >= 100) return msg("Duplicate key or demo size limit reached.");
    store.set(plan.name, plan.value);
  }
  show("data");
}

function runNativeFixture(source) {
  if (source.length > 4096) return null;
  const store = nativeRows();
  if (activeDb === "Redis") {
    const match = /^(GET|TYPE)\s+([a-zA-Z0-9_:-]{1,64})$/i.exec(source.trim());
    if (!match) return null;
    const entry = store.get(match[2]);
    const type = entry?.type.toLowerCase() ?? "none";
    if (match[1].toUpperCase() === "GET" && entry && type !== "string") return { error: "GET requires a string key. Try TYPE." };
    return { fields: ["Key", "Result"], values: [[match[2], match[1].toUpperCase() === "TYPE" ? type : entry?.value ?? "nil"]] };
  }
  try {
    const request = JSON.parse(source);
    if (!request || request.collection !== "customers" ||
        Object.keys(request).some(key => !["collection", "projection", "limit"].includes(key)) ||
        !Array.isArray(request.projection) || !request.projection.length || request.projection.length > 32 ||
        request.projection.some(key => typeof key !== "string" || !/^[a-zA-Z_][a-zA-Z0-9_]{0,62}$/.test(key)) ||
        new Set(request.projection).size !== request.projection.length ||
        !Number.isInteger(request.limit) || request.limit < 1 || request.limit > 100) return null;
    const fields = request.projection;
    const values = [...store].slice(0, request.limit).map(([id, doc]) => fields.map(field =>
      field === "_id" ? id : Object.hasOwn(doc, field) ? JSON.stringify(doc[field]) : "missing"));
    return { fields, values };
  } catch {
    return null;
  }
}
