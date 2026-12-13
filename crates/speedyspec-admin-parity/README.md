# speedyspec-admin-parity

The `wp-admin/v1` route inventory (`inventory.json`) and the parity harness. Its binary records what stock WordPress
answers for a scenario, and replays a scenario against our worker:

```sh
speedyspec-admin-parity record <wordpress url> <scenario dir>   # fills each scenario's expect from WordPress
speedyspec-admin-parity replay <target> <scenario dir>          # checks the target answers the same
```

A recording is stored scrubbed: each scenario's masks are applied, and the values at its ignored JSON pointers are
replaced by `(ignored)`. A generated password, a confirmation hash or an application password's UUID never lands in a
scenario file.

## Recording the People scenarios

`scenarios/people` (single site) and `scenarios/people/network` (multisite) are recorded against stock WordPress at
the inventory's `reference_commit`. `fixtures/recording/people/record.sh` does it from scratch:

```sh
PARITY=<built speedyspec-admin-parity binary> \
  fixtures/recording/people/record.sh <wordpress-develop checkout at the pin, built> <new site dir>
```

1. It exports the pin into the new site dir, and overlays the checkout's built files (its git-ignored files under
   `src/`). It only reads the checkout.
2. It copies in `wp-config.php`, the compose override, the MySQL init and `local.env` (as `.env`) from
   `fixtures/recording/people`, the recorder mu-plugin, and the fixture plugins (into `parity-plugins/`).
3. It starts compose project `wp-record-people`: the single site on `localhost:8990`, the network on
   `localhost:8992`, MySQL on `127.0.0.1:8991`. `wp-config.php` picks the database by port.
4. `seed.sh` seeds both databases with WP-CLI, and the script dumps them to `<site dir>/seed.sql`.
5. It restores the seed and records `scenarios/people`. It restores the seed again and records
   `scenarios/people/network`.
6. It takes the project down with its volumes (`KEEP=1` leaves it up). The site dir stays.

### The seed

| Site | Users (id login, role) | Other |
| --- | --- | --- |
| Single site | 1 admin (administrator), 2 editor (editor), 3 subscriber, 4 promotee, 5 doomed, 6 resettee, 7 profiled, 8 keeper (subscribers) | Privacy requests: 5 subscriber export, 6 editor erase, 7 keeper erase, 8 keeper export |
| Network | 1 admin (super admin), 2 editor (editor), 3 subscriber, 4 siteadmin (administrator of site 1 only); 5 outsider and 6 stranger (subscribers of the second site only) | Site 2 at `/second/` |

Every password is `password`, a local test value. The ids follow from the seed's order, and the scenarios name them.
The recorded rows carry the ids the seed and the recording order give (a new user is 9, its usermeta rows follow the
seed's last). `seed.sh` stops if an id comes out other than the scenarios expect.

Dates (registration, request dates) and the recording host (`localhost:8990`, `localhost:8992`, plain or
URL-encoded) are masked, so a re-recording on another day or port matches.

### The recording order

Each directory records in file-name order from the seed, with no reset between scenarios. A scenario sees the writes
of the ones before it, and some depend on that:

- `users-application-passwords-subscriber-own` reads the application password that
  `application-passwords-authorize-approve` created for the subscriber.
- `users-me-email-change-administrator` cancels the email change that `users-id-own-email-confirmation` left pending.
- `privacy-export-plugin` exports the final page of request 8, after `privacy-export-administrator` exported its first.
- `users-create-administrator` creates user 9: no scenario before it creates a user.

Adding a scenario that writes can move the ids and the state the ones after it see. Re-record the whole directory
after adding one, and check the changes to the others' expectations are only the ones it causes.

To re-record a single directory against a running site (`KEEP=1`), restore the seed first:

```sh
docker compose -p wp-record-people exec -T mysql sh -c 'mysql -uroot -ppassword' < <site dir>/seed.sql
PARITY_TRACE_DIR=<site dir>/parity-trace speedyspec-admin-parity record http://localhost:8990 scenarios/people
```

## Replaying against the admin API worker

A replay sends each enabled scenario to a `speedyspec-php-runtime worker` with `SPEEDYSPEC_APP_ROLE=admin-api`, over
the recording site's MySQL restored to its seed. The worker serves the stand-in app `fixtures/apps/admin-api-content`:
WordPress cannot boot in the runtime yet, so the stand-in gives the routes what they still call in PHP, signs in the
seeded login a scenario's `user` names (`X-Parity-User`; `administrator` is `admin`) and loads the recorder, so the
replay compares the same hooks, options and rows the recording traced. Neither replay runs in CI: both need Docker.

| Replay | Site | Scenarios | Order |
| --- | --- | --- | --- |
| `fixtures/recording/content/replay.sh` | compose project `ss-p7-content` | `scenarios/content/<folder>` (`DIRS`) | the seed before each folder; before each scenario of the folders `EACH` names |
| `fixtures/recording/extensions/replay.sh` | compose project `wp-record-extensions` (its published MySQL, `127.0.0.1:8976` by default) | `scenarios/extensions` matching `ONLY` (a shell pattern, default `*`) | the seed once, then file-name order, as record.sh records them |

The extensions replay passes `PARITY_WP_CONTENT_DIR` (the site's `wp-content`), and the stand-in then loads
`extensions.php`: `WP_CONTENT_DIR`, `WP_PLUGIN_DIR` and `WPMU_PLUGIN_DIR` are the site's own, so the plugin routes
activate and deactivate the site's plugins, and `ABSPATH` is a prepared copy of the files WordPress code requires
through it (without the functions the runtime declares). It also puts the fixture files back (`seed.sh <dir> files`)
before it starts, since a recording deletes `parity-doomed`. The worker's database is the address the project
publishes (`docker compose port mysql 3306`), the same MySQL the seed restore writes to; `DB_ADDR` may name it and must
match. The content replay's worker connects to `127.0.0.1:8976` too, so the two sites cannot be up at once on their
default ports. The script refuses a site dir that is not an extensions recording site.

`ONLY` replays a subset from the seed in file-name order, so a scenario sees the writes of the matching ones before it,
not of the ones left out. `ONLY='plugins-*'` is safe because every plugin scenario puts the options it reads back
first (`setup`); a subset of scenarios that do not would see other state than they were recorded against.

Two stand-ins in `extensions.php` answer one fixed way, so a pass cannot confirm a native implementation of them:
`load_plugin_textdomain()` loads nothing (translated plugin data is the header's text; plugins-activate-requires would
need a native text domain load to check a translated name), and recovery mode is never active
(plugins-resume-not-paused passes by that alone; a resume that succeeds, or plugins-deactivate-* and
plugins-bulk-deactivate-selected in recovery mode, would need native recovery mode). The pin's recording has neither
translations nor a recovery mode session, so today's answers agree with it.

```sh
# Once: a recording site left up. The checkout must be at the inventory's reference_commit, with its built files.
KEEP=1 PARITY=<built speedyspec-admin-parity> \
  fixtures/recording/extensions/record.sh <wordpress-develop checkout at the pin, built> <new site dir>
# Then, as often as needed:
PARITY=<built speedyspec-admin-parity> ONLY='plugins-*' \
  fixtures/recording/extensions/replay.sh <site dir> <built speedyspec-php-runtime>
# Done: take the project down.
docker compose -p wp-record-extensions down -v
```

A scenario left disabled says why in its `note`: the area it waits on (`needs upgrader`, `needs updates`,
`needs extension-directory`, `needs uploads`, `needs screen`), or a documented break from the reference
(`documented break (breaks.json): …`, such as plugins-activate-exit), which stays disabled.

`WORKER_LOG=<file>` keeps the worker's stderr after the run, the seed restore's mysql messages first (never the
password). A failed restore or a worker that stops prints the end of that log.

## Documented breaks

`breaks.json` lists the scenarios whose answer differs from stock WordPress on purpose, as `compat/<area>/breaks.json`
does for the ported areas. Each entry names the scenario (`<scenario dir>/<name>`), the crate whose answer differs,
what WordPress answers (`php`), what the admin API answers (`port`) and why (`reason`). A listed scenario stays
disabled, its `note` pointing here; `tests/breaks.rs` checks both.

| Scenario | Crate | Difference |
| --- | --- | --- |
| `extensions/plugins-activate-exit` | `speedyspec-admin-php` | A plugin that prints and exits while it activates: WordPress sends the printed text ahead of the JSON, the admin API only the JSON. |
