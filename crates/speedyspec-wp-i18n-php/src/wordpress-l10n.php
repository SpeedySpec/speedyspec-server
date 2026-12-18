// Evaluated without an opening tag, like i18n.php, and without strict_types: WordPress's l10n files are not strict.
//
// WordPress's l10n classes that the Rust port answers: each is declared as WordPress 7.2 has it (properties,
// visibility, defaults, attributes), and every method calls one native function under SpeedySpec\WpI18n\Native\. The
// natives read and write the object's own properties, so the object stays the state and a subclass's overrides run.
//
// Not API: the area evaluates this file at the start of every request, after i18n.php.

namespace
{
    /**
     * Core class used for registering text domains (WordPress 7.2's `WP_Textdomain_Registry`).
     */
    #[AllowDynamicProperties]
    class WP_Textdomain_Registry {
        /** @var array List of domains and all their language directory paths for each locale. */
        protected $all = array();

        /** @var array List of domains and their language directory path for the current (most recent) locale. */
        protected $current = array();

        /** @var array List of domains and their custom language directory paths. */
        protected $custom_paths = array();

        /**
         * @var array Holds a cached list of available .mo files to improve performance.
         * @deprecated
         */
        protected $cached_mo_files = array();

        /**
         * @var string[] Holds a cached list of domains with translations to improve performance.
         * @deprecated
         */
        protected $domains_with_translations = array();

        public function init() {
            \SpeedySpec\WpI18n\Native\registry_init( $this );
        }

        public function get( $domain, $locale ) {
            return \SpeedySpec\WpI18n\Native\registry_get( $this, $domain, $locale );
        }

        public function has( $domain ) {
            return \SpeedySpec\WpI18n\Native\registry_has( $this, $domain );
        }

        public function set( $domain, $locale, $path ) {
            \SpeedySpec\WpI18n\Native\registry_set( $this, $domain, $locale, $path );
        }

        public function set_custom_path( $domain, $path ) {
            \SpeedySpec\WpI18n\Native\registry_set_custom_path( $this, $domain, $path );
        }

        public function get_language_files_from_path( $path ) {
            return \SpeedySpec\WpI18n\Native\registry_language_files( $path );
        }

        public function invalidate_mo_files_cache( $upgrader, $hook_extra ) {
            \SpeedySpec\WpI18n\Native\registry_invalidate( $hook_extra );
        }

        private function get_paths_for_domain( $domain ) {
            return \SpeedySpec\WpI18n\Native\registry_paths_for_domain( $this, $domain );
        }

        private function get_path_from_lang_dir( $domain, $locale ) {
            return \SpeedySpec\WpI18n\Native\registry_path_from_lang_dir( $this, $domain, $locale );
        }
    }
}
