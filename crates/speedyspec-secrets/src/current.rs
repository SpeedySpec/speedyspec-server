//! [`CurrentScope`]: which site this request serves.

/// The network and blog this request serves now, as `get_current_network_id()` and `get_current_blog_id()` answer
/// (they follow `switch_to_blog()`), and whether the install is a multisite (`is_multisite()`).
///
/// A storage bound to the current site's tables (the options adapter) refuses any other site through it: reading
/// another blog's secrets means switching to that blog first, in PHP, as WordPress does for its options. A SpeedySpec
/// port: the [proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
/// ([Trac #66187](https://core.trac.wordpress.org/ticket/66187)) keeps secrets in the current site's options and has
/// no such port.
pub trait CurrentScope {
    /// `(network, blog)`.
    fn current(&self) -> (u64, u64);
    /// `is_multisite()`: on a single site, network options are options.
    fn is_multisite(&self) -> bool;
}
