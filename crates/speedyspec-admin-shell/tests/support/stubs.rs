//! The shell helpers a test's fakes never reach, as `unimplemented!()` (`helper_stubs!()` in an `impl ShellHelpers`
//! block): the plugin screen posts' helpers (Task 17), for the fakes of the routes that do not post.

macro_rules! helper_stubs {
    () => {
        fn sanitize_text_field(&self, _: &str) -> String {
            unimplemented!()
        }
        fn set_transient(
            &self,
            _: &str,
            _: speedyspec_wp_hooks_contracts::HookValue,
            _: i64,
        ) -> bool {
            unimplemented!()
        }
        fn wp_get_allowed_options(&self) -> Vec<(String, Vec<String>)> {
            unimplemented!()
        }
        fn add_settings_error(&self, _: &str, _: &str, _: &str, _: &str) {
            unimplemented!()
        }
        fn get_settings_errors(&self) -> Vec<speedyspec_admin_shell::SettingsError> {
            unimplemented!()
        }
        fn load_default_textdomain(&self, _: &str) -> bool {
            unimplemented!()
        }
        fn wp_get_referer(&self) -> Option<String> {
            unimplemented!()
        }
        fn deprecated_argument(&self, _: &str, _: &str, _: &str) {
            unimplemented!()
        }
        fn has_action(&self, _: &str) -> bool {
            unimplemented!()
        }
        fn sanitize_url(&self, _: &str) -> String {
            unimplemented!()
        }
        fn esc_url(&self, _: &str) -> String {
            unimplemented!()
        }
    };
}
