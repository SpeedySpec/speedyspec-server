<?php
/**
 * SpeedySpec settings API
 *
 * PHPStorm stubs: declarations only, implemented natively by SpeedySpec. Never loaded.
 */

/**
 * Adds a new section to a settings page.
 */
function add_settings_section($id, $title, $callback, $page, $args = array()) {}

/**
 * Adds a new field to a section of a settings page.
 */
function add_settings_field($id, $title, $callback, $page, $section = 'default', $args = array()) {}

/**
 * Registers a settings error to be displayed to the user.
 */
function add_settings_error($setting, $code, $message, $type = 'error') {}

/**
 * Fetches settings errors registered by add_settings_error().
 *
 * @return array[]
 */
function get_settings_errors($setting = '', $sanitize = false) {}

/**
 * Displays settings errors registered by add_settings_error().
 */
function settings_errors($setting = '', $sanitize = false, $hide_on_update = false) {}

/**
 * Retrieves the options that each settings page may save through `wp-admin/options.php`.
 *
 * @return array[]
 */
function wp_get_allowed_options() {}

/**
 * Refreshes the value of the allowed options list available via the 'allowed_options' hook.
 *
 * @return array
 */
function option_update_filter($options) {}

/**
 * Adds an array of options to the list of allowed options.
 *
 * @return array
 */
function add_allowed_options($new_options, $options = '') {}

/**
 * Outputs nonce, action, and option_page fields for a settings page.
 */
function settings_fields($option_group) {}

/**
 * Prints out all settings sections added to a particular settings page.
 */
function do_settings_sections($page) {}

/**
 * Prints out the settings fields for a particular settings section.
 */
function do_settings_fields($page, $section) {}
