<?php
/**
 * SpeedySpec admin API
 *
 * PHPStorm stubs: declarations only, implemented natively by SpeedySpec. Never loaded.
 */

/**
 * Registers a native admin page.
 */
function register_admin_page($path, $args): bool {}

/**
 * Unregisters a native admin page.
 */
function unregister_admin_page($path): bool {}

/**
 * Replaces a component contract with a plugin's module.
 */
function register_admin_component_replacement($contract_id, $module, $args = array()): bool {}

/**
 * Renders a plugin's module in a component's slot.
 */
function register_admin_slot_module($contract_id, $slot, $module, $priority = 10): bool {}

/**
 * Registers a help tab for an admin page.
 */
function register_admin_help_tab(string $path, array $args): bool {}

/**
 * Unregisters a help tab.
 */
function unregister_admin_help_tab(string $path, string $id, string $context = 'site'): bool {}

/**
 * Sets an admin page's help sidebar.
 */
function register_admin_help_sidebar(string $path, string $content, string $context = 'site'): void {}

/**
 * Gives the target of a redirect as the detached admin follows it: `redirect` (a safe path relative to the admin) or `location` (an absolute URL), the other null.
 */
function wp_admin_redirect_target(string $url, string $fallback): array {}

/**
 * Remembers where a redirect during the guarded admin_init goes; the location is returned unchanged.
 */
function _wp_admin_remember_admin_init_redirect($location): mixed {}

/**
 * The answer for a request that ended during the guarded admin_init, or null when the guard is not on.
 */
function _wp_admin_admin_init_exit_response(): array|null {}

/**
 * Answers an admin API request that plugin code ended with exit (a classic screen, or the guarded admin_init) with its JSON, discarding what was buffered (a shutdown function).
 */
function _wp_admin_exit_handler(): void {}

/**
 * The wp_die() handler while the detached admin runs a classic screen's callbacks: _wp_admin_throw_die, else the handler unchanged.
 */
function _wp_admin_die_handler($handler): mixed {}

/**
 * Records the wp_die() message and throws a RuntimeException instead of ending the request.
 */
function _wp_admin_throw_die($message = '', $title = '', $args = array()): never {}

/**
 * The admin's one wp_redirect filter: records the redirect and throws while a classic screen's callback runs, remembers it during the guarded admin_init; otherwise the location is returned unchanged.
 */
function _wp_admin_redirect_filter($location, $status = 302): mixed {}

/**
 * Puts the wp_die() handlers back once the upload's prefilters ran (a wp_handle_upload_prefilter filter at PHP_INT_MAX, while the media upload route runs), so that only a prefilter's wp_die() is the upload's failure; the file is returned unchanged.
 */
function _wp_admin_upload_prefilters_ran(array $file): array {}

/**
 * Closes the extension routes' answer guard as the REST server is about to echo its answer (a rest_pre_echo_response filter); the result is returned unchanged.
 */
function _wp_admin_answer_guard_echo($result): mixed {}

/**
 * Closes the extension routes' answer guard as the REST server serves the answer (a rest_pre_serve_request filter): the dispatch ended without an exit, and the native REST server fires no rest_pre_echo_response; served is returned unchanged.
 */
function _wp_admin_answer_guard_serve($served, $result, $request, $server): mixed {}

/**
 * Adds the detached admin's allowed origins (SPEEDYSPEC_ADMIN_ORIGINS) to the allowed HTTP origins: the exact ones, and the request's Origin when a subdomain pattern allows it (an allowed_http_origins filter).
 */
function _ss_admin_allowed_http_origins($origins): mixed {}

/**
 * Puts an admin URL on the request's accepted X-SS-Admin-Base (an admin_url filter).
 */
function _ss_admin_base_admin_url($url): mixed {}

/**
 * Puts a network admin URL on the request's accepted X-SS-Admin-Base (a network_admin_url filter).
 */
function _ss_admin_base_network_admin_url($url): mixed {}

/**
 * Puts a user admin URL on the request's accepted X-SS-Admin-Base (a user_admin_url filter).
 */
function _ss_admin_base_user_admin_url($url): mixed {}

/**
 * Adds the hosts of the detached admin's allowed origins and of the request's accepted X-SS-Admin-Base to the allowed redirect hosts (an allowed_redirect_hosts filter).
 */
function _ss_admin_allowed_redirect_hosts($hosts): mixed {}

/**
 * On an API request, makes the user of a verified Authorization: Bearer session token the current user; a refused token is recorded (a determine_current_user filter, at 20).
 */
function _ss_admin_bearer_determine_current_user($input_user): mixed {}

/**
 * Answers true for a verified bearer session token, and a 401 ss_admin_invalid_session WP_Error for a refused one (a rest_authentication_errors filter, at 90).
 */
function _ss_admin_bearer_authentication_errors($result): mixed {}

/**
 * In a connected installation's worker, the local user the runtime front's verified assertion names (linked, or created, with the grant's role applied), else false, whatever the input (a determine_current_user filter, at 19 and last).
 */
function _ss_admin_member_determine_current_user($input_user): mixed {}

/**
 * In a connected installation's worker, true once the front's assertion signed someone in; else its WP_Error (401 ss_admin_invalid_assertion, 403 ss_admin_no_local_user, 501 ss_admin_unavailable), whatever came before (a rest_authentication_errors filter, at 90).
 */
function _ss_admin_member_authentication_errors($result): mixed {}

/**
 * In a connected installation's worker, ends the request with WordPress's 404 rest_no_route when the parsed rest_route is missing, empty or outside ss-admin-api/v1 (a parse_request action, first, before rest_api_loaded).
 */
function _ss_admin_member_route_guard($wp): void {}

/**
 * In a connected installation's worker, a 404 rest_no_route WP_Error when the outermost request the REST server serves is outside ss-admin-api/v1, the refusal's WP_Error when the assertion was refused (its database session not locked read-only among them), a 403 ss_admin_read_only WP_Error for a read-only user's write (any method but GET, HEAD, OPTIONS) on any request, else the result as it came (a rest_pre_dispatch filter, last: before Plain, operation and legacy routes).
 */
function _ss_admin_member_request_guard($result, $server, $request): mixed {}

/**
 * Enters the blog the request addresses (SPEEDYSPEC_MEMBER_BLOG) for the signed-in user, once per request: a 403 ss_admin_site_forbidden WP_Error unless the user is on that blog or is a super admin of an existing one (and, in a connected installation's worker, the assertion was signed for that blog), a 501 ss_admin_unavailable WP_Error when MySites is not bound, else the result as it came (a rest_pre_dispatch filter, last).
 */
function _ss_admin_blog_guard($result, $server, $request): mixed {}

/**
 * Restores the blog _ss_admin_blog_guard entered (a shutdown function; the request's end restores it too).
 */
function _ss_admin_restore_blog(): void {}

/**
 * Removes allow_batch from every ss-admin-api/v1 route and its handlers, so /batch/v1 refuses them (a rest_endpoints filter, last).
 */
function _ss_admin_no_batch(array $endpoints): array {}

/**
 * Answers the locale the admin's translations route reads a script's translations for, else the value passed on (a pre_determine_locale filter, last, only while that read runs).
 */
function _ss_admin_forced_locale($locale): mixed {}

/**
 * Core's export page step (wp_privacy_process_personal_data_export_page()) over the bound personal data pages: the page answer, or the request ended with wp_send_json_error() (a wp_privacy_personal_data_export_page filter, at 10, attached only while an export step fires it).
 */
function _ss_admin_privacy_export_page($response, $exporter_index, $email_address, $page, $request_id, $send_as_email, $exporter_key): mixed {}

/**
 * Core's erasure page step (wp_privacy_process_personal_data_erasure_page()) over the bound personal data pages: the page answer, or the request ended with wp_send_json_error() (a wp_privacy_personal_data_erasure_page filter, at 10, attached only while an erase step fires it).
 */
function _ss_admin_privacy_erasure_page($response, $eraser_index, $email_address, $page, $request_id): mixed {}

/**
 * Adds core's user personal data exporter, as the bound personal data pages give it (a wp_privacy_personal_data_exporters filter, at 1, while they are bound).
 */
function _ss_admin_privacy_default_first_exporters($exporters): mixed {}

/**
 * Adds core's comments and media personal data exporters, then any other the bound personal data pages give, in default-filters.php's order (a wp_privacy_personal_data_exporters filter, at 10, while they are bound).
 */
function _ss_admin_privacy_default_exporters($exporters): mixed {}

/**
 * Adds core's personal data erasers, as the bound personal data pages give them (a wp_privacy_personal_data_erasers filter, at 10, while they are bound).
 */
function _ss_admin_privacy_default_erasers($erasers): mixed {}

/**
 * Answers the admin gate's endpoints and the public probes at the app's root (a parse_request action, first), ending the request; any other request passes on.
 */
function _ss_admin_gate_dispatch(WP $wp): void {}

/**
 * Null for a site core page whose data SpeedySpec gives from Rust this request, so it is registered without a PHP data callback; the callback unchanged otherwise (a wp_admin_core_page_data_callback filter, on a request whose registrars gave Rust page data).
 */
function _ss_admin_core_page_data_callback($callback, string $path, string $context): mixed {}

/**
 * On an ss-admin-api/v1 request, unless WordPress's own _wp_admin_guard_after_switch_theme() is hooked, buffers what after_switch_theme callbacks print and turns a redirect and exit into an admin_init_redirect answer (an after_switch_theme action, first).
 */
function _ss_admin_guard_after_switch_theme(): void {}

/**
 * Ends the guard _ss_admin_guard_after_switch_theme() started and discards what the callbacks printed (an after_switch_theme action, last).
 */
function _ss_admin_end_after_switch_theme_guard(): void {}

/**
 * Removes a deleted hub user's grants and links on connected sites (a deleted_user action; on a multisite, wpmu_delete_user does instead). Every worker with a database adds it; it does nothing while the members tables do not exist.
 */
function _ss_admin_members_deleted_user(int $id): void {}

/**
 * Removes a hub user's grants and links on connected sites as the user is deleted from the network (a wpmu_delete_user action). Every worker with a database adds it; it does nothing while the members tables do not exist.
 */
function _ss_admin_members_wpmu_delete_user(int $id): void {}

/**
 * Adds a top-level menu page.
 */
function add_menu_page(string $page_title, string $menu_title, string $capability, string $menu_slug, callable|string $callback = '', string $icon_url = '', int|float|null $position = null): string {}

/**
 * Adds a submenu page.
 */
function add_submenu_page(string $parent_slug, string $page_title, string $menu_title, string $capability, string $menu_slug, callable|string $callback = '', int|float|null $position = null): string|false {}

/**
 * Adds a submenu page to the Tools menu.
 */
function add_management_page(string $page_title, string $menu_title, string $capability, string $menu_slug, callable|string $callback = '', int|float|null $position = null): string|false {}

/**
 * Adds a submenu page to the Settings menu.
 */
function add_options_page(string $page_title, string $menu_title, string $capability, string $menu_slug, callable|string $callback = '', int|float|null $position = null): string|false {}

/**
 * Adds a submenu page to the Appearance menu.
 */
function add_theme_page(string $page_title, string $menu_title, string $capability, string $menu_slug, callable|string $callback = '', int|float|null $position = null): string|false {}

/**
 * Adds a submenu page to the Plugins menu.
 */
function add_plugins_page(string $page_title, string $menu_title, string $capability, string $menu_slug, callable|string $callback = '', int|float|null $position = null): string|false {}

/**
 * Adds a submenu page to the Users (or Profile) menu.
 */
function add_users_page(string $page_title, string $menu_title, string $capability, string $menu_slug, callable|string $callback = '', int|float|null $position = null): string|false {}

/**
 * Adds a submenu page to the Dashboard menu.
 */
function add_dashboard_page(string $page_title, string $menu_title, string $capability, string $menu_slug, callable|string $callback = '', int|float|null $position = null): string|false {}

/**
 * Adds a submenu page to the Posts menu.
 */
function add_posts_page(string $page_title, string $menu_title, string $capability, string $menu_slug, callable|string $callback = '', int|float|null $position = null): string|false {}

/**
 * Adds a submenu page to the Media menu.
 */
function add_media_page(string $page_title, string $menu_title, string $capability, string $menu_slug, callable|string $callback = '', int|float|null $position = null): string|false {}

/**
 * Adds a submenu page to the Links menu.
 */
function add_links_page(string $page_title, string $menu_title, string $capability, string $menu_slug, callable|string $callback = '', int|float|null $position = null): string|false {}

/**
 * Adds a submenu page to the Pages menu.
 */
function add_pages_page(string $page_title, string $menu_title, string $capability, string $menu_slug, callable|string $callback = '', int|float|null $position = null): string|false {}

/**
 * Adds a submenu page to the Comments menu.
 */
function add_comments_page(string $page_title, string $menu_title, string $capability, string $menu_slug, callable|string $callback = '', int|float|null $position = null): string|false {}

/**
 * Removes a top-level admin menu.
 */
function remove_menu_page(string $menu_slug): array|false {}

/**
 * Removes an admin submenu.
 */
function remove_submenu_page(string $menu_slug, string $submenu_slug): array|false {}

/**
 * Gets the URL to access a particular menu page based on the slug it was registered with.
 */
function menu_page_url(string $menu_slug, bool $display = true): string {}

/**
 * Gets the parent file of the current admin page.
 */
function get_admin_page_parent(string $parent_page = ''): string {}

/**
 * Gets the hook attached to the administrative page of a plugin.
 */
function get_plugin_page_hook(string $plugin_page, string $parent_page): string|null {}

/**
 * Gets the hook name for the administrative page of a plugin.
 */
function get_plugin_page_hookname(string $plugin_page, string $parent_page): string {}
