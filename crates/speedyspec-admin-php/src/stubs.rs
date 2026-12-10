//! The area's PHP surface, for PHPStorm stubs.

use speedyspec_php_stubs::{StubFunction, StubParam};

fn p(name: &str, ty: &str, default: Option<&str>) -> StubParam {
    StubParam {
        name: name.into(),
        ty: (!ty.is_empty()).then(|| ty.into()),
        default: default.map(Into::into),
        by_ref: false,
    }
}

fn f(name: &str, params: Vec<StubParam>, returns: &str, doc: &str) -> StubFunction {
    StubFunction {
        name: name.into(),
        params,
        returns: (!returns.is_empty()).then(|| returns.into()),
        doc: doc.into(),
    }
}

/// The parameters of `add_{x}_page()`.
fn page_params() -> Vec<StubParam> {
    vec![
        p("page_title", "string", None),
        p("menu_title", "string", None),
        p("capability", "string", None),
        p("menu_slug", "string", None),
        p("callback", "callable|string", Some("''")),
        p("position", "int|float|null", Some("null")),
    ]
}

pub(crate) fn stubs() -> Vec<StubFunction> {
    let mut out = vec![
        f(
            "register_admin_page",
            vec![p("path", "", None), p("args", "", None)],
            "bool",
            "Registers a native admin page.",
        ),
        f(
            "unregister_admin_page",
            vec![p("path", "", None)],
            "bool",
            "Unregisters a native admin page.",
        ),
        f(
            "register_admin_component_replacement",
            vec![
                p("contract_id", "", None),
                p("module", "", None),
                p("args", "", Some("array()")),
            ],
            "bool",
            "Replaces a component contract with a plugin's module.",
        ),
        f(
            "register_admin_slot_module",
            vec![
                p("contract_id", "", None),
                p("slot", "", None),
                p("module", "", None),
                p("priority", "", Some("10")),
            ],
            "bool",
            "Renders a plugin's module in a component's slot.",
        ),
        f(
            "register_admin_help_tab",
            vec![p("path", "string", None), p("args", "array", None)],
            "bool",
            "Registers a help tab for an admin page.",
        ),
        f(
            "unregister_admin_help_tab",
            vec![
                p("path", "string", None),
                p("id", "string", None),
                p("context", "string", Some("'site'")),
            ],
            "bool",
            "Unregisters a help tab.",
        ),
        f(
            "register_admin_help_sidebar",
            vec![
                p("path", "string", None),
                p("content", "string", None),
                p("context", "string", Some("'site'")),
            ],
            "void",
            "Sets an admin page's help sidebar.",
        ),
        f(
            "wp_admin_redirect_target",
            vec![p("url", "string", None), p("fallback", "string", None)],
            "array",
            "Gives the target of a redirect as the detached admin follows it: `redirect` (a safe path relative to the admin) or `location` (an absolute URL), the other null.",
        ),
        f(
            "_wp_admin_remember_admin_init_redirect",
            vec![p("location", "", None)],
            "mixed",
            "Remembers where a redirect during the guarded admin_init goes; the location is returned unchanged.",
        ),
        f(
            "_wp_admin_admin_init_exit_response",
            vec![],
            "array|null",
            "The answer for a request that ended during the guarded admin_init, or null when the guard is not on.",
        ),
        f(
            "_wp_admin_exit_handler",
            vec![],
            "void",
            "Answers an admin API request that plugin code ended with exit (a classic screen, or the guarded admin_init) with its JSON, discarding what was buffered (a shutdown function).",
        ),
        f(
            "_wp_admin_die_handler",
            vec![p("handler", "", None)],
            "mixed",
            "The wp_die() handler while the detached admin runs a classic screen's callbacks: _wp_admin_throw_die, else the handler unchanged.",
        ),
        f(
            "_wp_admin_throw_die",
            vec![
                p("message", "", Some("''")),
                p("title", "", Some("''")),
                p("args", "", Some("array()")),
            ],
            "never",
            "Records the wp_die() message and throws a RuntimeException instead of ending the request.",
        ),
        f(
            "_wp_admin_redirect_filter",
            vec![p("location", "", None), p("status", "", Some("302"))],
            "mixed",
            "The admin's one wp_redirect filter: records the redirect and throws while a classic screen's callback runs, remembers it during the guarded admin_init; otherwise the location is returned unchanged.",
        ),
        f(
            "_wp_admin_upload_prefilters_ran",
            vec![p("file", "array", None)],
            "array",
            "Puts the wp_die() handlers back once the upload's prefilters ran (a wp_handle_upload_prefilter filter at PHP_INT_MAX, while the media upload route runs), so that only a prefilter's wp_die() is the upload's failure; the file is returned unchanged.",
        ),
        f(
            "_wp_admin_answer_guard_echo",
            vec![p("result", "", None)],
            "mixed",
            "Closes the extension routes' answer guard as the REST server is about to echo its answer (a rest_pre_echo_response filter); the result is returned unchanged.",
        ),
        f(
            "_wp_admin_answer_guard_serve",
            vec![
                p("served", "", None),
                p("result", "", None),
                p("request", "", None),
                p("server", "", None),
            ],
            "mixed",
            "Closes the extension routes' answer guard as the REST server serves the answer (a rest_pre_serve_request filter): the dispatch ended without an exit, and the native REST server fires no rest_pre_echo_response; served is returned unchanged.",
        ),
        f(
            "_ss_admin_allowed_http_origins",
            vec![p("origins", "", None)],
            "mixed",
            "Adds the detached admin's allowed origins (SPEEDYSPEC_ADMIN_ORIGINS) to the allowed HTTP origins: the exact ones, and the request's Origin when a subdomain pattern allows it (an allowed_http_origins filter).",
        ),
        f(
            "_ss_admin_base_admin_url",
            vec![p("url", "", None)],
            "mixed",
            "Puts an admin URL on the request's accepted X-SS-Admin-Base (an admin_url filter).",
        ),
        f(
            "_ss_admin_base_network_admin_url",
            vec![p("url", "", None)],
            "mixed",
            "Puts a network admin URL on the request's accepted X-SS-Admin-Base (a network_admin_url filter).",
        ),
        f(
            "_ss_admin_base_user_admin_url",
            vec![p("url", "", None)],
            "mixed",
            "Puts a user admin URL on the request's accepted X-SS-Admin-Base (a user_admin_url filter).",
        ),
        f(
            "_ss_admin_allowed_redirect_hosts",
            vec![p("hosts", "", None)],
            "mixed",
            "Adds the hosts of the detached admin's allowed origins and of the request's accepted X-SS-Admin-Base to the allowed redirect hosts (an allowed_redirect_hosts filter).",
        ),
        f(
            "_ss_admin_bearer_determine_current_user",
            vec![p("input_user", "", None)],
            "mixed",
            "On an API request, makes the user of a verified Authorization: Bearer session token the current user; a refused token is recorded (a determine_current_user filter, at 20).",
        ),
        f(
            "_ss_admin_bearer_authentication_errors",
            vec![p("result", "", None)],
            "mixed",
            "Answers true for a verified bearer session token, and a 401 ss_admin_invalid_session WP_Error for a refused one (a rest_authentication_errors filter, at 90).",
        ),
        f(
            "_ss_admin_member_determine_current_user",
            vec![p("input_user", "", None)],
            "mixed",
            "In a connected installation's worker, the local user the runtime front's verified assertion names (linked, or created, with the grant's role applied), else false, whatever the input (a determine_current_user filter, at 19 and last).",
        ),
        f(
            "_ss_admin_member_authentication_errors",
            vec![p("result", "", None)],
            "mixed",
            "In a connected installation's worker, true once the front's assertion signed someone in; else its WP_Error (401 ss_admin_invalid_assertion, 403 ss_admin_no_local_user, 501 ss_admin_unavailable), whatever came before (a rest_authentication_errors filter, at 90).",
        ),
        f(
            "_ss_admin_member_route_guard",
            vec![p("wp", "", None)],
            "void",
            "In a connected installation's worker, ends the request with WordPress's 404 rest_no_route when the parsed rest_route is missing, empty or outside ss-admin-api/v1 (a parse_request action, first, before rest_api_loaded).",
        ),
        f(
            "_ss_admin_member_request_guard",
            vec![
                p("result", "", None),
                p("server", "", None),
                p("request", "", None),
            ],
            "mixed",
            "In a connected installation's worker, a 404 rest_no_route WP_Error when the outermost request the REST server serves is outside ss-admin-api/v1, the refusal's WP_Error when the assertion was refused (its database session not locked read-only among them), a 403 ss_admin_read_only WP_Error for a read-only user's write (any method but GET, HEAD, OPTIONS) on any request, else the result as it came (a rest_pre_dispatch filter, last: before Plain, operation and legacy routes).",
        ),
        f(
            "_ss_admin_blog_guard",
            vec![
                p("result", "", None),
                p("server", "", None),
                p("request", "", None),
            ],
            "mixed",
            "Enters the blog the request addresses (SPEEDYSPEC_MEMBER_BLOG) for the signed-in user, once per request: a 403 ss_admin_site_forbidden WP_Error unless the user is on that blog or is a super admin of an existing one (and, in a connected installation's worker, the assertion was signed for that blog), a 501 ss_admin_unavailable WP_Error when MySites is not bound, else the result as it came (a rest_pre_dispatch filter, last).",
        ),
        f(
            "_ss_admin_restore_blog",
            vec![],
            "void",
            "Restores the blog _ss_admin_blog_guard entered (a shutdown function; the request's end restores it too).",
        ),
        f(
            "_ss_admin_no_batch",
            vec![p("endpoints", "array", None)],
            "array",
            "Removes allow_batch from every ss-admin-api/v1 route and its handlers, so /batch/v1 refuses them (a rest_endpoints filter, last).",
        ),
        f(
            "_ss_admin_forced_locale",
            vec![p("locale", "", None)],
            "mixed",
            "Answers the locale the admin's translations route reads a script's translations for, else the value passed on (a pre_determine_locale filter, last, only while that read runs).",
        ),
        f(
            "_ss_admin_privacy_export_page",
            vec![
                p("response", "", None),
                p("exporter_index", "", None),
                p("email_address", "", None),
                p("page", "", None),
                p("request_id", "", None),
                p("send_as_email", "", None),
                p("exporter_key", "", None),
            ],
            "mixed",
            "Core's export page step (wp_privacy_process_personal_data_export_page()) over the bound personal data pages: the page answer, or the request ended with wp_send_json_error() (a wp_privacy_personal_data_export_page filter, at 10, attached only while an export step fires it).",
        ),
        f(
            "_ss_admin_privacy_erasure_page",
            vec![
                p("response", "", None),
                p("eraser_index", "", None),
                p("email_address", "", None),
                p("page", "", None),
                p("request_id", "", None),
            ],
            "mixed",
            "Core's erasure page step (wp_privacy_process_personal_data_erasure_page()) over the bound personal data pages: the page answer, or the request ended with wp_send_json_error() (a wp_privacy_personal_data_erasure_page filter, at 10, attached only while an erase step fires it).",
        ),
        f(
            "_ss_admin_privacy_default_first_exporters",
            vec![p("exporters", "", None)],
            "mixed",
            "Adds core's user personal data exporter, as the bound personal data pages give it (a wp_privacy_personal_data_exporters filter, at 1, while they are bound).",
        ),
        f(
            "_ss_admin_privacy_default_exporters",
            vec![p("exporters", "", None)],
            "mixed",
            "Adds core's comments and media personal data exporters, then any other the bound personal data pages give, in default-filters.php's order (a wp_privacy_personal_data_exporters filter, at 10, while they are bound).",
        ),
        f(
            "_ss_admin_privacy_default_erasers",
            vec![p("erasers", "", None)],
            "mixed",
            "Adds core's personal data erasers, as the bound personal data pages give them (a wp_privacy_personal_data_erasers filter, at 10, while they are bound).",
        ),
        f(
            "_ss_admin_gate_dispatch",
            vec![p("wp", "WP", None)],
            "void",
            "Answers the admin gate's endpoints and the public probes at the app's root (a parse_request action, first), ending the request; any other request passes on.",
        ),
        f(
            "_ss_admin_core_page_data_callback",
            vec![
                p("callback", "", None),
                p("path", "string", None),
                p("context", "string", None),
            ],
            "mixed",
            "Null for a site core page whose data SpeedySpec gives from Rust this request, so it is registered without a PHP data callback; the callback unchanged otherwise (a wp_admin_core_page_data_callback filter, on a request whose registrars gave Rust page data).",
        ),
        f(
            "_ss_admin_guard_after_switch_theme",
            vec![],
            "void",
            "On an ss-admin-api/v1 request, unless WordPress's own _wp_admin_guard_after_switch_theme() is hooked, buffers what after_switch_theme callbacks print and turns a redirect and exit into an admin_init_redirect answer (an after_switch_theme action, first).",
        ),
        f(
            "_ss_admin_end_after_switch_theme_guard",
            vec![],
            "void",
            "Ends the guard _ss_admin_guard_after_switch_theme() started and discards what the callbacks printed (an after_switch_theme action, last).",
        ),
        f(
            "_ss_admin_members_deleted_user",
            vec![p("id", "int", None)],
            "void",
            "Removes a deleted hub user's grants and links on connected sites (a deleted_user action; on a multisite, wpmu_delete_user does instead). Every worker with a database adds it; it does nothing while the members tables do not exist.",
        ),
        f(
            "_ss_admin_members_wpmu_delete_user",
            vec![p("id", "int", None)],
            "void",
            "Removes a hub user's grants and links on connected sites as the user is deleted from the network (a wpmu_delete_user action). Every worker with a database adds it; it does nothing while the members tables do not exist.",
        ),
        f(
            "add_menu_page",
            vec![
                p("page_title", "string", None),
                p("menu_title", "string", None),
                p("capability", "string", None),
                p("menu_slug", "string", None),
                p("callback", "callable|string", Some("''")),
                p("icon_url", "string", Some("''")),
                p("position", "int|float|null", Some("null")),
            ],
            "string",
            "Adds a top-level menu page.",
        ),
        f(
            "add_submenu_page",
            {
                let mut params = vec![p("parent_slug", "string", None)];
                params.extend(page_params());
                params
            },
            "string|false",
            "Adds a submenu page.",
        ),
    ];
    for (name, parent) in [
        ("add_management_page", "Tools"),
        ("add_options_page", "Settings"),
        ("add_theme_page", "Appearance"),
        ("add_plugins_page", "Plugins"),
        ("add_users_page", "Users (or Profile)"),
        ("add_dashboard_page", "Dashboard"),
        ("add_posts_page", "Posts"),
        ("add_media_page", "Media"),
        ("add_links_page", "Links"),
        ("add_pages_page", "Pages"),
        ("add_comments_page", "Comments"),
    ] {
        out.push(f(
            name,
            page_params(),
            "string|false",
            &format!("Adds a submenu page to the {parent} menu."),
        ));
    }
    out.extend([
        f("remove_menu_page", vec![p("menu_slug", "string", None)], "array|false", "Removes a top-level admin menu."),
        f(
            "remove_submenu_page",
            vec![p("menu_slug", "string", None), p("submenu_slug", "string", None)],
            "array|false",
            "Removes an admin submenu.",
        ),
        f(
            "menu_page_url",
            vec![p("menu_slug", "string", None), p("display", "bool", Some("true"))],
            "string",
            "Gets the URL to access a particular menu page based on the slug it was registered with.",
        ),
        f("get_admin_page_parent", vec![p("parent_page", "string", Some("''"))], "string", "Gets the parent file of the current admin page."),
        f(
            "get_plugin_page_hook",
            vec![p("plugin_page", "string", None), p("parent_page", "string", None)],
            "string|null",
            "Gets the hook attached to the administrative page of a plugin.",
        ),
        f(
            "get_plugin_page_hookname",
            vec![p("plugin_page", "string", None), p("parent_page", "string", None)],
            "string",
            "Gets the hook name for the administrative page of a plugin.",
        ),
    ]);
    out
}
