// Synthetic catalog. Coordinates are in canvas pixels and shared by cards and wires.
const diagramTables = [
  { name: "artists", x: 24, y: 34, columns: [["id", "PK"], ["name", ""]] },
  { name: "albums", x: 294, y: 34, columns: [["id", "PK"], ["title", ""], ["artist_id", "FK"]] },
  { name: "tracks", x: 564, y: 34, columns: [["id", "PK"], ["title", ""], ["album_id", "FK"]] },
  { name: "playlists", x: 24, y: 238, columns: [["id", "PK"], ["name", ""]] },
  { name: "playlist_tracks", x: 294, y: 238, columns: [["playlist_id", "PK · FK"], ["track_id", "PK · FK"]] },
  { name: "track_details", x: 564, y: 238, columns: [["track_id", "PK · FK"], ["duration", ""]] },
];

const diagramLinks = [
  { id: "album-artist", from: "albums.artist_id", to: "artists.id", kind: "1:M", path: "M294 147 H250 V83 H204", mark: "M294 147 l-10 -6 m10 6 l-10 6 M212 77 v12", at: [250, 110] },
  { id: "track-album", from: "tracks.album_id", to: "albums.id", kind: "1:M", path: "M564 147 H520 V83 H474", mark: "M564 147 l-10 -6 m10 6 l-10 6 M482 77 v12", at: [520, 110] },
  { id: "entry-playlist", from: "playlist_tracks.playlist_id", to: "playlists.id", kind: "1:M", path: "M294 287 H204", mark: "M294 287 l-10 -6 m10 6 l-10 6 M212 281 v12", at: [249, 273] },
  { id: "entry-track", from: "playlist_tracks.track_id", to: "tracks.id", kind: "1:M", path: "M474 319 H534 V83 H564", mark: "M474 319 l10 -6 m-10 6 l10 6 M555 77 v12", at: [519, 205] },
  { id: "detail-track", from: "track_details.track_id", to: "tracks.id", kind: "1:1", path: "M744 287 H776 V83 H744", mark: "M753 281 v12 M753 77 v12", at: [776, 183] },
];

function selectionForForeignKey(key) {
  const link = diagramLinks.find(candidate => candidate.from === key);
  return link ? { edge: link.id, keys: [link.from, link.to], kind: link.kind } : null;
}

// Fixture rows share the same table and key names as the diagram.
const musicRows = {
  artists: [{id: 1, name: "Mosaic Trio"}, {id: 2, name: "Northline"}],
  albums: [{id: 11, title: "After Hours", artist_id: 1}, {id: 12, title: "Signal Path", artist_id: 2}],
  tracks: [
    {id: 101, title: "Night Shift", album_id: 11},
    {id: 102, title: "Blue Hour", album_id: 11},
    {id: 103, title: "Slow Signal", album_id: 12},
  ],
  playlists: [{id: 21, name: "Evening rotation"}, {id: 22, name: "Late session"}],
  playlist_tracks: [{playlist_id: 21, track_id: 101}, {playlist_id: 21, track_id: 103}, {playlist_id: 22, track_id: 101}],
  track_details: [{track_id: 101, duration: 248}, {track_id: 103, duration: 196}],
};

function relatedLookup(link, direction) {
  const [source, target] = direction === "children" ? [link.to, link.from] : [link.from, link.to];
  const [sourceTable, sourceColumn] = source.split(".");
  const [targetTable, targetColumn] = target.split(".");
  return { sourceTable, sourceColumn, targetTable, targetColumn };
}

function matchingMusicRows(lookup, sourceRow) {
  if (!sourceRow) return [];
  const value = sourceRow[lookup.sourceColumn];
  if (value == null) return [];
  return musicRows[lookup.targetTable].filter(row => row[lookup.targetColumn] === value).slice(0, 20);
}

function showRelatedRows(container, link, direction) {
  const lookup = relatedLookup(link, direction);
  const sources = musicRows[lookup.sourceTable];
  const columns = diagramTables.find(table => table.name === lookup.targetTable).columns.map(([name]) => name);
  const options = sources.map((row, index) => {
    const label = Object.entries(row).map(([key, value]) => key + "=" + value).join(" · ");
    return `<option value="${index}">${esc(label)}</option>`;
  }).join("");
  container.innerHTML = `<h2>Related rows <small>Local fixture</small></h2>
    <div class="bar"><label>Direction <select id="related-direction">
      <option value="parent" ${direction === "parent" ? "selected" : ""}>Referenced row</option>
      <option value="children" ${direction === "children" ? "selected" : ""}>Referencing rows</option>
    </select></label><label>${lookup.sourceTable} row
      <select id="related-source"><option value="">Select a row</option>${options}</select></label></div>
    <p role="status" id="related-count">Select a source row to load matching ${lookup.targetTable} rows.</p>
    <div id="related-results"></div>`;
  container.querySelector("#related-direction").onchange = event => {
    showRelatedRows(container, link, event.target.value);
    container.querySelector("#related-direction").focus();
  };
  container.querySelector("#related-source").onchange = event => {
    const source = event.target.value === "" ? undefined : sources[Number(event.target.value)];
    const rows = matchingMusicRows(lookup, source);
    container.querySelector("#related-count").textContent = source
      ? `${rows.length} matching rows in ${lookup.targetTable}`
      : `Select a source row to load matching ${lookup.targetTable} rows.`;
    container.querySelector("#related-results").innerHTML = rows.length
      ? `<table aria-label="Matching rows in ${lookup.targetTable}"><thead><tr>${columns.map(name => `<th scope="col">${name}</th>`).join("")}</tr></thead>
      <tbody>${rows.map(row => `<tr>${columns.map(name => `<td>${esc(row[name] ?? "NULL")}</td>`).join("")}</tr>`).join("")}</tbody></table>`
      : "";
  };
}

function showRelationships() {
  const typeFor = (column, role) => {
    if (column === "duration") return "INT";
    if (role) return activeDb === "SQLite" ? "INTEGER" : "BIGINT";
    if (activeDb === "Microsoft SQL Server") return "NVARCHAR(100)";
    return activeDb === "MySQL" ? "VARCHAR(100)" : "TEXT";
  };
  const cards = diagramTables.map(({name, x, y, columns}) => {
    const columnRows = columns.map(([column, role]) => {
      const key = name + "." + column;
      const tag = role.includes("FK") ? "button" : "div";
      const attrs = tag === "button" ? 'type="button" data-fk="' + key + '" aria-pressed="false" aria-label="' + key + ' foreign key"' : "";
      return `<${tag} class="diagram-column" data-column="${key}" ${attrs}>
        <span>${column}</span><small title="${typeFor(column, role)}">${role || typeFor(column, role)}</small>
      </${tag}>`;
    }).join("");
    return `<section class="diagram-table" style="left:${x}px;top:${y}px" aria-label="${name}">
      <h2>${name}</h2>${columnRows}</section>`;
  }).join("");
  const wires = diagramLinks.map(({ id, path, mark, kind, at: [x,y] }) =>
    `<g data-edge="${id}"><path d="${path} ${mark}"/><text x="${x}" y="${y}">${kind}</text></g>`
  ).join("");
  const tableOptions = diagramTables.map(({name}) => `<option>${name}</option>`).join("");
  view.innerHTML = `<section class="relationships-workspace" aria-label="Relationships">
      <div class="relationships-tools"><strong>${esc(connectionLabel)}</strong>
        <label>Find table <select id="diagram-table-picker"><option value="">Select a table</option>${tableOptions}</select></label>
        <button id="clear-relationship" type="button">Clear highlight</button>
      </div>
      <div class="diagram-scroll" tabindex="0" aria-label="Scrollable table relationship diagram">
        <div class="diagram-canvas">
          <svg width="820" height="390" aria-hidden="true" class="diagram-wires">${wires}</svg>
          ${cards}
        </div>
      </div>
      <p class="relationship-status" role="status">Select a foreign key (FK) to trace its connection.</p>
      <button id="browse-related" type="button" disabled>Browse related rows</button>
      <div id="related-panel" hidden></div>
      <p class="relationship-summary"><strong>M:N</strong> Playlists ↔ Tracks through playlist_tracks</p>
    </section>`;
  const panel = view.querySelector(".relationships-workspace");
  const status = panel.querySelector(".relationship-status");
  const browse = panel.querySelector("#browse-related");
  const relatedPanel = panel.querySelector("#related-panel");
  let activeLink;
  function select(key) {
    const selected = selectionForForeignKey(key);
    for (const element of panel.querySelectorAll("[data-column]")) {
      element.classList.toggle("is-related", selected?.keys.includes(element.dataset.column) ?? false);
      if (element.dataset.fk) element.setAttribute("aria-pressed", String(element.dataset.fk === key));
    }
    for (const element of panel.querySelectorAll("[data-edge]")) {
      element.classList.toggle("is-related", element.dataset.edge === selected?.edge);
    }
    const link = selected && diagramLinks.find(candidate => candidate.id === selected.edge);
    activeLink = link;
    browse.disabled = !activeLink;
    relatedPanel.hidden = true;
    relatedPanel.replaceChildren();
    status.textContent = link ? `${link.from} references ${link.to} · ${link.kind} (parent → child)` :
      "Select a foreign key (FK) to trace its connection.";
  }
  panel.addEventListener("click", event => {
    const key = event.target.closest("[data-fk]")?.dataset.fk;
    if (key) select(key);
    else if (event.target.closest("#clear-relationship")) select("");
    else if (event.target.closest("#browse-related") && activeLink) {
      relatedPanel.hidden = false;
      showRelatedRows(relatedPanel, activeLink, "parent");
      relatedPanel.querySelector("#related-source").focus();
    }
  });
  panel.addEventListener("keydown", event => {
    if (event.key === "Escape") select("");
  });
  panel.querySelector("#diagram-table-picker").addEventListener("change", event => {
    const card = [...panel.querySelectorAll(".diagram-table")].find(table => table.getAttribute("aria-label") === event.target.value);
    card?.scrollIntoView({ block: "nearest", inline: "center" });
  });
}
