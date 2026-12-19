# Connection profile editor

## Research decisions

DataGrip's field editor constructs a JDBC URL. Its URL-only mode accepts a driver-specific URL, and the documentation warns that the URL can appear in logs and settings. DataStudio keeps the convenience of two input modes. A native adapter parses a supported address to a typed endpoint, and immediately discards raw URL input after normalization. Show the effective host, port and database before saving. Credential-bearing URLs, unknown options and conflicting inputs fail validation. The HTML demo accepts a limited single-host URI syntax. JDBC, named-instance discovery, MongoDB SRV and multi-host forms need dedicated parsers and fixture tests before exposure. [JetBrains connection dialog](https://www.jetbrains.com/help/datagrip/data-sources-and-drivers-dialog.html)

Microsoft documents login, socket, cancellation and query timeouts separately. Authentication schemes, bulk-copy flags and certificate options depend on driver and version. Populate the Advanced view from a reviewed adapter descriptor containing key, type, unit, bounds, default, sensitivity and platform support. Show effective values and explain whether they come from policy, adapter or profile. Route secrets to the vault. Reject duplicate settings after normalization. Exclude JVM flags, arbitrary callbacks, startup commands and unbounded buffers from the native v1 catalog. [Microsoft driver properties](https://learn.microsoft.com/en-us/sql/connect/jdbc/setting-the-connection-properties)

SSH port forwarding can change the local socket address. The transport service must retain both the socket target and the original database hostname. Verify the gateway host key first, bind an ephemeral loopback port, then authenticate the database certificate against its intended hostname before sending database credentials. Abort if the driver cannot preserve that distinction. Tear down the tunnel on cancellation, timeout or last lease release. [DBeaver SSH configuration](https://dbeaver.com/docs/dbeaver/SSH-Configuration/)

## Profile lifecycle

| Action | Owner and effect |
|---|---|
| Open editor | The editor clones the saved profile into a draft with a revision number. The active session remains independent. Name, optional accent and comment are display metadata. Environment is always shown as text. |
| Change engine | Adapter registry supplies compatible address, authentication and namespace controls. Clear incompatible overrides and cached test results. SQLite uses a path, Redis uses keyspace scope and MongoDB uses database and collection scope. |
| Test connection | Policy validates the draft. A cancellable probe gets a short-lived vault lease, opens a disposable connection, checks identity and capabilities, and closes it. No startup hooks, writes or full catalog scan. Bind feedback to the draft revision and ignore late results. |
| Apply | Atomically save a validated profile against its previous revision. Report edit conflicts. A connection-changing edit marks existing sessions for explicit reconnect, and invalidates outstanding approvals. An open transaction must be settled before replacing its session. |
| Save and close | Same validation and save path as Apply, then close on success. Cancel discards edits made since the last successful Apply. |
| Save as template | Copy only portable settings from an explicit allowlist. Exclude usernames, hosts, paths, free-text notes, vault references and credentials by default. |

### Authentication and diagnostics

Ask each time retains a secret only for the current authentication attempt. Session retention ends at disconnect. Process retention ends at quit. Remember on this Mac stores a Keychain reference under the profile identity. Downgrading persistence must remove the previous persistent item after a successful profile update. Resolve partial vault/profile failures by keeping the last usable revision and cleaning orphan entries. No retention option may serialize a password into the profile. [Apple Keychain services](https://developer.apple.com/documentation/security/keychain-services)

A connection test returns the stage, a typed error, elapsed time and a safe hint. Distinguish bad input, DNS, TCP, SSH host key, TLS, authentication, permission and timeout. For the localhost:1433 failure in image 08, confirm the resolved host and listening TCP port before suggesting a credential change. Display allowlisted error fields across every editor section. Never echo an entire driver exception or DSN.

### Session and catalog settings

Dedicated console sessions preserve transaction state. Auto-commit changes transaction behavior only for an already authorized operation. Idle timeout must exclude active transactions and in-flight statements. Keep-alive is opt-in, uses a bounded adapter probe, and cannot reset the user-idle timer. Disable arbitrary pre-connect tasks and automatic SQL hooks in v1. Session presets may contain approved typed settings.

Initially select the default namespace. Fetch children lazily with a bounded page and a cancellable request. Cache by profile generation, role and catalog. Search and object filters control display, while database permissions control access. Warn on stale DDL and revalidate the schema fingerprint before execution. Scope changes cancel obsolete fetches. Catalog synchronization and periodic refresh should pause while the profile is disconnected.

## Delivery and acceptance

The browser prototype demonstrates five sections, a field/URL switch, per-engine defaults, conditional tunnel and scope fields, input validation, environment selection and an in-memory profile. **Check settings** validates syntax only. It accepts sample settings and never requests a real password. Password handling, route and scope are design choices without live effects in the demo.

Native delivery order is descriptor and profile codec, then vault and disposable probe, then sessions and scoped introspection. Add SSH, mutual TLS, templates and advanced properties only after their adapters pass fixture tests. Test invalid and expired certificates, gateway key changes, stale probe completions, cancel/Apply conflicts, retention downgrade, inaccessible namespaces and unsupported authentication. Check keyboard order, focus return and diagnostic announcements in both appearances. Security and QA approve each enabled adapter independently.

## Verify the GPUI connection dialog

**New connection** and **Connection settings** open in a centered card up to 896 × 584 points. The settings and engine list fill the card beneath its title. The form scrolls while the footer stays at the bottom. Short windows scroll the header with the form. On narrow layouts the buttons shrink together and the test label shortens to **Test**. Live mode shows only the supported endpoint controls. Field names line up with the first control. Plain text values use the same row height as inputs and buttons. Resize the window with the dialog open and check that the footer stays reachable.

When there is room, the rail contains six engines. In a narrow or short window the header keeps the engine picker available across sections. Hover over an engine, move away, and then click a different one. Check that the endpoint fields, default port or file, and effective target follow the selected engine. Use Up and Down in the wide engine rail to move keyboard focus, then Enter to apply the focused engine.

In Endpoint, check **Workspace folder** with a long path. The text shortens to leave space for **Browse…**. Hover over the path to read it in full. In a compact form the button sits below the path. Open the chooser with the mouse and the keyboard, then cancel and check that the path stays the same. A live SQLite connection shows its full database path in the target preview and in the CREATE review.

Run **Test connection** in Demo with a valid sample profile and try it again with an invalid port. The test report stays above the footer actions across tabs. In **Transport**, select a simulated failure such as **Certificate trust**, run the check and verify the failure stage, reason, suggested fix and elapsed time. The report wraps at 13 points and scrolls for longer messages. **Copy test details** copies the whole report, including any text below the visible area. All network diagnostics come from typed errors. Exclude driver messages, profile names, addresses, paths, passwords and connection URLs. Validation takes focus to the first invalid field. Changing the engine clears the old test result.

In **Live**, use **Test connection** with a disposable server or SQLite file. It opens and closes a temporary connection, checks a small amount of catalog metadata, and leaves profile storage untouched. Verify that the username, password, host, or file changes clear any prior result. Test a refused port, an untrusted certificate, a rejected login, and a valid connection. Use **Cancel test** during a slow connection and verify the form stays open.

Driver limits open as a collapsed list. Select a limit to show its details and select it again to collapse it. Validation expands the relevant limit automatically.

## Verify the WebKit connection setup

Choose **New connection**, or open **Connection properties** from an existing demo profile. The dialog uses one full-width form at every window size. Choose from the six engines in the Endpoint selector. Profile name and endpoint fields share one label column, with Host and Port on the same row. The footer stays available while the form scrolls.

- Switch between a network engine and SQLite. Check that the address fields or sample file path appear for the selected engine.
- Try **Fields** and **URL only**. Use **Check settings** with an invalid port or a sample URL. Check that a validation error focuses the right field and leaves the workspace unopened.
- Change the environment in an existing profile and cancel. Reopen the editor to check that the saved settings stayed intact.
- Run the [bundled Mac checks](native-ui.md#webkit-preview-verification) with synthetic settings.
