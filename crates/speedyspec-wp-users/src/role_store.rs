//! The role definitions' store over the options contracts, and the Rust read surface over any store.

use speedyspec_php_serialize::{PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_users_contracts::{
    RoleEntry, RoleSet, RoleStore, Roles, SiteId, Sites, UserError,
};

use crate::RolesMapper;
use crate::roles::role_key;

/// [`RoleStore`] over the options API (Repository): the current site's option through [`Options`], another site's
/// through `get_blog_option()` and `update_blog_option()`.
pub struct OptionRoleStore<'a> {
    options: &'a dyn Options,
    sites: &'a dyn Sites,
}

impl<'a> OptionRoleStore<'a> {
    /// The store over `options`, with `sites` for the current site and other sites' options.
    pub fn new(options: &'a dyn Options, sites: &'a dyn Sites) -> Self {
        Self { options, sites }
    }

    fn is_current(&self, site: SiteId) -> Result<bool, UserError> {
        Ok(!self.sites.is_multisite()? || site.0 == self.sites.current_blog_id()?)
    }
}

fn name(key: &[u8]) -> Result<&str, UserError> {
    std::str::from_utf8(key)
        .map_err(|_| UserError::Options("a role option name that isn't UTF-8".into()))
}

fn options_error(e: impl std::fmt::Display) -> UserError {
    UserError::Options(e.to_string())
}

impl RoleStore for OptionRoleStore<'_> {
    fn load(&self, site: SiteId, key: &[u8]) -> Result<PhpValue, UserError> {
        let empty = PhpValue::Array(Vec::new());
        if !self.is_current(site)? {
            return self.sites.blog_option(site.0, key, &empty);
        }
        let value = self
            .options
            .get_option(name(key)?, Some(to_hook_value(&empty)))
            .map_err(options_error)?;
        from_hook_value(&value).map_err(options_error)
    }

    fn save(
        &self,
        site: SiteId,
        key: &[u8],
        roles: &PhpValue,
        autoload: Option<bool>,
    ) -> Result<(), UserError> {
        if !self.is_current(site)? {
            self.sites.update_blog_option(site.0, key, roles)?;
            return Ok(());
        }
        let autoload = autoload.map_or(HookValue::Null, HookValue::Bool);
        self.options
            .update_option(name(key)?, to_hook_value(roles), autoload)
            .map_err(options_error)?;
        Ok(())
    }
}

/// [`Roles`] over a [`RoleStore`]: a site's role option, under the key its prefix gives.
pub struct RoleReader<'a> {
    store: &'a dyn RoleStore,
    sites: &'a dyn Sites,
}

impl<'a> RoleReader<'a> {
    /// The reader over `store`, with `sites` for each site's table prefix.
    pub fn new(store: &'a dyn RoleStore, sites: &'a dyn Sites) -> Self {
        Self { store, sites }
    }
}

impl Roles for RoleReader<'_> {
    fn roles(&self, site: SiteId) -> Result<RoleSet, UserError> {
        let key = role_key(&self.sites.blog_prefix(site.0)?);
        Ok(RolesMapper::to_set(&self.store.load(site, &key)?))
    }

    fn role(&self, site: SiteId, name: &[u8]) -> Result<Option<RoleEntry>, UserError> {
        let roles = self.roles(site)?;
        Ok(roles
            .0
            .into_iter()
            .find(|(key, _)| {
                speedyspec_php_serialize::semantics::key_to_string(key).as_bytes() == name
            })
            .map(|(_, entry)| entry))
    }
}
