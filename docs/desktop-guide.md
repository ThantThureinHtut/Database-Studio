# Workspace

## Get started

Try the sample workspace to explore tables and run a query without connecting to a server.

1. Choose Try sample data on the welcome screen. To start from an open workspace, choose New connection and select Demo.
2. Pick an engine and give the connection a short name, such as Shop demo. Choose Open demo workspace.
3. Expand the connection, then the database or schema in Database Explorer. Double-click a table or collection to see its data.
4. Expand Query Files and open the sample file. For SQL, highlight the statement and choose Run.

### Find your way around
Use the connection name at the top to switch workspaces. The center toolbar opens Database Explorer, Query Files and Database Output. Quick Open searches across connections.

Open Workspace tools (…) for commands and their keyboard shortcuts. Choose Reset width from the Explorer (…) menu to restore the panel size. In a detached tab, Documentation and Quick Open bring the main window forward. Database Output stays with the query you ran.

### Return to work
Use Back to workspace or press Escape. Your open tabs and draft stay in place. Press F1 to reopen Documentation.

## Connect a database

Use a separate connection for each environment. Give production connections a read-only database account.

1. Choose New connection. Select Live and your database engine.
2. For a server, fill in the host, port, database and sign-in details. For SQLite, choose Open a SQLite file and select an existing file.
3. Keep Read only for browsing. If a server uses a private certificate authority, select its public CA certificate.
4. Choose Test connection. Check the server identity and permissions, then choose Connect.

### Find tables and database objects
Expand a SQL Server database to see each visible schema and Database Objects. For tables, open dbo → tables or the schema that owns your table. Database Objects contains database-level metadata such as filegroups. Server Objects and Query Files belong to the connection. SQLite opens directly to main.

Right-click a row or press Shift–F10 to see its actions. Press F4 on a folder to expand it or move to its first visible child. Use the arrows to move between rows.

### Missing objects
Right-click the connection and choose Refresh. Check the selected database, schema, catalog scope and account permissions. A restricted account may see only part of a database.

## Files and folders

Each connection has a Query Files folder. Saving a file stores the query text. Running the query is a separate action.

1. Right-click Query Files and choose New → Folder. Enter a name such as Reports.
2. Right-click that folder, choose New → Query File and enter a name. DataStudio adds the engine’s file extension when needed.
3. Double-click the file to open it. Use Save Query File to save edits or Export SQL File to write a copy.

### Restore a file
After a deletion, open the Query Files menu and choose Undo Delete when available. If a file changed outside DataStudio, compare your draft with the disk copy before reloading.

## Tabs and layout

Use separate tabs for queries, objects and results. You can keep two views side by side.

1. Open a tab’s menu. Choose Split Right or Split Down to create a second pane.
2. Drag the divider to resize the panes. Double-click it to restore the default split.
3. Choose Configure Editor Tabs to adjust title length, icons and pinned tabs. Use bookmarks to find frequently used tabs.

### Close safely
If an edit is unfinished, choose Save to keep it or Cancel to leave the tab open. Don’t Save discards the pending change.

## Themes and settings

Open Settings in the main toolbar. Changes stay in the dialog until you choose Save.

### Appearance
In Themes, select Whole app or SQL text only. Search for a theme and check the preview. In SQL Editor, adjust type size, spacing and line highlighting.

### Workspace
Choose which toolbar shortcuts to show. In Queries, choose where Database Output opens and whether running a query opens it automatically.

### Restore defaults
Use the reset action on a page for that section. Check pending changes before saving. Close or cancel to keep the last saved settings.

## Keyboard shortcuts

These shortcuts follow the current platform. Use them in the workspace after closing Documentation.

### More keys
In an editor, Control + Space opens suggestions. Use the arrow keys to select an item, Enter to accept and Escape to dismiss.
In Explorer, use the arrow keys to move around, Return to open and Shift + F10 for actions. F2 renames supported items. With Explorer focused, Command + Shift + J creates a query file. Command + O opens an existing file. Use Control outside macOS.
In a query, F8 moves to the next problem. In the results grid, use Find to search the current page.

# Database work

## Choose a query target

On a live PostgreSQL, SQL Server or MySQL connection, click the number beside the server. Check the databases to show and choose Apply. You can see up to six, including the default. Click a database count to choose its schemas on PostgreSQL or SQL Server. SQL Server system schemas are for browsing only. Expand virtual views and open sessions to see a count from the last refresh.

Open your SQL file. Use the database button on the right of the query toolbar to choose a database and schema for this tab. MySQL needs only a database. Check this button before Run or Preview SQL. Opening a different Explorer folder leaves the target unchanged.

Default uses the connection settings for reads. Choose an explicit target before creating a table or view with SQL. If a location becomes unavailable or you reconnect, choose it again. A conflicting name in the SQL stops the request.

## Create a database or schema

Connect in Local / Test with Reviewed CREATE enabled. Right-click the connection and choose New → Database. For a schema, right-click its database and choose New → Schema. Enter a single name, choose Review, and check the server, database and SQL before choosing Create. Your account needs permission. New objects do not change the target of an open query.

## Create a table

Use the table designer for SQLite, PostgreSQL, MySQL or SQL Server. Try your design with sample data before creating it in a live database.

1. Select the connection and check the database and schema. For a live connection, use Local / Test and enable Reviewed CREATE for this session.
2. Right-click the destination Tables folder. Choose New → Create table.
3. Enter a table name. Use the + row to add a column, then press Tab to choose its type. Check the primary key and which fields allow nulls.
4. Choose Review create. Verify the connection, destination, column names and SQL. Choose Create only if everything is correct.

### Example
For a small products table, use an integer primary key named id and a required name. You can also highlight one supported statement in a query file and choose Run to open review.
```sql
CREATE TABLE products (
    id INTEGER PRIMARY KEY,
    name VARCHAR(100) NOT NULL
);
```
### Check the result
Refresh the connection and expand tables in the target schema. If the outcome is uncertain, inspect the database before trying again.

## Columns and rows

On an editable demo table, review structure and row changes before saving. Live connections have separate permissions.

### Change columns
1. Open the table and choose Structure → Edit columns.
2. Edit a name, data type or Allow nulls. Use the + row to add a field.
3. Choose Review changes. Confirm the proposed fields and check that existing values still fit.

### Edit sample data
Open Data on a writable demo table. Edit a cell or add a row. Check pending edits before saving. For a deletion, verify the selected row and review the affected data.

### Live edits
Production connections stay read-only. For supported SQLite edits, see Review AI changes. A successful commit may require a backup to undo.

## Explore relationships

Choose ER diagram in the SQL editor or right-click the connection and choose Diagrams → Relationships.

1. Click a table and follow each colored line between the matching keys. Two lines with the same color can be parts of one composite key. Click a key or a line to isolate a relationship. Shift-click to add or remove another selection. Press Escape on the canvas to clear.
2. Open Details for the exact key pairs. PK means primary key and FK means foreign key. At either end of a line, a circle allows zero, a bar means one and a fork means many. A circle and fork together mean zero or more.
3. Type a table, column or key name. Click a suggestion or use the arrow keys and Enter to jump to it. Shift–Enter adds a match to the selection.
4. Drag a table header to move it. Drag empty space to pan. Use + and − to zoom. Keys only hides ordinary fields. Reset layout arranges the tables again.

A missing line means no complete foreign key was loaded. Two columns with similar names may have no declared relationship.

## Preview SQL

To try it with sample data, open a query in a SQL demo and click Examples. Choose Four tables · composite key and click a JOIN line to see its rows. Choose Final result to compare the four orders. Try Recursive CTE and UNION ALL next. The UPDATE and DELETE examples count two matches and one match respectively. The examples use fixed sample rows and leave your editor unchanged.

Choose Preview SQL to inspect a statement locally without running it. Highlight one statement in a longer script. With nothing selected, Preview SQL reads the whole editor.

Check the connection name above the diagram. Choose Load rows for a read-only result grid, or Load sample rows in a demo. Switch between Diagram and Rows. Refresh reads again. Close Preview to discard the result. You can see up to 256 rows. Limited preview means some rows or values did not fit.

### Follow a left join
```sql
SELECT c.name, o.total
FROM customers AS c
LEFT JOIN orders AS o ON o.customer_id = c.id
WHERE c.region = 'West';
```
Each order produces one row for its customer in the West. A customer in the West with no orders still gets one row with a NULL total.

In Data flow, follow the line between o.customer_id and c.id. The columns c.name and o.total supply the result. The filter uses c.region. Choose Used only to hide other columns. A solid relationship line means the loaded schema has a matching foreign key. A dashed line shows an SQL comparison.

### Trace a common table expression
```sql
WITH totals AS (
  SELECT customer_id, SUM(total) AS paid
  FROM orders
  GROUP BY customer_id
)
SELECT c.name, t.paid
FROM customers c
JOIN totals t ON t.customer_id = c.id
WHERE t.paid > 100
ORDER BY t.paid DESC;
```
The first SELECT groups orders by customer and calls the sum paid. The second joins totals to customers, keeps sums above 100 and sorts the largest first. Follow the arrows to Result to check which fields are returned. Click a colored heading to locate its table or query result. A SELECT inside another SELECT also appears as a separate step when supported. Preview shows logical dependencies. The database decides the actual execution order.

### Follow a query through several steps

Click the **totals** heading inside the diagram to see the grouped rows. Click its **JOIN** badge to see which customers matched, including rows the later filter may remove. Choose **Final result** to apply the rest of the query. Each click requests a fresh read. The same controls work for nested SELECTs and individual UNION branches. Choose **Rows** beside a numbered step to go straight to that result. You can switch back to Diagram without another read. SQL Server, MySQL and PostgreSQL support chained CTEs, derived tables, correlated subqueries, grouped totals and joins on multiple keys. Use aliases for calculated columns. Preview keeps the original inner row limits and displays up to 256 final rows.

UNION matches columns by position and removes duplicates. UNION ALL keeps duplicate rows. For window calculations, follow the highlighted value, partition and sort columns. The window ORDER BY controls the calculation. The final ORDER BY controls the grid order.

Try this read in a PostgreSQL or MySQL preview. For SQL Server, change WITH RECURSIVE to WITH.

```sql
WITH RECURSIVE seq(n) AS (
  SELECT 1
  UNION ALL
  SELECT n + 1 FROM seq WHERE n < 4
)
SELECT n, SUM(n) OVER (ORDER BY n) AS running
FROM seq ORDER BY n;
```

The anchor starts at 1. The recursive step adds 1 until it reaches 4. The returning arrow shows where the next step gets its input. Load rows shows running totals of 1, 3, 6 and 10. Always check the stopping condition. A read can still take time or reach a server limit.

Nested WITH definitions keep their local names. SQL Server preview moves independent definitions into a single WITH list. Your original SQL stays in the editor. SQL Server needs the flat form when used outside preview.

### Check changes

In read-only mode, for an UPDATE or DELETE, check the target and WHERE filter. Choose Count matches to read the number of matching rows without applying the change. Without WHERE this counts the whole visible table. The count is current when read. Later edits, triggers, permissions and values that already match can change the final outcome.

For counts, use one table with text or integer filters or a NULL check.

### Try the SQL Preview test workspace

Use the [sample launcher and query guide](../tests/sql-preview/README.md) on macOS. It opens separate local PostgreSQL, MySQL and SQL Server profiles with matching tables in two databases. The examples include expected results, diagram steps and changes you can review or cancel.

### Insert, update or delete rows

1. Connect to a live Local / Test database. Set SQL row changes to Review each for this session. Leave Create objects blocked unless you also need to create tables.
2. Choose the database and schema on the query tab. SQLite uses the connected file and main. MySQL uses the database as the schema.
3. Highlight one statement. Choose Run to check its rows, or Preview SQL and then Check affected rows. Neither action writes data.
4. Verify the database, schema, table, affected count and Before and After values. An unchanged row stays as it is. Generated means the database assigns a key on insert.
5. Choose Cancel to leave the data alone. To save, use the Confirm button for that operation. Type the exact table name first for deletes, multiple rows or a missing WHERE filter. If the check expires or the rows change, review again.

For a table named items with an integer primary key and an integer qty, select one line at a time.

```sql
INSERT INTO items (id, qty) VALUES (7, 10);
UPDATE items SET qty = 12 WHERE id = 7;
DELETE FROM items WHERE id = 7;
```

Use a table with a primary key and up to 32 integer or text columns. Server tables can also contain fixed decimal columns. For VALUES, use simple text, integer or NULL values. Each review covers up to 100 rows. Tables with unsupported side effects are blocked. Production stays read-only. If the outcome is unknown, reconnect and verify the data before doing anything else.

### Copy or change rows with a join

Use the same review steps on PostgreSQL, MySQL and SQL Server. Keep all tables in the chosen database and schema. Check **Target table** for the destination and **Read from** for the source tables. The grid shows the destination rows. A dash means the row does not exist on that side. NULL is a database value.

For example, suppose items and incoming both have integer columns id and qty. Choose one statement at a time. This example copies new rows with IDs above 100.

```sql
INSERT INTO items (id, qty)
SELECT s.id, s.qty FROM incoming s WHERE s.id > 100;
```

These examples copy the new quantity into existing rows, or remove items with zero incoming quantity. Use the syntax for your server.

```sql
-- PostgreSQL
UPDATE items i SET qty = s.qty FROM incoming s WHERE i.id = s.id;
DELETE FROM items i USING incoming s WHERE i.id = s.id AND s.qty = 0;

-- MySQL
UPDATE items i JOIN incoming s ON i.id = s.id SET i.qty = s.qty;
DELETE i FROM items i JOIN incoming s ON i.id = s.id WHERE s.qty = 0;

-- SQL Server
UPDATE i SET qty = s.qty FROM items i JOIN incoming s ON i.id = s.id;
DELETE i FROM items i JOIN incoming s ON i.id = s.id WHERE s.qty = 0;
```

#### Review outer joins and calculations

Select one statement, choose **SQL Preview** and click **Check affected rows**. Compare **Before** with **After** and check the target before confirming. An unchanged update counts as matched and adds nothing to the affected count. Cancel closes the review without writing.

LEFT JOIN keeps unmatched rows on the left. RIGHT JOIN keeps them on the right. The missing side has NULL values. An update or delete needs an existing target row. For example, copy only incoming rows missing from items and double their quantities.

```sql
INSERT INTO items (id, qty)
SELECT s.id, s.qty * 2
FROM items i RIGHT JOIN incoming s ON i.id = s.id
WHERE i.id IS NULL;
```

To add incoming stock while leaving other quantities unchanged, use the version for your server. On PostgreSQL, link the target to the joined source with WHERE.

```sql
-- PostgreSQL
UPDATE items i SET qty = i.qty + COALESCE(s.qty, 0)
FROM items a LEFT JOIN incoming s ON a.id = s.id
WHERE i.id = a.id;

-- MySQL
UPDATE items i LEFT JOIN incoming s ON i.id = s.id
SET i.qty = i.qty + COALESCE(s.qty, 0);

-- SQL Server
UPDATE i SET qty = i.qty + COALESCE(s.qty, 0)
FROM items i LEFT JOIN incoming s ON i.id = s.id;
```

Calculations can also decide which rows to delete. For example, preview items where twice the quantity is below ten.

```sql
DELETE FROM items WHERE qty * 2 < 10;
```

Use arithmetic, parentheses, COALESCE, NULLIF, ABS, ROUND, UPPER, LOWER, CONCAT or a single CASE WHEN comparison. Use fixed decimal columns for money. Division and rounding follow the connected engine. Custom functions, subqueries in calculations and FULL JOIN are blocked.

Connect each join with a column equality. Combine conditions with AND. Up to 100 matches can be reviewed, including duplicates. Several matches for one update block confirmation. Deletes count each target once. If a match changes before confirmation, review the query again.

## Run a query

SQL runs only the selected text. Check the connection and engine beside your query before running it.

1. Open a query file for the intended connection.
2. Highlight a complete statement. To run the whole file, select all its text.
3. Choose Run. Read Results for returned rows or Output for a problem and its location.

### Try a read
This example assumes a products table with id and name columns.
```sql
SELECT id, name
FROM products
ORDER BY name;
```
### If Run is disabled
Select a complete statement, fix red syntax errors and check connection permissions. Use Control + Space for local suggestions. After JOIN, a visible single-column foreign key can provide the matching columns.

## Results and export

Database Output shows the result of a query. Grid tools work on the rows DataStudio has loaded.

1. Choose Results for data or Output for status, elapsed time and limits. For a batch, use Statement to change the displayed result.
2. Sort with a column header or use its filter control. Find searches the current page.
3. Click the row count to change page size. Use the arrows to move between loaded pages.
4. Choose Export CSV and select Current page or All results. Check the row count. Keep formula protection enabled for spreadsheet use.

### Query history
Use the clock in the query toolbar to find a previous query for this connection. Check the text and target before running it again.

## MongoDB and Redis

Use native document and key views for these engines. The SQL table designer does not apply.

### MongoDB
Open a collection under the database. Use Filter (JSON) to narrow the results. A simple filter can match a field such as status to a value such as ready. Open a document to inspect its Extended JSON.

### Redis
In Production, choose Open key and enter the exact key name. In Local / Test, choose Browse keys and enter a prefix before searching. A scan can change while the server is active.

### Assistant drafts
MongoDB supports a bounded find proposal with a collection, projection and limit. Redis supports GET or TYPE with an example key. These drafts are preview-only.

# Assistant

## AI chat

Open the sparkle button on a Local / Test connection. On the welcome screen the target is a new SQLite database.

1. Open Settings → AI providers. Choose OpenAI, Claude or Gemini. Paste the matching key in its masked field and choose Save. Keys last for this session.
2. Open Chat. If several models are listed, choose one beside the send arrow. Type a request or choose a task with +. Try /plan Design a shop with customers and orders.
3. With Ask for approval, use the arrow to check the outgoing prompt. Check the provider and references before choosing Send. Your provider may charge for requests.
4. Inspect the draft. Copy a query into an editor or choose Inspect plan to review a supported change.

### Models and thinking
Save loads the selected provider’s model list. A single compatible model is selected automatically. Click the model to search, refresh or change providers. A listed model may still require extra account access.

Where supported, click Thinking under the message box. Default leaves the choice to your provider. Low can save time. Higher levels may cost more. Changing models resets this choice.

### Start over
New chat clears both chat and MCP drafts. Closing the assistant or changing connections also clears the conversation. Expand gives chat more room. Documentation leaves drafts untouched.

### Remove a key
In Settings → AI providers, choose Remove key, then Save. Changing the provider or keys clears the chat. A stopped request may have already reached the provider.

## Commands and context

Choose + or press Command + / on Mac or Ctrl + / on Windows and Linux. Search for a command, database, folder, table or query file. Type / at the start of your message for tasks, or @ at a word boundary for references.

### Pick a reference
Use Up or Down and press Enter to insert the highlighted choice. Escape closes the menu. Click a reference chip to remove it. If a name changes, select it again. The database under the message box is the destination.

### Tasks
/plan gives advice only. /query or /sql drafts a read. /build proposes a database design. /help asks about DataStudio.

### References
Type @ and pick a table, collection, folder or query file by name. Selecting a folder shares only its name. @database shares the current database label. @file shares the open query filename only. @last includes the latest short chat draft.
Choose @schema.table from loaded metadata to share up to 16 visible column names. A reference adds context without changing the destination.

### Privacy
Check the outgoing prompt. Do not enter passwords, keys, sensitive names or real records. File contents and results are never attached automatically. Use up to four references and 2,000 bytes of request text.

## Review AI changes

Every write requires approval in DataStudio. A draft from an external client follows the same rules.

### Choose a mode
Ask for approval shows each prompt before Send. Approve for me sends plain requests directly when you click Send. You still review every reference and database change.

### Tables and databases
Check the exact database and schema. The assistant can propose up to eight simple tables. Only SQLite supports creating a new database file here. Choose a new path and type the filename to approve.
Server database setup is a preview. Review each table on a matching connection. Include a schema for PostgreSQL and SQL Server.

### One SQLite row
On a supported Local / Test SQLite connection on macOS or Linux, enable Reviewed CREATE and Assistant edits → Review each. Enter the ID and values locally in the displayed order. Check the original row, the proposed result and the confirmation phrase before Apply.
If the row changed or the outcome is unknown, stop and inspect the file. Never retry an uncertain write automatically.

## MCP clients

Connect an external AI client to DataStudio’s local MCP server. The client can submit drafts without a DataStudio provider key.

1. Open Settings → MCP and choose Copy configuration.
2. Add the configuration to the client’s MCP settings. Restart the client.
3. Ask the client to call get_rules, then preview_plan. Copy the JSON plan from its response.
4. In SQL Assistant → MCP, paste the plan and choose Import. Check the target and inspect the proposal locally.

### Direct delivery
On macOS and Linux, choose Receive and give the temporary code to your client for request_review. The code works once and expires after two minutes. On Windows, use JSON import.

### Access limits
The MCP server cannot read your connections, run a query or approve changes. Only share a code with a client you trust.
