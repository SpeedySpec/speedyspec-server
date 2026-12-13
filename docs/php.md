# PHP apps

A `kind = "php"` app is served by a pool of worker processes per release. The workers are the PHP runtime,
`speedyspec-php-runtime worker`: each embeds PHP once and answers FastCGI on its own Unix socket, one request at a time.
The server holds no PHP; it starts, supervises and upgrades the runtime's processes.

## The PHP runtime

The runtime is a separate binary, released as an app of its own with `kind = "runtime"`: one binary per target
triple, like the server's, kept as `<release>/speedyspec-php-runtime` (in immutable mode, `path` is that release
directory). `speedyspec-php-runtime manifest` prints `{ "version", "contracts", "php" }`. Every php app runs on one
runtime app (`app.<id>.runtime`, or the only one configured), and a php release can require its versions with
`"php": { "runtime": "^1.4" }`. This repository publishes it (README, "Published releases of the server and the PHP runtime"):
its `source` is `https://releases.speedyspec.com/php-runtime/index.json`, for an app with the id
`php-runtime`.

- **The contract.** The server and the runtime share `speedyspec-runtime-contract`: the worker's start
  (`worker --spec-stdin`, the spec as JSON on standard input, so an app's credentials never show in the process list), FastCGI on the worker's 0600 socket, and the per-request report (an `FCGI_STDERR` record
  starting `\0speedyspec:`). Its major is 1. The server refuses a runtime whose `contracts` lack it, and a worker
  refuses a spec of another major; adding a field is a minor change the other side ignores.
- **Switching the runtime** starts every php app on it again from the new binary, swaps them all at once, and drains
  the old pools. A runtime is switched on its own, never in the same step as an app on it. For a runtime major whose
  range no current app release accepts, first release and switch app versions whose range accepts both majors
  (`">=1, <3"`), then switch the runtime.
- **The trial.** A new runtime release is on trial for `runtime.trial_period` (2 minutes). If a php app on it turns
  unhealthy during the trial, the runtime switches back and the new release is marked failed (auto-update never offers
  it again). In cluster mode one replica's report rolls back every replica; independent replicas each roll back
  themselves.

## The PHP build

`scripts/build-php.sh` builds a static, non-thread-safe PHP (the version the resolved `speedyspec-php` pins, which `scripts/php-version.sh` prints) with static-php-cli, into
`.php-build/` (`scripts/linux-php.sh scripts/build-php.sh` for Linux musl, into `.php-build-linux*/`). The extension
list is every extension WordPress's Site Health checks for, plus what WordPress otherwise relies on:

```
bcmath ctype curl dom exif fileinfo filter gd iconv imagick intl mbstring mysqli mysqlnd opcache openssl pdo
pdo_mysql pdo_sqlite phar session simplexml sodium sqlite3 tokenizer xml xmlreader xmlwriter zip zlib
```

with gd's JPEG, PNG, WebP, AVIF and FreeType support. The `extensions` test of `speedyspec-php`, in
[speedyspec-platform](https://github.com/SpeedySpec/speedyspec-platform), checks that every one loads against the
same pinned build.

**ext-sodium is guaranteed.** WordPress needs libsodium, and loads the `sodium_compat` polyfill when ext-sodium is
missing. The runtime never needs that polyfill, because it never runs without ext-sodium:

- `build-php.sh` fetches libsodium 1.0.22 itself, checks its SHA-256 (verified against the release's minisign
  signature), and hands that tarball to spc. Afterwards it fails unless `lib/libsodium.a` exists, `link-flags.txt`
  has `-lsodium`, spc built from the pinned tarball, and PHP reports `SODIUM_LIBRARY_VERSION` 1.0.22.
- `speedyspec-php`'s build script refuses a PHP prefix without `-lsodium` or `libsodium.a`.
- The `extensions` test checks the version too.
- A runtime worker checks ext-sodium at start-up and exits with `php_worker_sodium_missing` without it, and the
  release smoke check fails a runtime whose manifest doesn't report the pinned libsodium.

The Rust crypto port (`speedyspec-wp-crypto*`) links the same `libsodium.a`, so PHP and Rust share one libsodium:
`.cargo/config.toml` sets `SODIUM_LIB_DIR` to the buildroot's `lib`, and `speedyspec-php`'s build script refuses any
other directory. Point `SODIUM_LIB_DIR` at `<prefix>/lib` whenever you set `SPEEDYSPEC_PHP_PREFIX`, `PHP` and
`PHP_CONFIG` to another PHP build.

The `speedyspec_wordpress` extension (the Rust side: the container, the Hook API) is built in.

### FFmpeg

The runtime reads audio, video and image metadata with FFmpeg instead of WordPress's getID3 (see
[licensing](licensing.md) for the licence and how releases meet it). `scripts/build-ffmpeg.sh` builds it, and `build-php.sh` runs it at its end, so
building PHP builds FFmpeg too (into `.php-build/ffmpeg/prefix`, or `.php-build-linux*/ffmpeg/prefix` in the Linux
container). Run it alone to rebuild FFmpeg against an existing PHP build; `--print-configure` prints its configure
arguments.

- **Pinned.** FFmpeg 9.1 from a SHA-256-pinned tarball, checked against FFmpeg's release signature. A changed pin or
  configure argument changes the build stamp and rebuilds.
- **Metadata only.** `--enable-small --disable-everything`; no programs, network, protocols, encoders, muxers or
  external libraries; `libavformat`, `libavcodec` and `libavutil` only. Nothing GPL, version 3 or nonfree, so FFmpeg
  stays LGPL 2.1 or later.
- **What it reads.** Every demuxer that reads one byte stream, except a deny list in the script: network and manifest
  formats (HLS, DASH, RTSP, …), formats that open other files (`concat`, `image2` and its variants, `ffmetadata`,
  IMF, VobSub), formats that accept any bytes or need a frame size from outside (raw video, header-less PCM, `tty`,
  `data`, `v210`), text art and synthesis scripts, and subtitles and captions. All parsers, and the image header
  decoders width and height need. A deny entry the pinned source lacks stops the build (a rename would let the
  renamed demuxer in), and `crates/speedyspec-ffmpeg-sys/demuxers.txt` lists every demuxer reviewed for the build:
  the link test fails on any demuxer not in it, so an FFmpeg upgrade's new demuxers are reviewed one by one.
- **One zlib.** FFmpeg links the PHP buildroot's `libz.a`; `speedyspec-ffmpeg-sys`'s build script links nothing from
  outside the FFmpeg and PHP prefixes (`FFMPEG_PREFIX` in `.cargo/config.toml`; move it with the PHP variables).
- **Checked.** The script fails on a GPL, version 3 or nonfree flag, an enabled protocol, or zlib bundled into FFmpeg;
  `cargo test -p speedyspec-ffmpeg-sys` checks the built library: its licence, the formats WordPress accepts, no
  protocols, none of the denied demuxers, exactly the reviewed demuxers, and the pinned version.

Sizes (FFmpeg 9.1, `-Os` via `--enable-small`, measured 2026-11-22):

| Target | `libavcodec.a` | `libavformat.a` | `libavutil.a` | Stripped binary growth, everything linked |
|---|---|---|---|---|
| macOS aarch64 | 2.69 MB | 2.30 MB | 0.89 MB | 2.71 MB |
| Linux aarch64 (musl) | 2.88 MB | 2.67 MB | 0.99 MB | 3.08 MB |

Linux x86_64 is built by CI's `php (linux-x86_64)` job.

After plan 4 minimized the decoders (to `mjpeg png gif webp bmp qoi pcx sgi hdr flv dca flac`: each one's removal
changes a corpus or reader result, GIF and WebP cover art included), macOS aarch64's archives are `libavcodec.a`
2.60 MB, `libavformat.a` 2.21 MB, `libavutil.a` 0.89 MB.

**Fuzzing.** `fuzz-media/` holds cargo-fuzz targets for the FFmpeg shim (`ffmpeg_probe`) and the MIDI parser (`midi`).
`.github/workflows/fuzz.yml` runs each for 30 minutes weekly (and on demand) against an FFmpeg built with
AddressSanitizer and libFuzzer coverage (`SPEEDYSPEC_FFMPEG_CC` and `SPEEDYSPEC_FFMPEG_CFLAGS`, which no shipped
build sets). Minimize each finding into `crates/speedyspec-wp-media-ffmpeg/tests/regressions/`; every PR replays
that directory. Locally, on Linux with glibc:

```
SPEEDYSPEC_FFMPEG_CC=clang SPEEDYSPEC_FFMPEG_CFLAGS="-fsanitize=address,fuzzer-no-link -g" \
  SPEEDYSPEC_FFMPEG_DIR=/tmp/ffmpeg-fuzz scripts/build-ffmpeg.sh
cd fuzz-media && FFMPEG_PREFIX=/tmp/ffmpeg-fuzz/prefix cargo +nightly fuzz run ffmpeg_probe
```

libFuzzer is unreliable on musl (Alpine): use a glibc host or the workflow.

### Media metadata

WordPress's `wp_read_audio_metadata()`, `wp_read_video_metadata()`, `wp_add_id3_tag_data()` and
`wp_get_media_creation_timestamp()` are native (`speedyspec-wp-media-php`), over the FFmpeg and MIDI readers.

- **Isolation and cache.** A worker reads each file in a `media-probe` child of the runtime binary (no environment,
  only stdin, stdout and stderr open, CPU, memory and file-size limits, seccomp on Linux), killed at its 5 s deadline,
  behind a content-keyed cache in files under `<site_dir>/cache/speedyspec-media` (memory when the app has no site
  directory). Failures are cached too: unreadable files for the full 30 days, timeouts and crashes for 5 minutes.
- **What `$data` holds.** The filters' fourth argument and `wp_get_media_creation_timestamp()`'s input are getID3's
  shape, built from FFmpeg's description: `fileformat`, `mime_type`, `filesize`, `playtime_seconds`,
  `playtime_string`, `bitrate`, `audio`, `video`, the tag comments (`id3v2`, `id3v1`, `comments`, per format),
  pictures (`id3v2.APIC`, `comments.picture`) and creation times where WordPress looks. `$data['speedyspec']` holds the
  library-neutral description (`schema` 1: container, MIME type, duration, streams, tags, pictures, creation time)
  with FFmpeg's own view under `$data['speedyspec']['ffmpeg']` (or `['midi']`).
- **Replacing the reader.** Bind a class implementing `SpeedySpec\WpMedia\MediaReader` (`read(string $path):
  array|false`, returning the neutral array) in the container; `SpeedySpec\WpMedia\Native\read_media($path)` is
  the default reader, for a replacement that wraps it.
- **Images.** `wp_getimagesize()`, `wp_get_image_mime()`, `wp_get_webp_info()` and `wp_get_avif_info()` are native
  too. Files are typed by content (the first 32 bytes, read through PHP so stream wrappers work). For every type PHP
  8.5's `getimagesize()` reads (JPEG, PNG, GIF, BMP, TIFF, WebP, AVIF, HEIF, JPEG 2000, PSD, ICO), and for anything not
  recognized, `wp_getimagesize()` is PHP's own call (about 20 µs), so its array and `$image_info` are WordPress's;
  `wp_get_avif_info()` takes its figures from the same call. Types only FFmpeg reads (JPEG XL, QOI, PCX, PPM/PGM, SGI,
  Radiance HDR) go through the isolated, cached reader and come back in `getimagesize()`'s shape with
  `IMAGETYPE_UNKNOWN`. `wp_get_webp_info()` parses the WebP header as WordPress does.
- **Uploads.** `wp_get_mime_types()`, `wp_get_ext_types()`, `get_allowed_mime_types()`, `wp_check_filetype()`,
  `wp_ext2type()`, `wp_get_default_extension_for_mime_type()` and `wp_check_filetype_and_ext()` are native-backed:
  - **The list.** It is WordPress's, unchanged and in order, plus one row for every audio, video and image format
    the reader reads that has a usual extension and MIME type: AIFF, AC-3, E-AC-3, Opus, CAF, WavPack, TTA, AU, MP2,
    Wave64, VOC, M2TS, MXF, DV, VOB, MPEG-2 video, RealMedia, OGM, JPEG 2000, JPEG XL, QOI, PCX, PPM, PGM, SGI and
    Radiance HDR.
  - **Where the rows come from.** Each row is proven by a file in `compat/media` that the reader reads as that kind.
    `.ts`, `.dts`, `.tga`, `.pbm` and `.rgb` are left out (see DIFFERENCES.md).
  - **Filters and regex keys.** The filters (`mime_types`, `ext2type`, `upload_mimes`, `getimagesize_mimes_to_exts`,
    `wp_check_filetype_and_ext`) fire as in WordPress, and the per-key regex checks run in PHP, so plugins' keys
    (`svg|svgz`, `jpe?g`) behave exactly as before.
  - **The content check.** `wp_check_filetype_and_ext()` is WordPress 7.2's, and its content type is fileinfo's. The
    reader is consulted only when fileinfo and the extension name different kinds of media (an audio-only `.mka` or
    `.wma` that fileinfo calls video), and only to confirm the extension's kind. Anything fileinfo calls a document,
    text or image is judged exactly as WordPress judges it.
- **Differences from WordPress** are listed, with reasons, in `compat/media/DIFFERENCES.md`; the corpus test
  (`speedyspec-wp-media-corpus`) fails when one appears or disappears. The deliberate one: files without ID3 tags get
  their title, artist and album from their own tag format.

### Media reading cost

Median per call, Apple M-series laptop, release build, 2026-11-22 (`cargo bench -p speedyspec-wp-media-isolate`,
`scripts/bench-media-php.sh`), on the test kit's files:

| File | FFmpeg in-process | Isolated child, cold | Cached, local hit | Cached, shared-store hit |
|---|---|---|---|---|
| PNG 640×480 | 0.48 ms | 7.2 ms | 0.14 ms | 0.14 ms |
| MP3, 2000 frames, ID3v2 + 300×300 PNG cover | 15.7 ms | 24.0 ms | 0.28 ms | 0.29 ms |
| WAV, 30 s stereo 44.1 kHz | 19.8 ms | 34.5 ms | 0.14 ms | 0.14 ms |

PHP on the same files: `getimagesize()` on the PNG 10.5 µs; `finfo_file()` 170 µs (PNG), 403 µs (MP3), 1544 µs (WAV).

- A probe child costs about 7 ms to start and read; every later read of an unchanged file is a cache hit.
- A cache hit is dominated by its key (stat plus a SHA-256 of the first 64 KiB).
- The MP3's cost is its cover: the same MP3 without a cover reads in 0.23 ms; FFmpeg decodes an embedded PNG to learn
  its size.
- PCM WAV levels off near 20 ms from about 10 s of audio up; plan 3 investigates with real files.
- **getID3 is faster per call.** WordPress 7.1.5's getID3, timed by `compat/media/record.php` on the corpus (2 s
  files), takes 0.1–0.4 ms per `wp_read_*_metadata()` call: 0.25 ms for an ID3v2 MP3 with a JPEG cover, 0.10 ms for
  a WAV, 0.19 ms for an M4A, 0.23 ms for an MP4, 0.40–0.43 ms for MKV and WebM. It parses headers in PHP and decodes
  nothing. A native read costs a probe child (about 7 ms) the first time a file is read and a cache hit (0.14–0.29
  ms) after that. Uploads read each file once, so the trade is a few milliseconds per upload for reading every format
  FFmpeg reads, in an isolated process.
- PCM WAV in-process plateaus near 20 ms from about 5 s of audio; `analyzeduration`, `probesize`,
  `skip_estimate_duration_from_pts` and `fpsprobesize` don't move it. It is paid once per file.

## The release

A php release's `speedyspec-release.json` may have a `php` section; without one, the defaults apply:

```json
"php": { "document_root": "public", "entry": "index.php", "ini": { "memory_limit": "256M" } }
```

| Field | Default | Meaning |
|---|---|---|
| `document_root` | `.` | the directory URLs map into |
| `entry` | `index.php` | the front controller under `document_root`; a release without it is refused at unpack |
| `ini` | none | INI settings for the release's workers, applied at boot as php.ini would (`upload_max_filesize` included) |
| `cron` | none | `{ "path": "/cron.php" }`: the path the server's cron scheduler calls (see "Scheduled cron calls") |
| `internal` | none | more paths only the server may call, such as `["/wp-cron.php"]`: visitors get 404 |

A release that uses `cron` or `internal` must declare `"requires": { "<the server app's id>": "^<the version that ships
them>" }`: an older server refuses manifest fields it does not know.

## Requests

A path that names an existing `.php` file under the document root, or under `site_dir/wp-content`, runs it
(`PATH_INFO` is what follows the file); a directory with an `index.php` runs that (named without its trailing slash, it
redirects to it first); another existing file is served as is, from `site_dir/wp-content` first, then the release;
every other path goes to `entry`. Nothing in `site_dir` outside `wp-content` is ever served, and no path with a
dot-segment (`.env`, `.git/`) is served or run. The worker gets the CGI/1.1 parameters as `$_SERVER`, the body on
`php://input`, and sends back the status and headers from `header()`/`http_response_code()`. Both bodies stream: a
slow client holds the worker back rather than being buffered, and the whole request is bounded by `request_timeout`.

Each request starts clean: request-lifetime bindings, hook callbacks and globals end with the previous request, also
after a fatal error. A script that dies before sending output is a 500; a worker that crashes is a 502 and is
replaced; a request past `request_timeout` is a 504 and its worker is killed.

## The hook globals

`$wp_filter`, `$wp_actions` and `$wp_filters` are proxy objects over the Rust hook store: reading, indexing,
`isset`, iterating, counting and appending work as in WordPress, but passing one to an array function
(`array_keys($wp_filter)`, `in_array(…, $wp_actions)`) throws a `TypeError`, and replacing one wholesale is not seen
by the store. `$wp_current_filter` is a real array, kept equal to the store wherever PHP can see it. These are listed
in speedyspec-platform's `compat/hooks/breaks.json`.

## Pool settings

```toml
[app.blog.php]
workers = { min = 1, max = 4 }
max_requests = 1000
request_timeout = "60s"
memory_limit = "256MiB"
idle_timeout = "10s"
site_dir = "/var/lib/speedyspec/sites/blog"
bindings = { "SpeedySpec\\WpHooks\\HookStore" = "App\\HookStore" }
```

| Key | Default | Meaning |
|---|---|---|
| `workers` | `{ min = 1, max = 4 }` | `min` always run; up to `max` start on demand; requests wait while all are busy |
| `max_requests` | 1000 | a worker is recycled after this many requests |
| `request_timeout` | 60 s | a longer request is a 504 and its worker is killed |
| `memory_limit` | 256 MiB | a worker whose peak memory passes this after a request is recycled; at least 1 byte |
| `idle_timeout` | 10 s | an idle worker above `min` exits after this |
| `site_dir` | required in managed mode | the app's writable directory |
| `bindings` | none | PHP classes bound to ports for every request, before any PHP runs |

A release switch starts the new release's pool before it goes live. Requests already running finish on the old
release's pool, which then drains: no new requests, its workers exit after their last one.

Each pool's worker sockets live in a directory of its own, private to the server's user:
`<run_dir>/php/<app>/<version>/<pid>-<n>/`, or a fresh `mkdtemp` directory under `/tmp` when `run_dir` does not exist
or the path would be too long for a socket. Workers exit when the server that started them is gone.

Each event is a log line: `php_pool_started`, `php_worker_started`, `php_worker_exited`, `php_request_timeout`,
`php_worker_recycled`, `php_pool_drained`; PHP's own errors arrive as `php_stderr`.

## The site directory

`site_dir` holds what an app writes: uploads, caches, `wp-content`, and its secrets. Workers define `WP_CONTENT_DIR`
as `site_dir/wp-content` (WordPress derives `WP_CONTENT_URL` from `siteurl`). Only `site_dir/wp-content` is served,
before the release's own `wp-content`.

A worker's environment is merged by the server when a pool starts, a later source winning for a key:
`site_dir/.env` (`KEY=value` lines, nothing evaluated), then `app.<id>.php.env_file`, then `app.<id>.php.env`. That is
how each app gets its own credentials: the admin API a database user that can write, the front-end API and the blog
only what they need. Of the server's own environment, a worker keeps only `PATH`, `HOME`, `USER`, `TMPDIR`, `TZ`,
`LANG` and `LC_ALL`. Credentials are isolated between apps only as far as their workers are: pools of one OS user can
read each other's process environment.

### Native WordPress areas

WordPress never runs in the runtime: each port's functions and classes are the only declarations of their names, so
every worker declares the ports below. A port's twins and container ports let PHP replace its adapters.

| Port | Crate | What PHP sees | Turned on by |
|---|---|---|---|
| UTF-8 | `speedyspec-wp-utf8-php` | `utf8.php`, `compat-utf8.php` and compat.php's UTF-8 helpers | every worker |
| Token map | `speedyspec-wp-token-map-php` | `WP_Token_Map` and the HTML5 named character references | every worker |
| i18n | `speedyspec-wp-i18n-php` | `__()` and the translation functions, the translation controller and files, `WP_Locale`, pomo's fast paths | every worker |
| kses | `speedyspec-wp-kses-php` | `kses.php`'s functions, `safecss_filter_attr()` among them | every worker |
| Formatting text | `speedyspec-wp-text-php` | the formatting functions (`wpautop()`, `wptexturize()`, the escapers, the sanitizers) | every worker |
| Shortcodes | `speedyspec-wp-shortcode-php` | `shortcodes.php`'s functions | every worker |
| theme.json | `speedyspec-wp-theme-json-php` | `WP_Theme_JSON`, `WP_Theme_JSON_Resolver` and the global styles functions | every worker |
| Rewrite | `speedyspec-wp-rewrite-php` | `WP_Rewrite`, `WP_MatchesMapRegex`, the `EP_*` constants and `rewrite.php`'s functions | every worker; its options come from the options port with `DB_NAME`, from PHP's `get_option()` without |
| Operations | `speedyspec-operation-php` | `SpeedySpec\Operation\…`; capabilities through `user_can()`, sites from the current blog | every worker |
| Abilities | `speedyspec-abilities-php` | `WP_Ability` over the Rust Abilities server, `SpeedySpec\Abilities\…` | every worker |
| REST | `speedyspec-rest-php` | `WP_REST_Server` (SpeedySpec's shim), `SpeedySpec\Rest\Rest::bind()` | every worker |
| XML-RPC | `speedyspec-xmlrpc-php` | the `wp_xmlrpc_server` shim, `SpeedySpec\XmlRpc\XmlRpc::bind()` | every worker |
| Crypto, passwords, text diff, media | `speedyspec-wp-crypto-php`, `-password-php`, `-text-diff-php`, `-media-php` | `wp_fast_hash()` and the sodium functions, the password functions, `wp_text_diff()`, the media functions | every worker |
| Query | `speedyspec-wp-query-php` | WP_Query, query.php and the get_posts family, native: `WP_Query` with RC2's properties and method signatures, query.php's functions, post.php's `get_posts()`, `get_children()`, `get_pages()` and `wp_get_recent_posts()`, and `WP_Meta_Query`, `WP_Date_Query` and `get_meta_sql()` (which needs this area: the meta area's shim builds a `WP_Meta_Query`). At the start of each request it sets `$wp_the_query` and `$wp_query` to a new `WP_Query` and registers query.php's default callbacks, as wp-settings.php and default-filters.php would; the posts area's writers query through the same native `WP_Query` | `DB_NAME` (it reads `$wpdb` and the options API) |
| Taxonomy | `speedyspec-wp-taxonomy-php` | `WP_Taxonomy` and taxonomy.php's registry functions (`register_taxonomy()`, `get_taxonomies()`, `get_object_taxonomies()` and the rest), with the built-in taxonomies registered at the start of each request and on `init` and `change_locale`; the term functions are still WordPress's | `DB_NAME` (it reads the options API) |
| Identity: users, roles and capabilities | `speedyspec-wp-users-php` | `WP_Roles`, `WP_Role` and capabilities.php's `map_meta_cap()`, `wp_roles()`, `get_role()`, `add_role()`, `remove_role()`, the super-admin functions and the `wp_maybe_grant_*` filters; `WP_User` and the user read functions: pluggable.php's `get_userdata()`, `get_user_by()` and `cache_users()` (each a port PHP can rebind), user.php's `get_user()`, the user meta and user option functions, `sanitize_user_field()`, `update_user_caches()`, `clean_user_cache()`, `wp_cache_set_users_last_changed()`, `get_blogs_of_user()`, `is_user_member_of_blog()`, the contact methods and `wp_get_password_hint()`, capabilities.php's `user_can()`, `author_can()` and `user_can_for_site()`, and ms-functions.php's `add_user_to_blog()`, `remove_user_from_blog()` and `is_user_spammy()` (kept in the prepared ms-functions.php as one line over their natives, so they exist only on multisite, as in WordPress). The current user too: pluggable.php's `wp_set_current_user()`, `wp_get_current_user()` and `is_user_logged_in()` (each a port PHP can rebind), user.php's `_wp_get_current_user()`, `get_current_user_id()` and `setup_userdata()`, and capabilities.php's `current_user_can()` and `current_user_can_for_site()`; `determine_current_user` has no default callback yet, and the area adds nothing on `set_current_user`. It binds native adapters at posts' and query's users ports and at the identity key, which the transports reach through the runtime's `IdentityProxy` (`PhpIdentity` when no database area is booted). At the start of each request it adds the `user_has_cap` filters and the users `last_changed` actions. The user writes and `WP_User_Query` are still WordPress's | `DB_NAME` (it reads `$wpdb`, the object cache, the metadata API and the options API) |
| `$wpdb`, object cache, meta, posts, options, cron | `speedyspec-wp-db-php`, `-object-cache-php`, `-meta-php`, `-posts-php`, `-options-php`, `-cron-php` | see below | `DB_NAME` |

Operation, ability, REST and XML-RPC bindings live for the worker. The i18n port's uncommon paths still call
WordPress's `get_translations_for_domain()`, which no port declares yet.

`DB_NAME` in a worker's environment turns on the database, object cache, options and cron areas: native `$wpdb`,
`wp_cache_*`, `get_option()`, `wp_schedule_event()` and the rest, over one engine kept for the worker's life. Cron's
writes to the `cron` option are compare-and-swap: two workers (or replicas) scheduling at once both keep their
events. The variables are
WordPress's `wp-config.php` names:

| Variable | Default |
|---|---|
| `DB_NAME` | none: without it the worker serves without these areas |
| `DB_USER` | empty |
| `DB_PASSWORD` | empty |
| `DB_HOST` | `localhost` (host, `host:port` or `host:/path/to/socket`, as WordPress parses it) |
| `DB_CHARSET`, `DB_COLLATE` | none |
| `TABLE_PREFIX` | `wp_` (letters, digits and underscores only) |

The configuration is read from the environment, not from `wp-config.php`, because the areas are fixed when PHP boots.
The app's `wp-config.php` reads the same variables. The worker logs and exits when it cannot use the database:
`php_worker_boot_failed` for a refused configuration, `php_worker_database_unreachable` when the engine does not
answer at start. Each request is answered 500 without running PHP while a `db.php` drop-in exists where
`WP_CONTENT_DIR` points: `site_dir/wp-content`, or the release's `wp-content` without a `site_dir`
(`php_worker_drop_in_refused`). A transaction a request leaves open is rolled back when it ends
(`php_worker_open_transaction`).

Each port's `prepare_release` writes a copy of WordPress without the functions the port declares: the ports' tests and
benchmarks compare them against WordPress that way.

### Stock WordPress files over the native areas

Releases stay stock: nothing is rewritten on disk. As each file of the release compiles, the worker drops every
top-level function and class declaration whose name the runtime already declared, natively or by an area's PHP at
request start, so a stock file that declares `add_menu_page()` or `activate_plugin()` loads instead of fataling with
"Cannot redeclare", and everything else in it compiles as written. The names are those declared when the first
release file compiles, fixed for the worker's life. The roots are the WordPress tree's own entries (`wp-admin`,
`wp-includes`, the top-level files of the release's `php.document_root`) without `wp-content` and `wp-config.php`:
plugin code in `wp-content`, or in the site directory, is never stripped, and a plugin that declares a native's name
fatals as it would in WordPress. A content directory `wp-config.php` moves elsewhere inside the WordPress tree
(`WP_CONTENT_DIR`, `WP_PLUGIN_DIR` or `WPMU_PLUGIN_DIR` under ABSPATH) can't be known when the worker boots, and
would be stripped. A release without a manifest, or whose manifest names no `php.document_root`, strips the release
root's tree. When the manifest is malformed or unreadable, or names a tree that is missing or outside the release, the
worker logs `php_worker_strip_roots_unavailable` and strips nothing. Declarations in the branches of an `if`
(`elseif` and `else` too) are dropped the same way, so
7.2-RC2's `wp-includes/utf8.php`, which declares `wp_is_valid_utf8()` and `wp_scrub_utf8()` in both branches of
`if ( extension_loaded( 'mbstring' ) ) :`, loads over the UTF-8 area; a `function_exists()` guard around a native's
name changes nothing, since the guard would have skipped it. Declarations in function or class bodies, loops,
`switch` and `try` are kept: they bind only when that code runs. A stock `wp-settings.php` runs through every file it
requires before `wp_not_installed()`; past that, with an installed site, it is not checked yet.

Because each worker strips against its own names, a release's workers refuse to boot with `opcache.file_cache` set
(the file cache is shared across processes): leave it unset in the release's `ini`.

## `php.bindings`

A port such as the hook store can be implemented in PHP: a class implementing the port's PHP interface (its twin, for
the hook store `SpeedySpec\WpHooks\HookStorage`), bound under the port's key. Ports that hold state for a request can
only be overridden before their first use in it, so bind them here, where they are installed at the start of every
request. A Rust caller of a port with no PHP binding never enters PHP.

## The server's own calls

Each pool keeps workers beyond `workers.max` for the server's own calls: one for health probes, one for the gate's
questions and migrations, and one for scheduled cron calls, started the first time the scheduler calls. A pool full of
visitors never starves them, gate calls never delay a probe, and a long cron run holds only its own worker. These calls
are internal requests to the app's first mount, with no client address; their paths (the gate's revocation feed, the
migration, the cron path and `internal`) answer 404 to visitors and never reach PHP, nor does any path below them or after a
`.php` segment (`/migrate.php/x`, `/index.php/migrate.php`). Internal paths come from the live release: a release that
still ships its migration script must keep declaring it. The release's health probes are public (a load balancer or a
monitor may call them too); a release that wants one private lists it in `internal`.

## The runtime's front

An app with `php.front` on runs behind the PHP runtime's front (`speedyspec-php-runtime front`) instead of the server's
own pool: one front per (app, release), started when the release is prepared, which starts the app's workers itself
and routes a connected installation's member routes (`{rest root}ss-admin-api/v1/sites/{site}/…`) to that
installation's own workers. On the server's own pool those routes answer 404 with `unavailable: ["members"]`.

```toml
[app.admin-api.php]
front = true                       # default: on when the app's env has SPEEDYSPEC_APP_ROLE=admin-api, off otherwise
members = { workers = { min = 0, max = 2 }, max_pools = 32, idle_timeout = "5m" }
```

| Key | Default | Meaning |
|---|---|---|
| `front` | on for admin-api apps only | run the app behind the runtime's front |
| `members.workers` | the front's (`{ min = 0, max = 2 }`) | each connected installation's pool |
| `members.max_pools` | the front's (32) | the most member pools at once; `0` turns members off |
| `members.idle_timeout` | the front's (5 min) | how long an unused member pool runs |

- **Everything before the exchange is the server's.** The script, static files, `PATH_INFO` and the gate's head hook
  are decided as for any php app; only the FastCGI exchange goes to the front, one connection per request, many at
  once.
- **Sizing is set here, in one place.** The server writes the front's settings into its environment from
  `app.<id>.php`: `workers` becomes `SPEEDYSPEC_FRONT_HUB_MIN`/`_MAX`, and `max_requests`, `request_timeout` and
  `memory_limit` become `SPEEDYSPEC_FRONT_MAX_REQUESTS`, `SPEEDYSPEC_FRONT_TIMEOUT_SECS` and
  `SPEEDYSPEC_FRONT_MEMORY_LIMIT`; `members` becomes `SPEEDYSPEC_FRONT_MEMBER_*`, `SPEEDYSPEC_FRONT_MAX_MEMBER_POOLS`
  and `SPEEDYSPEC_FRONT_IDLE_SECS`. An app's own `env` value for any of these is replaced. `idle_timeout` has no
  front equivalent: the front keeps its hub workers until they are recycled. None of these reach a worker's
  environment: PHP's `getenv()` never sees the front's settings or its internal socket.
- **The server's own calls have their own limit.** `request_timeout` bounds visitors' requests only. The server
  writes `SPEEDYSPEC_FRONT_INTERNAL_TIMEOUT_SECS`, the longest of `[switch] migrate_timeout`, the app's
  `cron.timeout`, `[gate] timeout` and `[health] timeout` (and never less than `request_timeout`), and the front
  bounds every call on its internal socket by it, so a migration or a long cron run is not cut off.
- **The server's own calls keep their lanes.** The front gets a second socket, `SPEEDYSPEC_FRONT_INTERNAL_LISTEN`,
  beside its main one in the release's private socket directory, served by reserved hub workers per lane (probe,
  calls, cron), as the pool's internal workers are. Each call names its lane in a param the front reads on that socket
  alone; on the main socket it is stripped like every `SPEEDYSPEC_*` param, so a visitor can never reach a lane. The
  socket's mode does not keep member code out (see the trust model below): the front serves only calls the server
  tagged. A front run by Nginx or Apache leaves the internal socket unset and runs no lane workers; a front given an
  internal socket without its key refuses to start.
- **Worker reports go through.** The front reads each hub worker's after-request report (recycling it past
  `memory_limit` or with a poisoned engine) and passes it on, so the server's cron scheduler still hears `next_cron`.
  A member's report stays in the front.
- **Retiring drains it.** A retired release's front gets SIGTERM after the drain grace: it stops accepting, finishes
  its open requests, stops its workers and exits (killed if it is still running the longer of the request and
  internal timeouts later, so a migration under way finishes).

Events: `php_front_started`, `php_front_drained`, and the front's own lines (`php_front_worker_recycled`,
`php_front_draining`, …).

### Trust model: members are untrusted, and share the front's OS user

A connected installation's PHP (a member) is untrusted code, and today it runs as the same OS user as the front, its
hub workers and every other member. File modes and the private socket directory keep other users out, not members.
So:

- **Run the front under a dedicated OS user**, used for nothing else, and keep the installations root
  (`SPEEDYSPEC_INSTALLATIONS_ROOT`, default `/usr/speedyspec`, one `/usr/speedyspec/{uuid}` per installation)
  readable by that user alone.
- **Members can read each other.** Every member shares that user, so one member's code can read another's
  `wp-content` and `secrets/master.key`, call another member's worker sockets, and signal (or, where Yama allows,
  ptrace) the front. Per-member OS users are a planned follow-up; until then, connect only installations whose code you
  trust as much as each other's.
- **What members cannot do** is act as speedyspec-server or the front. Three checks hold that line, none of which
  rests on a socket's mode:
  - **The internal key and the internal-call tag.** When the server starts a front it generates a key for that front
    alone and passes it in the spec on standard input only (`SPEEDYSPEC_FRONT_INTERNAL_KEY`; never in argv or any
    process environment). The front takes it out of the spec before any worker starts, so no worker, hub or member,
    ever holds it. Each of the server's calls on the internal socket carries a tag (`SPEEDYSPEC_FRONT_CALL`: a counter
    and an HMAC under that key over the lane, the counter and every param), and the front checks it before it reads
    the lane or the client address. A call without a valid tag, or with one already used, is answered 403
    `ss_front_internal_refused` (event `php_front_internal_refused`) and its connection closed.
  - **The hop tag.** The front tags every request it sends a hub or lane worker (`SPEEDYSPEC_FRONT_HOP`: a counter and
    an HMAC under a key derived from the front's own key, which members never get, over the worker's socket, the
    counter and every param). A hub or lane worker refuses any request without a valid, newer tag before any script
    runs: 403 `ss_front_hop_refused` (event `php_worker_hop_refused`), connection closed. Member workers' sockets carry
    no tag yet; that goes with per-member users.
  - **No server address on the public socket.** The hub knows the server's own calls (the gate's revocation feed,
    migrations, cron) by an empty `REMOTE_ADDR`. On the front's main socket an empty or missing `REMOTE_ADDR` becomes
    `0.0.0.0`, so only a tagged call on the internal socket can carry an empty one.
- **Occupation is not stopped.** Member code can hold a worker's socket open without sending, or signal the front; the
  tags stop impersonation, not denial of service.

## Scheduled cron calls

The server calls an app's `php.cron` path (internal, `GET <path>?budget=<seconds>`, on the cron worker) when the app
says it is next due: every worker report may carry `next_cron`, the earliest Unix time the request learned, and the
app's scheduler wakes then. Any PHP code can report one with `\SpeedySpec\Runtime\report_next_wake( int $timestamp )`;
the runtime's native WordPress cron does so whenever it writes the `cron` option, and its runner when it finishes. The
server never reads the app's data: it knows a path, a time and a number in a report.

```toml
[app.admin-api.php.cron]
enabled = true          # default: call when the live release declares php.cron
max_interval = "60s"    # the longest wait between calls, however late the app says it is next due
timeout = "120s"        # one call's limit
budget = "30s"          # how long a call may run due events before it stops and asks to be called again
```

A report moves the next call earlier, never later; calls are at least a second apart and one at a time. A failed call
is retried after 5 s, doubling up to `max_interval`. No call is made while the app is in maintenance. Every replica
runs its own scheduler; the app makes sure each due event runs once (WordPress's runner claims each event with a
compare-and-swap write), so replicas never coordinate. `max_interval` is how a replica notices events scheduled
through another replica.

A `2xx` answer may list follow-up calls: a JSON body `{"calls": ["<query>", …]}`. The scheduler then calls the cron
path again for each, in order, with `&<query>` after `budget`, and does not follow lists those calls answer. It stops
the list when the app enters maintenance, the generation starts draining, the live release declares no cron path, or
`max_interval` has passed since the round began (the next round then starts after the last follow-up called, so no
entry always comes last, and calls the app's own path on time). A failed follow-up is logged
(`php_cron_follow_up_failed`) and the list goes on. Any other body is no follow-ups; at most 10 000 are kept, an entry
with `#` or a line break is dropped, and the whole answer must fit the 1 MiB limit on internal answers. A declared path
that already has a query gets `&budget=…`.

On a multisite network this runs every active site's due events (not spam, deleted or archived ones), each in a request
booted as that site, with its own plugins and theme, so no site waits for a visit as it would in WordPress.

A release prepared with `speedyspec_wp_cron_php::prepare_release` ships the endpoint as `speedyspec-cron.php` at its
root, and replaces `wp-cron.php` with a file that answers 404, so visitors cannot start a run on any app built from it.
Its manifest declares `"php": { "cron": { "path": "/speedyspec-cron.php" } }` (no `internal` entry is needed for
`wp-cron.php`). The endpoint also answers 404 to a request with a client address, since the server's internal calls
carry none. On each call it:

1. On a call with `site`, `host` and `path`: sets `$_SERVER['HTTP_HOST']` to `host` and `$_SERVER['REQUEST_URI']` to
   `path` before loading WordPress (as WP-CLI's `--url` does), and answers `409` if `get_current_blog_id()` is not
   `site` once it has booted (a domain mapping that resolves elsewhere).
2. Defines `DOING_CRON` and calls `SpeedySpec\WpCron\run_due_events($budget)`, which runs the current site's events.
3. On a call without `site`: answers `{"calls": SpeedySpec\WpCron\due_sites()}`. `due_sites()` reads the other sites'
   `cron` options (through `switch_to_blog()`, running nothing) and returns `site=<id>&host=<domain>&path=<path>` for
   each with an event due now, from `get_sites()` on the current network, as many as fit in 512 KiB (the rest are
   listed by later calls). A site whose switch or read fails is skipped. It also reports the earliest future time
   across the sites, so the server wakes for the next one. `budget` may be passed as `$_GET['budget']` is (a string).

It answers JSON: the run's summary (`ran`, `claimed_by_others`, `unclaimed`, `next`) and `calls` (`[]` on a follow-up
or a single site).

## Health and maintenance

A php release may name its probes: `"php": { "health": { "live": "/healthz", "ready": "/readyz" } }`. The server calls
both every `health.interval`; `health.fail_after` failed rounds in a row (a non-200 answer, or none within
`health.timeout`) mark the app unhealthy, `health.pass_after` passed rounds end it. An unhealthy app makes `/readyz`
answer 503, so a load balancer stops sending this replica traffic.

Failing health is an outage, not maintenance: an unhealthy app answers a plain `503 service unavailable`, with no
`Retry-After` and no maintenance page, without reaching PHP. While the gate app fails its health checks, every gated
mount answers the same. If every replica is unhealthy at once (a shared database is down), the load balancer has no
ready replica and answers its own 5xx; either way the visitor sees a server error.

Maintenance is planned, per app, and on while any of these is: the admin API's site state (for `gate.maintenance_apps`,
or every app), a switch to a release that migrates (or one whose migration failed), or an operator's
`speedyspec-server maintenance on [app...]` (`off`, and `clear` to end a failed migration's too; in the state file, so
it survives restarts). An app in maintenance answers 503 with `Retry-After`: the maintenance page of the static app it
names (`app.<id>.maintenance_page`; that release's `"static": { "maintenance_page": "maintenance.html" }`, one
self-contained file held in memory), or a small JSON body. Maintenance wins over failing health: an app in both shows
its maintenance page.

The admin API's site maintenance never applies to the admin itself (the gate app and every app behind a
`signed-in` mount), even when `gate.maintenance_apps` names it: admins sign in and turn it off there, or use the CLI.
The admin goes into maintenance only for a moment: while one of its own releases migrates, an operator's
`maintenance on`, or while the admin API is down (which needs the CLI to fix anyway).

## The admin gate

`access.implementation = "gate"` checks every request to a `signed-in` mount. The live release's access rules decide
first (`"static"` or `"php"` section, `"access": [...]`, the first match winning):

```json
"access": [
  { "match": "", "public": "always" },
  { "match": "signin/**", "public": "always" },
  { "match": "install/**", "public": "not-installed" },
  { "match": "components/{page}/**", "page": "{page}" }
]
```

A pattern is a glob over the path below the mount (`**` across `/`, `*` within a segment, `{page}` a page id,
`<namespace>/<name>`). `public` is `always`, `not-installed` (only while the site is not installed) or `maintenance`
(only while the app is in maintenance); a conditional entry whose condition does not hold answers 404 to everyone.
Anything no rule matches needs sign-in.

Then the gate app (`[gate] app`, the admin API) is asked, at the paths its release names
(`"php": { "gate": { "version": 1, "site": ..., "session": ..., "changes": ... } }`; a gate-app release without it, or
of another version, is refused):

- `GET site` → `{ "installed": bool, "maintenance": bool }`, remembered for `gate.site_ttl`.
- `GET session`, with only the visitor's `Cookie` → `200 { "user": { "id": n }, "pages": ["core/general", ...] }`, or
  `401`. Anything else is not signed in. Signed-in answers are remembered for `gate.session_ttl`, keyed by a hash of
  the whole `Cookie` header; concurrent checks share one call; beyond `gate.max_pending` uncached checks a request gets
  503.
- `GET changes?since=<cursor>` → `{ "cursor": "...", "users": [ids] }` or `{ "cursor": "...", "reset": true }`, polled
  every `gate.poll`: the users named are asked again. While the feed fails, nothing is remembered.

Not signed in is 401, signed in without a page 403, a disabled entry 404, and every gated response is
`Cache-Control: private, no-store`. A gate-app response that clears a cookie its request sent (a sign-out) forgets that
answer before the client hears of it.

## Migrations

`"php": { "switch": { "maintenance": "self", "migrate": "/migrate.php" } }` (or `"site"`) migrates on switch: the server
prepares the new release, turns maintenance on, `POST`s the migrate path to the prepared release (up to
`switch.migrate_timeout`, 2xx is success), then switches and ends maintenance. A failed migration keeps the old release
live and maintenance on until `speedyspec-server release retry-migration <app>` or `maintenance clear <app>`. In cluster
mode the leader migrates once, before any replica switches; on independent replicas each replica migrates, so a
migration must be safe to run more than once and at the same time (a database lock in the app). A release that migrates
must leave the database usable by the release before it, so a rollback stays instant.
