# speedyspec-admin-extensions

The admin's extension routes under `ss-admin-api/v1` (plugins, themes, their installers, the file editor and the
filesystem credentials), in plain Rust over ports.

- The ports a route reads through: the plugins, themes, filesystem, file editor, upgrader, uploaded packages,
  updates and extension directory contracts, each optional (an unbound area answers `501 ss_admin_unavailable` with
  `data.area` for a write), with the options, metadata, identity, hooks and the classic screen entry always bound.
- The WordPress helpers with no Rust port yet (`__`, `sanitize_key`, `wp_kses`, `esc_url_raw`, …), one port method
  each, implemented in PHP by `speedyspec-admin-php`.
- What every route shares: WordPress's REST errors (`rest_not_logged_in`, capability refusals, the text errors of
  classic functions), `validate_file()`, the Plugins list query and location, and typed reads of a
  `plugins_api()`/`themes_api()` answer.
- The filesystem credentials every package write shares: their resolution (`request_filesystem_credentials()`'s
  rules over the request's fields), the Connection Information form, `fs_credentials_required`, and the removal of
  passwords and keys from any text an answer carries; and the `filesystem-credentials` route.
- The answer builders a package write's answer carries for its screen: the registry over the
  `wp_admin_plugin_answer_builders` and `wp_admin_theme_answer_builders` filters (Rust defaults as marker strings, a
  plugin's PHP callable adapted by `speedyspec-admin-php`), the `import` and `theme-install` parts, and the theme
  directory's card.

The crate is pure Rust: it depends on contracts, `speedyspec-admin` and `speedyspec-admin-shell` only, and builds
and tests without PHP.
