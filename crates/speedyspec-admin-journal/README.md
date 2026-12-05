# speedyspec-admin-journal

The admin API's offline journal, as a domain over contracts: it depends on the journal, admin, operation and
text-diff contracts and on `split_lines`, and knows nothing of PHP or SQL.

- `same_value`: loose equality of stored values. Options and meta come back as strings while a client's `base` may
  hold `1`, `true` or `"1"`, so scalars compare by their PHP string form (`true` is `"1"`, `false` and `null` are
  `""`, numbers as PHP prints them); lists and maps compare as JSON, maps without regard to key order.
- `merge_field`: the three-way merge of one field. Untouched by others, the offline value wins; changed the same
  way, the current value stays; otherwise a long-text field is merged line by line and any other field conflicts.
- `merge_lines`: the diff3 merge of long text. Both edit scripts are walked over the base lines; overlapping
  changes group into one hunk, which takes the side that changed it, the shared text when both changed it the same
  way, or conflicts. Only changed regions are reported.
- `merged_value`: whether a merge folded other people's changes into the offline edit (status `merged`).
- `as_of_ms`: the server time an entry was made, `created_at + (received - client_now)` clamped to `received`.
- `AsOfClock`: the `AdminClock` a replay shares with the container; `scope(as_of)` overrides the time until its guard drops.

## Patterns

- **Three-way merge** at the field level (`merge_field`): base, current and offline values.
- **diff3** at the line level (`merge_lines`): two edit scripts over a common base, grouped into hunks.
- **Strategy** for the line differ: `merge_lines` and `merge_field` take a `&dyn SequenceDiffer` (the Horde differ
  in production and tests), so the diff algorithm is replaceable.
- **Memento** (the as-of guard restores the previous value): `AsOfClock::scope` returns an `AsOfGuard` whose `Drop`
  puts the earlier as-of time back, nested scopes and panics included.
- **Strategy** (`AdminClock`): `AsOfClock` is the system time, overridden by the as-of time inside a scope.
