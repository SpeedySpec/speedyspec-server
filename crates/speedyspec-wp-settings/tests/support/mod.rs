//! Fakes for the settings API's ports: the settings globals in memory, a configurable site, and the deprecated filter
//! through the real Hook API.

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_contracts::{HookError, HookName, HookValue, Key};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_settings::{
    AllowedOptionsSite, DeprecatedHook, RestRegistrations, SettingsCallbacks, SettingsState,
    WpAllowedOptions,
};
use speedyspec_wp_settings_contracts::{
    RenderedPart, SettingsError, SettingsField, SettingsSection,
};

pub fn s(v: &str) -> HookValue {
    HookValue::Str(v.into())
}

/// A PHP list of strings.
pub fn list(names: &[&str]) -> HookValue {
    HookValue::Array(
        names
            .iter()
            .enumerate()
            .map(|(i, n)| (Key::Int(i as i64), s(n)))
            .collect(),
    )
}

/// A PHP array of groups => lists.
pub fn groups(entries: &[(&str, &[&str])]) -> HookValue {
    HookValue::Array(
        entries
            .iter()
            .map(|(g, names)| (Key::Str((*g).into()), list(names)))
            .collect(),
    )
}

/// The names of `group` in an allowed options value.
pub fn names(allowed: &HookValue, group: &str) -> Vec<String> {
    let HookValue::Array(items) = allowed else {
        panic!("not an array: {allowed:?}")
    };
    let Some((_, HookValue::Array(names))) =
        items.iter().find(|(k, _)| *k == Key::Str(group.into()))
    else {
        panic!("no group {group}: {allowed:?}")
    };
    names
        .iter()
        .map(|(_, v)| match v {
            HookValue::Str(s) => s.clone(),
            other => format!("{other:?}"),
        })
        .collect()
}

pub fn keys(allowed: &HookValue) -> Vec<String> {
    let HookValue::Array(items) = allowed else {
        panic!("not an array")
    };
    items
        .iter()
        .map(|(k, _)| match k {
            Key::Str(s) => s.clone(),
            Key::Int(i) => i.to_string(),
        })
        .collect()
}

pub fn hooks() -> Rc<WpHookApi> {
    Rc::new(WpHookApi::new(
        Rc::new(MemoryHookStore::new()),
        Rc::new(IgnoreDeprecations),
    ))
}

/// The settings globals in memory.
pub struct FakeState {
    pub errors: RefCell<Vec<SettingsError>>,
    pub sections: RefCell<BTreeMap<String, Vec<SettingsSection>>>,
    pub fields: RefCell<BTreeMap<(String, String), Vec<SettingsField>>>,
    pub registered: RefCell<HookValue>,
    pub allowed: RefCell<HookValue>,
}

impl Default for FakeState {
    fn default() -> Self {
        FakeState {
            errors: RefCell::new(Vec::new()),
            sections: RefCell::new(BTreeMap::new()),
            fields: RefCell::new(BTreeMap::new()),
            registered: RefCell::new(HookValue::Null),
            allowed: RefCell::new(HookValue::Null),
        }
    }
}

impl FakeState {
    pub fn with_registered(value: HookValue) -> Rc<FakeState> {
        let state = FakeState::default();
        *state.registered.borrow_mut() = value;
        Rc::new(state)
    }
}

impl SettingsState for FakeState {
    fn errors(&self) -> Vec<SettingsError> {
        self.errors.borrow().clone()
    }

    fn push_error(&self, error: SettingsError) {
        self.errors.borrow_mut().push(error);
    }

    fn sections(&self, page: &str) -> Vec<SettingsSection> {
        self.sections
            .borrow()
            .get(page)
            .cloned()
            .unwrap_or_default()
    }

    fn fields(&self, page: &str, section: &str) -> Vec<SettingsField> {
        self.fields
            .borrow()
            .get(&(page.to_owned(), section.to_owned()))
            .cloned()
            .unwrap_or_default()
    }

    fn registered_raw(&self) -> HookValue {
        self.registered.borrow().clone()
    }

    fn set_registered_raw(&self, value: HookValue) {
        *self.registered.borrow_mut() = value;
    }

    fn allowed_global(&self) -> HookValue {
        self.allowed.borrow().clone()
    }

    fn set_allowed_global(&self, value: HookValue) {
        *self.allowed.borrow_mut() = value;
    }
}

/// A site: single site by default, UTF-8, a current database, no constants, every option empty.
pub struct FakeSite {
    pub multisite: bool,
    pub constants: Vec<String>,
    pub options: BTreeMap<String, HookValue>,
    pub site_options: BTreeMap<String, HookValue>,
    pub utf8: bool,
    /// Every option read, in order.
    pub reads: RefCell<Vec<String>>,
}

impl Default for FakeSite {
    fn default() -> Self {
        FakeSite {
            multisite: false,
            constants: Vec::new(),
            options: BTreeMap::new(),
            site_options: [("initial_db_version".to_owned(), HookValue::Int(60717))]
                .into_iter()
                .collect(),
            utf8: true,
            reads: RefCell::new(Vec::new()),
        }
    }
}

impl AllowedOptionsSite for FakeSite {
    fn multisite(&self) -> bool {
        self.multisite
    }

    fn constant_defined(&self, name: &str) -> bool {
        self.constants.iter().any(|c| c == name)
    }

    fn option(&self, name: &str) -> Result<HookValue, HookError> {
        self.reads.borrow_mut().push(name.to_owned());
        Ok(self
            .options
            .get(name)
            .cloned()
            .unwrap_or(HookValue::Bool(false)))
    }

    fn site_option(&self, name: &str) -> Result<HookValue, HookError> {
        self.reads.borrow_mut().push(format!("site:{name}"));
        Ok(self
            .site_options
            .get(name)
            .cloned()
            .unwrap_or(HookValue::Bool(false)))
    }

    fn is_utf8_charset(&self) -> Result<bool, HookError> {
        Ok(self.utf8)
    }
}

/// `apply_filters_deprecated()` over the Hook API, recording each notice it would give.
pub struct HookDeprecated {
    pub hooks: Rc<WpHookApi>,
    pub notices: RefCell<Vec<String>>,
}

impl DeprecatedHook for HookDeprecated {
    fn apply(
        &self,
        hook: &str,
        value: HookValue,
        since: &str,
        replacement: &str,
        message: &str,
    ) -> Result<HookValue, HookError> {
        let name = HookName::from(hook);
        if self.hooks.has_filter(&name, None, None)?
            != speedyspec_wp_hooks_contracts::HasFilterResult::No
        {
            self.notices
                .borrow_mut()
                .push(format!("{hook}|{since}|{replacement}|{message}"));
        }
        self.hooks.apply_filters_deprecated(
            &name,
            vec![value],
            &s(since),
            &s(replacement),
            &s(message),
        )
    }
}

/// The allowed options over `state` and `site`, with the Hook API they share.
pub struct Allowed {
    pub api: Rc<WpAllowedOptions>,
    pub hooks: Rc<WpHookApi>,
    pub deprecated: Rc<HookDeprecated>,
}

pub fn allowed(state: Rc<FakeState>, site: FakeSite) -> Allowed {
    let hooks = hooks();
    let deprecated = Rc::new(HookDeprecated {
        hooks: hooks.clone(),
        notices: RefCell::new(Vec::new()),
    });
    let api = Rc::new(WpAllowedOptions {
        state,
        hooks: hooks.clone(),
        site: Rc::new(site),
        deprecated_hook: deprecated.clone(),
        rest: Rc::new(RestRegistrations::default()),
    });
    Allowed {
        api,
        hooks,
        deprecated,
    }
}

/// Section and field callbacks that print their names, or fail for `bad`.
pub struct NamedCallbacks;

impl SettingsCallbacks for NamedCallbacks {
    fn section(&self, page: &str, section: &str) -> RenderedPart {
        RenderedPart {
            html: format!("<p>{page}/{section}</p>"),
            error: false,
        }
    }

    fn field(&self, page: &str, section: &str, field: &str) -> RenderedPart {
        if field == "bad" {
            return RenderedPart {
                html: String::new(),
                error: true,
            };
        }
        RenderedPart {
            html: format!("<input id=\"{page}-{section}-{field}\">"),
            error: false,
        }
    }
}
