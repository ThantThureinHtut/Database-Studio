# SQL Assistant

Open **Query → SQL Assistant** or choose the sparkle button near Search. Press Command–Shift–I on macOS or Ctrl–Shift–I on Windows and Linux. A second press closes the right pane and clears the conversation. Use a Local / Test connection. On the welcome screen the target is a new SQLite file. Production profiles block the assistant.

## Chat and MCP tabs

The pencil in the header starts a new chat and clears both tabs. Use Expand to fill the workspace and Restore to return to the side panel. The book opens the full [offline guide](desktop-guide.md) at the active topic. Escape returns to your draft. Switching between Chat and MCP preserves their separate inputs.

Choose **+** in the message box or press Command–/ on Mac or Ctrl–/ on Windows and Linux to search tasks and references. Type `/` at the start for commands or `@` before a name to filter references. Up and Down move between choices. Enter inserts the highlighted option. Escape closes the list. Click a reference chip to remove it. Use Undo to restore the text.

The mode menu explains each choice. Click the model to search the list or open AI providers. Check the database and engine under the message box before sending. The model receives only the references shown in the reviewed request. Choosing a command or reference never sends a request.

## Set up a provider

1. Open **Settings → AI providers**. Choose **Use** beside OpenAI, Claude or Gemini. Paste the corresponding key in its masked field, click **Save**, then **Close**. Save requests the model list for the active provider using that key. Account access, charges and provider retention policies apply. Use synthetic examples for testing. A provider error does not trigger a retry or a switch to another provider.
2. Keys stay in memory for this workbench session. Choose **Remove key → Save** to forget a key. To replace it, enter a new one. **Cancel** discards unsaved settings. Saving a key or switching the provider clears chat and stops pending work. Keys are excluded from the workspace file, prompts, error messages and MCP config. The app blocks some recognizable key mix-ups. Always check the destination.
3. In **Chat** click **Choose model**, search by model ID and select an entry. A single compatible result is selected automatically. Type a question. Use the **Check prompt** arrow to see the exact request and references. **Send** shares this request, the engine and fixed instructions with the selected provider. Keep passwords, private names, connection URLs and real data out of the prompt. Secret checks are a partial safeguard.

## Models and thinking

DataStudio requests the [OpenAI](https://developers.openai.com/api/reference/resources/models/methods/list), [Claude](https://platform.claude.com/docs/en/api/models/list) or [Gemini](https://ai.google.dev/api/models) list and filters it for text generation. You can search by ID and use **Refresh** after an access change. Refresh clears the selection and thinking level. Lists can include models your project cannot run. No paid generation is used to probe access. Check permissions or billing if a listed model rejects your request.

**Thinking** appears below the composer for recognized models with adjustable effort. **Default** omits the override. Choose **Low**, **Medium** or **High** when offered. Higher levels can use more tokens and time. The setting controls [OpenAI reasoning](https://developers.openai.com/api/docs/guides/reasoning), [Claude effort](https://platform.claude.com/docs/en/build-with-claude/effort) or [Gemini thinking](https://ai.google.dev/gemini-api/docs/thinking). Switching models restores Default.

## Choose a mode

| Mode | What happens |
| --- | --- |
| Ask for approval (default) | Check the outgoing prompt, then choose Send. Inspect any write plan separately. |
| Approve for me | Send goes straight to draft generation for prompts without references. References still require a check. Every write still needs approval. |

Use the square **Stop** button to cancel waiting. A provider may already have received the request. **New chat** clears both tabs and returns to Ask for approval. The pane keeps up to eight recent drafts across Chat and MCP. It does not send conversation history automatically or save it to disk.

## Choose a task and context

| Input | Example or effect |
| --- | --- |
| /plan | Advice only. Action replies are rejected. `/plan Design a small shop with products, customers and orders` |
| /query or /sql | Read drafts or advice only. Change proposals are rejected. `/query Show the first ten customer names` |
| /build | `/build Create a shop database with customers and products. Each needs an integer id and a text name.` |
| /help | Advice only. `/help How do I create a query folder?` |
| @database | Include the selected database label, or the connection label for SQLite. |
| @file | Include the open query filename only. File contents and full paths stay local. |
| @ picker | Select a table, collection, folder or query file by name. The picker uses loaded metadata only. A folder shares its label without listing its contents. |
| @schema.table | Choose an entry from cached SQL metadata. Include up to 16 visible column names. |
| @last | Include the previous short Chat draft for a follow-up. External MCP drafts are excluded. |

Type `@` to see available references. Only short, simple names are eligible. Use up to four references and 2,000 bytes of prompt text. The complete request is limited to 6,000 bytes plus fixed, engine-specific rules. References add context. Switch the connection in DataStudio to change the target. Reopen the assistant after switching. Check names in each draft because the model can invent objects.

DataStudio checks your text and each selected reference before creating the request. It blocks known session keys, common credential assignments, connection URLs and hidden direction controls. These checks cannot recognize every secret. Review every field before sending. Keep real records, tokens and passwords out of chat.

## Plan a change

1. Inspect the draft before copying or applying it. The assistant does not overwrite the editor, run a query or create folders. To keep a query, right-click **Query Files → New Query File**, open the file and paste the draft. Run uses normal editor policy.
2. A SQL read draft supports a simple single-table SELECT with an optional comparison, order and limit. MongoDB proposals use a JSON find with 1–16 fields and a limit of 1–100. Redis uses GET or TYPE with an example key. Both non-SQL engines are preview-only. Use **Inspect plan** for a supported change.
3. For a new SQLite file, inspect the proposed tables, choose a new .sqlite, .db or .sqlite3 path, verify the path and statements, type the filename including its extension and click **Apply**. Open the file with **Open a SQLite file**. One plan can create up to eight simple tables. An existing file blocks creation.
4. For a table on an existing connection, enable **Reviewed CREATE** on a supported Local / Test profile. Choose **Review** and check the target and SQL in the normal creation dialog before choosing **Create**. This works on supported PostgreSQL, MySQL, SQL Server and SQLite connections. Include an explicit schema for PostgreSQL and SQL Server, such as `sales.orders`. A server database plan previews CREATE DATABASE with the table definitions commented out. DataStudio cannot provision the server database. Review individual tables on a matching database connection. Each table has its own approval and can commit independently.
5. For a single SQLite row or a new column, enable **Reviewed CREATE** and then **Assistant edits → Review each** on a live Local / Test SQLite profile on macOS or Linux. Both permissions start off and last for this session. A typical request is “Update the name column of one customer in customers.” Enter local values in the exact order displayed. For one name, enter `[7, "Sam"]`. For a delete, enter just `[7]`. These values stay in the app. Review the file, SQL template and full before and after row. Type the exact phrase, such as `UPDATE customers`, and click **Apply**. After a commit, reopen any affected data grids.
6. To add a nullable column, try “Add a TEXT column called city to customers.” Check the column name and type, then type `ALTER customers` and click **Apply**.

## Safety limits

Use a backup and an isolated development file. The row editor accepts simple tables with an INTEGER primary key named id, up to 16 other INTEGER or TEXT fields, and short ASCII identifiers. Text values are limited to 512 bytes each. The local list accepts JSON integers, quoted text and null. Omitted insert fields become null, subject to constraints. The editor rejects unsupported definitions, custom indexes, defaults, triggers, virtual tables and foreign key schemas. The last three checks cover the whole file. Bulk changes, dropping objects, arbitrary SQL execution and server administration are outside this interface. Other SQL engines show row and column templates only.

The review expires after two minutes for SQLite edits and live table creation. Each SQLite edit consumes its review once. The app takes a writer lock, checks the file identity, schema and complete original row again, binds the local values, and verifies the result before commit. A conflict requires a fresh review. For an unknown outcome, reconnect and inspect the file before deciding what to do. No automatic retry runs.

## Connect an MCP client

Open **Settings → MCP → Copy configuration** for the installed app. Configure a local stdio server using the installed executable and the argument `--mcp`. A client that accepts JSON configuration can use the following macOS example. Adjust the path to the actual install location.

```json
{
  "mcpServers": {
    "datastudio": {
      "command": "/Applications/DataStudio.app/Contents/MacOS/datastudio",
      "args": ["--mcp"]
    }
  }
}
```

The server runs without a DataStudio API key. The client uses its own model. It can call `get_rules` to learn the supported shapes and `preview_plan` to check one proposal. Dialects are `sqlite`, `postgres`, `mysql`, `sqlserver`, `mongodb` and `redis`. For example, send the following arguments to `preview_plan`.

```json
{"dialect":"sqlite","plan":{"op":"update","table":"customers","columns":["name"]}}
```

Paste just the inner plan object in **SQL Assistant → MCP** and choose **Import** to review it locally. On macOS and Linux, **Receive** opens a private local socket for one proposal for two minutes. Give the displayed code to your client and ask it to call `request_review` with the same arguments plus a `code` field. Both processes need the same local temporary directory. The desktop checks the dialect and parses the proposal again. The server can neither read a connection nor approve a change. Only the user enters row values and confirms in the app. Closing the pane cancels a waiting request. On Windows use the JSON import route.

## Editor assistance

Rust handles keyword spelling, syntax guidance, table and column names and JOIN clauses while you type. Use Control–Space for suggestions, Return to accept and Escape to dismiss. On SQLite, PostgreSQL, MySQL or SQL Server, after the catalog loads, type `SELECT * FROM orders o JOIN ` and look for an entry marked **Foreign key**. It uses an explicit single-column reference with both columns visible. Composite keys and missing referenced column names are skipped. Server suggestions use up to 512 same-schema foreign keys and a bounded column snapshot. Availability depends on metadata permissions. MongoDB offers JSON properties and Redis offers GET and TYPE. Choose a suggestion to accept a spelling correction. Editor suggestions never call a provider.

## Verification and rollback

Run `make check`, `bash tests/sql-security/run.sh`, `python3 tests/nosql-security/run.py` and the platform packaging checks. Provider tests use offline synthetic responses. Test real provider access separately on eligible accounts with synthetic prompts. For a no-key check, import `{"op":"create_database","name":"shop","tables":["CREATE TABLE products (id INTEGER PRIMARY KEY, name TEXT)"]}` from the welcome screen. Use Inspect plan, check the SQL and cancel before choosing a file.

To stop using AI, clear the provider keys, close the assistant and remove the local server entry from the AI client. No model, key database or persistent chat store needs removal. Reinstall the previous build for a software rollback. This cannot reverse database changes. Use backups for data recovery.
