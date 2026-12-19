-- Optional. Enable Reviewed CREATE in Local / Test, then use Run.
-- To try a new location, right-click the server and choose New > Database.
-- Name it previewsandbox. On PostgreSQL or SQL Server you can also create a schema.
-- Choose that target on this tab before each statement. Create the table first.
-- Create table | Check the full target in the review dialog.
CREATE TABLE shipment_notes (
    id INT PRIMARY KEY,
    note VARCHAR(80) NOT NULL
);

-- Create view | Use the same target as shipment_notes.
CREATE VIEW shipment_summary AS SELECT id, note FROM shipment_notes;
