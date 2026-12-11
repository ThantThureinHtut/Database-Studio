const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { pathToFileURL } = require("node:url");

// Open the printed file in a Chromium browser or Safari. It runs against a copy
// of the full prototype, using the same rendered controls and event handlers.
const folder = fs.mkdtempSync(path.join(os.tmpdir(), "datastudio-check-"));
const prototype = path.resolve(__dirname, "../prototype");
fs.cpSync(prototype, folder, { recursive: true });
const index = path.join(folder, "index.html");
const html = fs.readFileSync(index, "utf8");
const checks = fs.readFileSync(path.join(__dirname, "studio.scenario.js"), "utf8");
const scenario = `<script>
${checks}
addEventListener("DOMContentLoaded", async () => {
  const { ok, checks, error } = await verifyDataStudio();
  const report = document.createElement("section");
  report.id = "browser-test-report";
  report.textContent = ok
    ? "PASS — " + checks.length + " browser checks. " + checks.join(" · ")
    : "FAIL — " + error + " after " + checks.length + " successful checks.";
  document.querySelector("main").prepend(report);
  report.scrollIntoView();
});
</script>`;
fs.writeFileSync(index, html.replace("</body>", scenario + "</body>"));
process.stdout.write(pathToFileURL(index).href + "\n");
