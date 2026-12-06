//! What the admin journal's replay asks of WordPress.

/// `error_log( $message )`: the admin journal's own failures (its store's, its transaction's), which a client only sees
/// as the generic `ss_admin_journal_store` error.
pub fn journal_error_log(message: &str) {
    crate::wp::error_log(message);
}

/// `wp_cache_flush_runtime()`: after an entry's writes roll back, nothing they cached survives them. Does nothing
/// where the object cache does not declare it; a failure is logged, as there is no caller to answer.
pub fn flush_runtime_cache() {
    let declared = crate::wp::call(
        "function_exists",
        &[speedyspec_hooks::Value::Str(
            "wp_cache_flush_runtime".into(),
        )],
    );
    if !declared.is_ok_and(|v| crate::wp::truthy(&v)) {
        return;
    }
    if let Err(err) = crate::wp::call("wp_cache_flush_runtime", &[]) {
        crate::wp::error_log(&format!(
            "speedyspec admin journal: flushing the runtime cache failed: {err:?}"
        ));
    }
}
