# speedyspec-admin-journal-sql

The admin journal's SQL adapter, over the `wpdb` port (so the `query` filter fires and the blog prefix applies).

- `create_table_sql`, `JournalSchema::migrate`: the `{prefix}speedyspec_admin_journal` table, created once when the
  `speedyspec_admin_journal_db_version` option is below `SCHEMA_VERSION`. `CREATE TABLE IF NOT EXISTS` and the version
  written after it make concurrent runs harmless; a second run racing the first may also answer `true`.
- Each blog's table is created on first use: when a store statement fails because `{prefix}speedyspec_admin_journal`
  does not exist (code 1146 on both engines), the store runs `create_table_sql` for the current blog's table and
  sends the statement once more. So a subsite, or a site made later, needs no migration. `migrate` covers the main
  site and alone writes the version option; the store never does, and never creates a table on any other error.
- `EntryMapper` (Data Mapper): `StoredEntry` to and from a row. `entry` and `result` hold JSON; the `status` column
  holds `EntryStatus::as_str`, so `applying` stays distinct from the served `duplicate`.
- `SqlJournalStore` (Repository): `claim` inserts, and a duplicate key reads the row back; a stale `applying` row of
  the same user is re-claimed with one conditional `UPDATE`. `reclaim` is one conditional `UPDATE` too.
- `SqlEntryTransaction` (Unit of Work): `START TRANSACTION`, `COMMIT`, `ROLLBACK` through `query_bytes`.

Every value reaches SQL through `Wpdb::prepare`; only the table name is spliced into the text.
Maps read back with their keys sorted (JSON through `serde_json` without `preserve_order`).
