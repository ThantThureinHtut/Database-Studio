# DataStudio UI preview

Open `target/macos/DataStudio.app` or run `prototype/index.html` in Dia. See the [macOS build guide](native-ui.md). Start with **New connection → Open workspace**. The workbench uses synthetic fixtures and runs offline. Reloading clears the preview session.

| Section | Interactions |
|---|---|
| Explorer | Add and switch demo profiles, collapse the tree, reconnect, and use connection, object, and record menus. |
| Connection profile | Endpoint, Session, Transport, Catalog, Driver limits, and an explicit settings check. SQLite requests a sample path. The check validates sample fields locally. |
| Query workspace | Engine-specific sample text, editor tabs, separate Save file and Run actions, selected-text runs, cancellation, and a bounded results viewport. |
| SQL schema and rows | Create database or SQLite file preview, create or edit table structure, type picker, add and remove columns, key and nullability choices, and row add/edit/delete reviews. |
| MongoDB | Collection creation review, document fixture browser, typed field input, JSON edit and inspection, and deletion review. |
| Redis | Keyspace, native commands, String/Hash/List/Set entry, editing, inspection, and deletion review. |
| Relationships | Relational fixture graph, key highlighting, table search and related rows in both directions. |
| Query converter | SQL preview with source and target, explicit mapping confirmation for MongoDB, unsupported syntax feedback, and a copy action. |
| Seed Studio | Local relational profiles, provider picker, schema preview, single or related tables, synthetic rows and seed-plan review. |
| Operation outcomes | Sample messages for blocked, conflict, committed, rolled back, partial, and unknown outcomes. |
| Appearance | System, light, and dark modes. |

```mermaid
flowchart TB
    W["Demo workbench"] --> E["Explorer and profiles"]
    W --> Q["Query and fixtures"]
    W --> S["Forms and reviews"]
    W --> T["Converter and seed previews"]
    Q --> R["Bounded results"]
    S --> D["Target and confirmation"]
```

## UI decisions

The explorer keeps object-specific actions in short menus. Right-click and Shift+F10 reach the same action list, with Escape returning to its trigger. The shell uses a collapsible explorer, a compact tab strip, and a results panel below the query editor. The connection dialog uses a full-width form with a compact section bar, aligned labels and inputs, an Engine selector inside Endpoint, and a fixed action footer. The WebKit styles are split between the shared workspace stylesheet and the connection dialog stylesheet. [Apple macOS design](https://developer.apple.com/design/human-interface-guidelines/designing-for-macos) · [VS Code context menus](https://code.visualstudio.com/api/ux-guidelines/context-menus)

Reviews show the profile, engine, environment, and object before showing proposed changes. Destructive reviews start on Cancel and require exact text before finishing the preview. The query toolbar separates running from saving and shows the target beside the editor. [WAI modal dialogs](https://www.w3.org/WAI/ARIA/apg/patterns/dialog-modal/) · [DataGrip query execution](https://www.jetbrains.com/help/datagrip/query-execution.html)

## Verification

The signed macOS build passed 57 checks in its bundled WebKit view. The Node suite passed 12 checks. The optional external browser launcher timed out on this Mac, so the interaction scenario was verified in system WebKit. [Native build and verification](native-ui.md#webkit-preview-verification)

- `node --test tests/prototype.test.cjs` runs unit and fixture checks. The optional headless scenario uses the executable set in `DATASTUDIO_BROWSER`.
- `node tests/studio.browser.cjs` prints a local test-page URL. Open it in Dia to see the browser integration result.
- See [the native release checks](desktop-workbench.md#platform-release-matrix) for VoiceOver, Windows, native rendering and performance qualification.

## Scope and rollback

This pass changes presentation and demo event handling. It adds no database driver, provider SDK, credentials flow, network calls or shared backend interface. Operation reviews and outcome examples are simulated. Type catalogs and conversion rules keep their documented fixture limits.

The optional macOS preview uses AppKit and system WebKit. Build it with --webkit.

The signed app bundles the same HTML, CSS, and JavaScript as the browser preview. See the [build guide](native-ui.md) for packaging and verification.
