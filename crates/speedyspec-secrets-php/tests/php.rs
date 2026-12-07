//! The Secrets API through PHP: the functions, `Secret`'s forms, the capabilities, scopes, `import_option()`, the
//! change action and a storage twin. PHP boots once per process (`harness = false`); each check runs in a fresh
//! request, as user 1 (an administrator) unless it says otherwise.

use speedyspec_secrets_contracts::{SECRETS_STORE, Scope, SecretName, SecretsStore, Zeroizing};

mod support;

fn main() {
    let site = support::boot();
    let mut ok = true;

    ok &= site.check(
        "set_get_reveal_round_trip",
        r#"$first = "s3cr\x00et\xff";
        if (true !== set_secret('api.key', $first)) { return 'set'; }
        $s = get_secret('api.key');
        if (!$s instanceof Secret || $s->reveal() !== $first || !preg_match('/^[0-9a-f]{16}$/', $s->fingerprint())) { return 'get'; }
        if (null !== get_secret('api.key', SecretVersion::PREVIOUS)) { return 'no previous yet'; }
        set_secret('api.key', 'second');
        $previous = get_secret('api.key', SecretVersion::PREVIOUS);
        return 'second' === get_secret('api.key')->reveal() && $first === $previous->reveal()
            && $previous->fingerprint() === $s->fingerprint()
            && null === get_secret('missing.key')
            && true === delete_secret('api.key') && null === get_secret('api.key') && false === delete_secret('api.key');"#,
    );

    ok &= site.check(
        "secret_string_and_debug_hide_value",
        r#"set_secret('debug.key', 'hunter2-plaintext');
        $s = get_secret('debug.key');
        ob_start(); var_dump($s); $dump = ob_get_clean();
        $forms = [(string) $s, print_r($s, true), $dump, var_export($s, true), json_encode($s), print_r((array) $s, true), "$s"];
        foreach ($forms as $form) { if (str_contains($form, 'hunter2')) { return $form; } }
        return (string) $s === '[secret ' . $s->fingerprint() . ']'
            && str_contains(print_r($s, true), $s->fingerprint())
            && 'hunter2-plaintext' === $s->reveal();"#,
    );

    ok &= site.check(
        "serialize_throws",
        r#"set_secret('serial.key', 'never-serialized');
        $s = get_secret('serial.key');
        $threw = [];
        try { serialize($s); } catch (\Exception $e) { $threw[] = 'serialize'; }
        try { serialize([$s]); } catch (\Exception $e) { $threw[] = 'nested'; }
        try { $s->__serialize(); } catch (\LogicException $e) { $threw[] = '__serialize'; }
        try { $s->__unserialize([]); } catch (\LogicException $e) { $threw[] = '__unserialize'; }
        try { clone $s; } catch (\Error $e) { $threw[] = 'clone'; }
        try { unserialize('O:25:"SpeedySpec\\Secrets\\Secret":0:{}'); } catch (\Exception $e) { $threw[] = 'unserialize'; }
        try { new Secret(); } catch (\Throwable $e) { $threw[] = 'new'; }
        return ['serialize', 'nested', '__serialize', '__unserialize', 'clone', 'unserialize', 'new'] === $threw
            && 'never-serialized' === $s->reveal() ? true : $threw;"#,
    );

    ok &= site.check(
        "everything_is_native",
        r#"$params = static fn ($f) => array_map(static fn ($p) => [$p->getName(), $p->isOptional(), count($p->getAttributes(\SensitiveParameter::class))], (new \ReflectionFunction($f))->getParameters());
        $functions = ['set_secret', 'get_secret', 'delete_secret', 'import_option', 'set_network_secret', 'get_network_secret', 'delete_network_secret'];
        foreach ($functions as $f) { if (!(new \ReflectionFunction(__NAMESPACE__ . '\\' . $f))->isInternal()) { return $f; } }
        foreach ([Secret::class, SecretVersion::class] as $c) { $r = new \ReflectionClass($c); if (!$r->isInternal() || !$r->isFinal()) { return $c; } }
        return [['name', false, 0], ['value', false, 1]] === $params(__NAMESPACE__ . '\\set_secret')
            && [['name', false, 0], ['value', false, 1]] === $params(__NAMESPACE__ . '\\set_network_secret')
            && [['name', false, 0], ['version', true, 0]] === $params(__NAMESPACE__ . '\\get_secret')
            && [['option', false, 0], ['name', false, 0]] === $params(__NAMESPACE__ . '\\import_option')
            && 'current' === SecretVersion::CURRENT && 'previous' === SecretVersion::PREVIOUS
            && !function_exists(__NAMESPACE__ . '\\Native\\reveal')
            && [] === (new \ReflectionClass(Secret::class))->getProperties();"#,
    );

    ok &= site.check(
        "arguments_are_checked",
        r#"$out = [];
        try { set_secret('only.name'); } catch (\ArgumentCountError $e) { $out[] = $e->getMessage(); }
        try { set_secret('a.name', ['an', 'array']); } catch (\TypeError $e) { $out[] = $e->getMessage(); }
        return ['SpeedySpec\\Secrets\\set_secret() expects exactly 2 arguments, 1 given',
            'SpeedySpec\\Secrets\\set_secret(): Argument #2 ($value) must be of type string, array given'] === $out ? true : $out;"#,
    );

    ok &= site.check(
        "writes_need_capability_reads_do_not",
        r#"set_secret('cap.key', 'admin-wrote-this');
        $GLOBALS['t_user'] = 2;
        $denied = static fn ($r) => $r instanceof \WP_Error && 'secrets_denied' === $r->get_error_code();
        $GLOBALS['t_options']['cap_option'] = 'x';
        if (!$denied(set_secret('cap.key', 'subscriber')) || !$denied(delete_secret('cap.key'))
            || !$denied(set_network_secret('cap.key', 'subscriber')) || !$denied(import_option('cap_option', 'cap.option'))) {
            return 'subscriber wrote';
        }
        $GLOBALS['t_user'] = 0;
        if (!$denied(set_secret('cap.key', 'anonymous'))) { return 'anonymous wrote'; }
        return 'admin-wrote-this' === get_secret('cap.key')->reveal() && 'x' === get_option('cap_option');"#,
    );

    ok &= site.check(
        "network_secret_does_not_fall_back_to_site",
        r#"set_secret('shared.name', 'site-value');
        if (null !== get_network_secret('shared.name')) { return 'fell back'; }
        if (true !== set_network_secret('shared.name', 'network-value')) { return 'network set'; }
        $ok = 'network-value' === get_network_secret('shared.name')->reveal()
            && 'site-value' === get_secret('shared.name')->reveal();
        delete_secret('shared.name');
        return $ok && null === get_secret('shared.name') && 'network-value' === get_network_secret('shared.name')->reveal()
            && true === delete_network_secret('shared.name') && null === get_network_secret('shared.name');"#,
    );

    ok &= site.check(
        "multisite_capabilities",
        r#"$GLOBALS['t_multisite'] = true;
        $GLOBALS['t_supers'] = [4];
        $GLOBALS['t_caps'] = [3 => ['manage_options', 'read'], 5 => ['manage_network_options']];
        $map = static fn ($cap, $user) => apply_filters('map_meta_cap', [$cap], $cap, $user, []);
        $denied = static fn ($r) => $r instanceof \WP_Error && 'secrets_denied' === $r->get_error_code();
        if (['do_not_allow'] !== $map('speedyspec_manage_secrets', 3) || ['manage_options'] !== $map('speedyspec_manage_secrets', 4)
            || ['manage_network_options'] !== $map('speedyspec_manage_network_secrets', 3) || ['read'] !== $map('read', 3)) {
            return 'map';
        }
        $GLOBALS['t_user'] = 3;
        if (!$denied(set_secret('multi.key', 'site-admin')) || !$denied(set_network_secret('multi.key', 'site-admin'))) { return 'site admin wrote'; }
        $GLOBALS['t_user'] = 5;
        if (!$denied(set_secret('multi.key', 'network-manager')) || true !== set_network_secret('multi.key', 'network-manager')) { return 'manage_network_options'; }
        $GLOBALS['t_user'] = 4;
        return true === set_secret('multi.key', 'super') && true === set_network_secret('multi.key', 'super')
            && 'super' === get_secret('multi.key')->reveal();"#,
    );

    ok &= site.check(
        "switch_to_blog_scopes_secrets",
        r#"set_secret('blog.key', 'blog-one');
        switch_to_blog(2);
        if (null !== get_secret('blog.key')) { return 'blog 2 saw blog 1'; }
        set_secret('blog.key', 'blog-two');
        $two = get_secret('blog.key')->reveal();
        restore_current_blog();
        return 'blog-two' === $two && 'blog-one' === get_secret('blog.key')->reveal();"#,
    );

    ok &= site.check(
        "import_moves_string_option",
        r#"$GLOBALS['t_options']['legacy_api_key'] = 'abc-legacy';
        if (true !== import_option('legacy_api_key', 'legacy.key')) { return 'import'; }
        $missing = import_option('legacy_api_key', 'legacy.key');
        return false === get_option('legacy_api_key') && 'abc-legacy' === get_secret('legacy.key')->reveal()
            && $missing instanceof \WP_Error && 'secrets_not_found' === $missing->get_error_code();"#,
    );

    ok &= site.check(
        "import_refuses_array_option",
        r#"$GLOBALS['t_options']['legacy_array'] = ['user' => 'u', 'pass' => 'p'];
        $r = import_option('legacy_array', 'legacy.array');
        return $r instanceof \WP_Error && 'secrets_invalid' === $r->get_error_code()
            && ['user' => 'u', 'pass' => 'p'] === get_option('legacy_array') && null === get_secret('legacy.array');"#,
    );

    ok &= site.check(
        "hook_fires_with_fingerprints_only",
        r#"$GLOBALS['seen'] = [];
        add_action('speedyspec_secret_changed', function (...$args) { $GLOBALS['seen'][] = $args; }, 10, 6);
        set_secret('hook.key', 'first-plain-value');
        $first = get_secret('hook.key')->fingerprint();
        set_secret('hook.key', 'second-plain-value');
        $second = get_secret('hook.key')->fingerprint();
        delete_secret('hook.key');
        $seen = $GLOBALS['seen'];
        if (str_contains(serialize($seen), 'plain-value')) { return 'leaked'; }
        return 3 === count($seen)
            && ['hook.key', 'site:1:1', '', $first, 1] === array_slice($seen[0], 0, 5)
            && ['hook.key', 'site:1:1', $first, $second, 1] === array_slice($seen[1], 0, 5)
            && ['hook.key', 'site:1:1', $second, '', 1] === array_slice($seen[2], 0, 5)
            && is_int($seen[0][5]) && $seen[0][5] > 0;"#,
    );

    ok &= site.check(
        "port_twin_rebinds_storage",
        r#"$store = new class implements SecretStorage {
            public array $rows = [];
            public function load($scope, $name) { return $this->rows["$scope/$name"] ?? null; }
            public function store($scope, $name, $record) { $this->rows["$scope/$name"] = $record; }
            public function store_if($scope, $name, $expected, $record) {
                if (($this->rows["$scope/$name"] ?? null) !== $expected) { return false; }
                $this->rows["$scope/$name"] = $record;
                return true;
            }
            public function delete($scope, $name) { $had = isset($this->rows["$scope/$name"]); unset($this->rows["$scope/$name"]); return $had; }
            public function names($scope) { return []; }
        };
        \SpeedySpec\Container\Container::getInstance()->bind(SecretStorage::class, fn () => $store);
        set_secret('twin.key', 'twin-plaintext');
        set_secret('twin.key', 'twin-plaintext-2');
        if (1 !== count($store->rows) || !isset($store->rows['site:1:1/twin.key'])) { return array_keys($store->rows); }
        foreach ($store->rows as $row) { if (str_contains($row, 'twin-plaintext')) { return 'plaintext stored'; } }
        return 'twin-plaintext-2' === get_secret('twin.key')->reveal()
            && 'twin-plaintext' === get_secret('twin.key', SecretVersion::PREVIOUS)->reveal();"#,
    );
    // The twin ends with the request: the bound storage answers again, and never saw the twin's secret.
    ok &= site.check(
        "port_twin_ends_with_the_request",
        "return null === get_secret('twin.key');",
    );

    ok &= store_is_bound(&site);
    ok &= store_unbound_is_unavailable();

    support::finish(ok);
}

/// The `SecretsStore` is bound at its key: it creates a secret, then reads it back, over the bound storage.
fn store_is_bound(site: &support::Site) -> bool {
    site.php.restart_request().expect("a new request");
    let store = match site.container.make_port::<dyn SecretsStore>(SECRETS_STORE) {
        Ok(store) => store,
        Err(err) => {
            eprintln!("FAIL: store_is_bound: {err}");
            return false;
        }
    };
    let scope = Scope::Site {
        network: 1,
        blog: 1,
    };
    let name = SecretName::new("store.bound").unwrap();
    let created = store.get_or_create(&scope, &name, &|| {
        Ok(Zeroizing::new(b"made-in-rust".to_vec()))
    });
    let read = store.get(&scope, &name);
    let ok = matches!((&created, &read), (Ok(c), Ok(Some(r)))
        if c.reveal() == b"made-in-rust" && r.reveal() == b"made-in-rust" && c.fingerprint() == r.fingerprint());
    if ok {
        println!("ok: store_is_bound");
    } else {
        eprintln!("FAIL: store_is_bound: {created:?} {read:?}");
    }
    ok
}

/// With no storage or keyring bound, the store answers `Unavailable`, for a read and for a create (`generate`
/// never runs).
fn store_unbound_is_unavailable() -> bool {
    let container = std::rc::Rc::new(speedyspec_container::Container::new());
    let hooks = speedyspec_wp_hooks_php::WpHooksArea::new(
        container.clone(),
        std::rc::Rc::new(speedyspec_wp_hooks_memory::MemoryHookStore::new()),
    );
    let area = speedyspec_secrets_php::SecretsArea::new(
        hooks.api(),
        container,
        std::rc::Rc::new(speedyspec_secrets_sodium::SodiumCipher::new()),
    );
    let store = area.store();
    let scope = Scope::Site {
        network: 1,
        blog: 1,
    };
    let name = SecretName::new("store.unbound").unwrap();
    let read = store.get(&scope, &name);
    let created = store.get_or_create(&scope, &name, &|| panic!("generate must not run"));
    let ok = matches!(
        read,
        Err(speedyspec_secrets_contracts::SecretsError::Unavailable(_))
    ) && matches!(
        created,
        Err(speedyspec_secrets_contracts::SecretsError::Unavailable(_))
    );
    if ok {
        println!("ok: store_unbound_is_unavailable");
    } else {
        eprintln!("FAIL: store_unbound_is_unavailable: {read:?} {created:?}");
    }
    ok
}
