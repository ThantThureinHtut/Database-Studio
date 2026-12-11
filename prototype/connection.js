const profileForm = document.querySelector("#connection-form");
const fields = profileForm.elements;
const engineOptions = {
  PostgreSQL: ["postgresql:", 5432],
  MySQL: ["mysql:", 3306],
  "Microsoft SQL Server": ["sqlserver:", 1433],
  MongoDB: ["mongodb:", 27017],
  Redis: ["rediss:", 6379],
  SQLite: ["", 0],
};
const defaultProfile = Object.fromEntries(new FormData(profileForm));
let savedProfile = defaultProfile;
let editingNewProfile = false;
const feedback = document.querySelector("#profile-feedback");
const profileDialog = document.querySelector("#connect");
const addressButtons = [...profileForm.querySelectorAll("[data-address-mode]")];
let profileOpener;
let invalidField;

function clearProfileFeedback() {
  invalidField?.removeAttribute("aria-invalid");
  invalidField = undefined;
  feedback.removeAttribute?.("data-invalid");
  feedback.textContent = "";
}

function selectPage(id) {
  for (const button of profileForm.querySelectorAll("[data-page]")) {
    const active = button.dataset.page === id;
    document.getElementById(button.dataset.page).hidden = !active;
    button.setAttribute("aria-current", active ? "page" : "false");
  }
}

function syncProfile() {
  const network = fields.engine.value !== "SQLite";
  const byFields = fields.mode.value === "Fields";
  const groups = {
    network, fields: network && byFields, url: network && !byFields,
    file: !network, ssh: network && fields.route.value === "SSH gateway",
    scope: fields.scope.value === "Selected namespace",
    sql: network && byFields && ["PostgreSQL", "MySQL", "Microsoft SQL Server"].includes(fields.engine.value),
  };
  for (const [group, visible] of Object.entries(groups)) {
    for (const block of profileForm.querySelectorAll("[data-" + group + "]")) block.hidden = !visible;
  }
  for (const item of addressButtons) {
    item.setAttribute("aria-pressed", String(item.dataset.addressMode === fields.mode.value));
  }
  const host = fields.host.value;
  const port = Number(fields.port.value);
  const database = groups.sql && /^[a-z0-9_-]+$/i.test(fields.database.value)
    ? "/" + fields.database.value : "";
  const validHost = /^[a-z0-9.-]+$/i.test(host) || /^\[[a-f0-9:]+\]$/i.test(host);
  document.getElementById("profile-target").textContent = validHost && port >= 1 && port <= 65535
    ? engineOptions[fields.engine.value][0] + "//" + host + ":" + port + database
    : "—";
  clearProfileFeedback();
}

function openProfile(mode, trigger = document.activeElement) {
  profileOpener = trigger;
  editingNewProfile = mode === "new";
  const source = editingNewProfile ? defaultProfile : savedProfile;
  for (const [name, value] of Object.entries(source)) {
    if (name !== "demoId") fields.namedItem(name).value = value;
  }
  syncProfile();
  selectPage("endpoint");
  document.getElementById("profile-title").textContent = editingNewProfile ? "New connection" : "Connection settings";
  document.getElementById("profile-submit").textContent = editingNewProfile ? "Open workspace" : "Save and reopen";
  profileDialog.showModal();
  fields.profile.focus();
}

function validateProfile(p) {
  const portValid = (v) => /^\d+$/.test(v) && Number(v) >= 1 && Number(v) <= 65535;
  const hostValid = (v) => /^[a-z0-9.-]+$/i.test(v) || /^\[[a-f0-9:]+\]$/i.test(v);
  if (!p.profile.trim()) return ["endpoint", "Enter a profile name.", "profile"];
  if (p.engine === "SQLite") {
    if (!p.file.trim()) return ["endpoint", "Enter a sample database file path.", "file"];
  } else {
    if (p.mode === "URL") {
      try {
        const url = new URL(p.url);
        // Demo grammar supports one endpoint and one simple database name.
        if (url.protocol !== engineOptions[p.engine][0] || !hostValid(url.hostname) ||
            !/^[a-z]+:\/\/[a-z0-9.:[\]-]+(?:\/[a-z0-9_-]*)?$/i.test(p.url) ||
            (url.port && !portValid(url.port))) throw Error();
      } catch {
        return ["endpoint", "Use the selected engine scheme, host, optional port and database only.", "url"];
      }
    } else {
      if (!hostValid(p.host)) return ["endpoint", "Enter a valid host.", "host"];
      if (!portValid(p.port)) return ["endpoint", "Enter a port from 1 to 65535.", "port"];
    }
    if (p.route === "SSH gateway" && !hostValid(p.gateway)) return ["transport", "Enter a gateway hostname.", "gateway"];
  }
  if (p.scope === "Selected namespace" && !p.namespace.trim()) return ["catalog", "Enter the namespace to browse.", "namespace"];
  if (!/^\d+$/.test(p.timeout) || +p.timeout < 1 || +p.timeout > 60) return ["limits", "Choose a timeout from 1 to 60 seconds.", "timeout"];
  return null;
}

function checkProfile(applyProfile) {
  const profile = Object.fromEntries(new FormData(profileForm));
  clearProfileFeedback();
  const issue = validateProfile(profile);
  if (issue) {
    const [page, message, field] = issue;
    selectPage(page);
    feedback.textContent = message;
    feedback.setAttribute("data-invalid", "");
    invalidField = fields.namedItem(field);
    invalidField.setAttribute("aria-invalid", "true");
    invalidField.focus();
    return;
  }
  if (!applyProfile) {
    feedback.textContent = "Settings valid. No server was contacted.";
    return;
  }
  // Discard inactive URL text, which may contain an abandoned invalid draft.
  if (profile.mode !== "URL" || profile.engine === "SQLite") profile.url = "";
  if (typeof identifyDemoProfile === "function") identifyDemoProfile(profile, editingNewProfile);
  savedProfile = profile;
  activeDb = profile.engine;
  activeEnv = profile.environment;
  profileOpener = undefined;
  profileDialog.close();
  activateConnection(profile);
  msg("Demo connection opened.");
}

profileForm.noValidate = true;
profileForm.addEventListener("input", syncProfile);
function changeEngine() {
  fields.port.value = engineOptions[fields.engine.value][1] || "";
  fields.url.value = "";
  syncProfile();
}

fields.engine.addEventListener("change", changeEngine);
for (const button of addressButtons) {
  button.addEventListener("click", () => {
    fields.mode.value = button.dataset.addressMode;
    syncProfile();
  });
}
for (const button of profileForm.querySelectorAll("[data-profile-cancel]")) {
  button.addEventListener("click", () => profileDialog.close());
}
profileDialog.addEventListener("close", () => {
  if (profileDialog.open) return;
  const opener = profileOpener;
  profileOpener = undefined;
  if (opener?.isConnected && !opener.closest("[hidden]")) opener.focus();
  else (document.getElementById("explorer").hidden
    ? document.getElementById("explorer-button") : document.getElementById("engine")).focus();
});
for (const button of profileForm.querySelectorAll("[data-page]")) {
  button.addEventListener("click", () => selectPage(button.dataset.page));
}
document.querySelector("#test-profile").addEventListener("click", () => checkProfile(false));
profileForm.addEventListener("submit", (event) => {
  event.preventDefault();
  checkProfile(true);
});
