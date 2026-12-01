//! How the Secrets API fails in PHP: a storage that throws leaves an imported option in place, a hook callback's
//! exception reaches the caller as the same object, and an unreachable backend is a `WP_Error`, never an empty
//! answer. PHP boots once per process (`harness = false`); each check runs in a fresh request.

mod support;

use std::rc::Rc;

use speedyspec_secrets_php::Unavailable;

fn main() {
    let site = support::boot();
    let mut ok = true;

    ok &= site.check(
        "import_keeps_option_when_store_fails",
        r#"$thrown = new \RuntimeException('the store is down');
        $store = new class($thrown) implements SecretStorage {
            public function __construct(private $thrown) {}
            public function load($scope, $name) { return null; }
            public function store($scope, $name, $record) { throw $this->thrown; }
            public function store_if($scope, $name, $expected, $record) { throw $this->thrown; }
            public function delete($scope, $name) { return false; }
            public function names($scope) { return []; }
        };
        \SpeedySpec\Container\Container::getInstance()->bind(SecretStorage::class, fn () => $store);
        $GLOBALS['t_options']['kept_option'] = 'kept-value';
        try { $r = import_option('kept_option', 'kept.option'); $caught = $r; } catch (\RuntimeException $e) { $caught = $e; }
        return $caught === $thrown && 'kept-value' === get_option('kept_option');"#,
    );

    ok &= site.check(
        "import_keeps_option_when_store_refuses",
        r#"$store = new class implements SecretStorage {
            public function load($scope, $name) { return null; }
            public function store($scope, $name, $record) {}
            public function store_if($scope, $name, $expected, $record) { return false; }
            public function delete($scope, $name) { return false; }
            public function names($scope) { return []; }
        };
        \SpeedySpec\Container\Container::getInstance()->bind(SecretStorage::class, fn () => $store);
        $GLOBALS['t_options']['refused_option'] = 'kept-value';
        $r = import_option('refused_option', 'refused.option');
        return $r instanceof \WP_Error && 'secrets_storage' === $r->get_error_code()
            && 'kept-value' === get_option('refused_option');"#,
    );

    ok &= site.check(
        "hook_exception_travels_whole",
        r#"$thrown = new \DomainException('from the hook');
        add_action('speedyspec_secret_changed', function () use ($thrown) { throw $thrown; });
        try { set_secret('thrown.key', 'stored-anyway'); $caught = null; } catch (\DomainException $e) { $caught = $e; }
        remove_all_actions('speedyspec_secret_changed');
        return $caught === $thrown && 'stored-anyway' === get_secret('thrown.key')->reveal();"#,
    );

    ok &= site.check(
        "import_with_throwing_hook_keeps_option",
        r#"$thrown = new \DomainException('from the hook');
        add_action('speedyspec_secret_changed', function () use ($thrown) { throw $thrown; });
        $GLOBALS['t_options']['hooked_option'] = 'moved';
        try { import_option('hooked_option', 'hooked.option'); $caught = null; } catch (\DomainException $e) { $caught = $e; }
        remove_all_actions('speedyspec_secret_changed');
        return $caught === $thrown && 'moved' === get_option('hooked_option') && 'moved' === get_secret('hooked.option')->reveal();"#,
    );

    ok &= site.check(
        "value_is_hidden_from_a_hook_exception_trace",
        r#"ini_set('zend.exception_ignore_args', '0');
        add_action('speedyspec_secret_changed', function () { throw new \RuntimeException('from the hook'); });
        $traces = [];
        foreach (['set_secret', 'set_network_secret'] as $f) {
            try { (__NAMESPACE__ . '\\' . $f)('trace.key', 'hook-trace-plaintext'); } catch (\RuntimeException $e) {
                $traces[] = print_r($e->getTrace(), true);
                $traces[] = $e->getTraceAsString();
            }
        }
        remove_all_actions('speedyspec_secret_changed');
        foreach ($traces as $t) { if (str_contains($t, 'hook-trace-plaintext')) { return $t; } }
        return 4 === count($traces) && str_contains($traces[0], 'SensitiveParameterValue') && str_contains($traces[0], 'trace.key');"#,
    );

    ok &= site.check(
        "value_is_hidden_from_a_storage_exception_trace",
        r#"ini_set('zend.exception_ignore_args', '0');
        $store = new class implements SecretStorage {
            public function load($scope, $name) { return null; }
            public function store($scope, $name, $record) { throw new \RuntimeException('store'); }
            public function store_if($scope, $name, $expected, $record) { throw new \RuntimeException('store_if'); }
            public function delete($scope, $name) { return false; }
            public function names($scope) { return []; }
        };
        \SpeedySpec\Container\Container::getInstance()->bind(SecretStorage::class, fn () => $store);
        $traces = [];
        foreach (['set_secret', 'set_network_secret'] as $f) {
            try { (__NAMESPACE__ . '\\' . $f)('trace.key', 'store-trace-plaintext'); } catch (\RuntimeException $e) {
                $traces[] = print_r($e->getTrace(), true);
                $traces[] = $e->getTraceAsString();
            }
        }
        foreach ($traces as $t) { if (str_contains($t, 'store-trace-plaintext')) { return $t; } }
        return 4 === count($traces) && str_contains($traces[0], 'SensitiveParameterValue');"#,
    );

    ok &= site.check(
        "invalid_name_is_wp_error",
        r#"$r = set_secret('Not A Name', 'value-never-echoed');
        $g = get_secret('api.key', 'latest');
        return $r instanceof \WP_Error && 'secrets_invalid' === $r->get_error_code()
            && !str_contains($r->get_error_message(), 'value-never-echoed')
            && $g instanceof \WP_Error && 'secrets_invalid' === $g->get_error_code();"#,
    );

    site.area.bind_defaults(
        Rc::new(Unavailable::new("the vault is unreachable")),
        site.keyring.clone(),
    );
    ok &= site.check(
        "unavailable_is_wp_error_not_empty",
        r#"$codes = [];
        foreach ([get_secret('any.key'), get_network_secret('any.key'), set_secret('any.key', 'v'), delete_secret('any.key')] as $r) {
            if (!$r instanceof \WP_Error) { return [$r]; }
            $codes[] = $r->get_error_code();
        }
        return ['secrets_unavailable', 'secrets_unavailable', 'secrets_unavailable', 'secrets_unavailable'] === $codes;"#,
    );
    site.area
        .bind_defaults(site.storage.clone(), site.keyring.clone());

    support::finish(ok);
}
