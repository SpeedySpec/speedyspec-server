//! A classic screen and the Settings API's registrations, for the `legacySections` capture: the screen logs what it is
//! entered with and runs, the registrations log what they are read and rendered, both into the world's log.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminError, CapturedAsset, CapturedAssets, CapturedOutput, ClassicEnvironment, FormPost,
    Interrupted, ScreenEntry, ScreenScope,
};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_settings_contracts::{
    RenderedPart, SettingsField, SettingsSection, SettingsSections,
};

use speedyspec_admin_shell::ShellFailure;

use super::{Log, Printers};

/// The classic screen: what it was entered with, whether `current_screen` fails, what each action prints (or why it
/// stops) and the assets a capture reports.
pub struct Screen {
    pub log: Log,
    /// Each `enter()`: the entry and the form it was given.
    pub entered: RefCell<Vec<(ScreenEntry, Option<FormPost>)>>,
    /// A `current_screen` callback fails (`set_screen` answers `ss_admin_screen_failed`).
    pub screen_fails: Cell<bool>,
    /// No Screens is bound (`set_screen` answers unavailable `screen`).
    pub screen_unbound: Cell<bool>,
    /// What `enter()` answers instead of a scope.
    pub enter_error: RefCell<Option<AdminError>>,
    /// Whether a callback called `exit` (shared with the registrations): the request is ending.
    pub exiting: Rc<Cell<bool>>,
    /// The actions that `exit` when run (`do_action` answers `Exited`).
    pub exits_on: RefCell<HashSet<String>>,
    /// Whether the screen is current: the registrations made on `current_screen` show then.
    pub current: Rc<Cell<bool>>,
    /// Action => what `do_action` answers (an action not listed prints nothing).
    pub actions: RefCell<HashMap<String, Result<String, Interrupted>>>,
    /// The scripts a capture reports.
    pub scripts: RefCell<Vec<String>>,
    /// The callbacks the world's `print_on_action` added: an action with one prints what it answers.
    pub printers: RefCell<Option<Printers>>,
}

impl Screen {
    pub fn new(log: Log) -> Rc<Screen> {
        Rc::new(Screen {
            log,
            entered: RefCell::default(),
            screen_fails: Cell::new(false),
            screen_unbound: Cell::new(false),
            enter_error: RefCell::default(),
            exiting: Rc::default(),
            exits_on: RefCell::default(),
            current: Rc::default(),
            actions: RefCell::default(),
            scripts: RefCell::default(),
            printers: RefCell::default(),
        })
    }

    fn note(&self, what: String) {
        self.log.borrow_mut().push(what);
    }
}

/// The screen as a [`ClassicEnvironment`].
pub struct Classic(pub Rc<Screen>);

impl ClassicEnvironment for Classic {
    fn enter(
        &self,
        entry: &ScreenEntry,
        post: Option<&FormPost>,
    ) -> Result<Box<dyn ScreenScope>, AdminError> {
        self.0.note(format!("enter {}", entry.screen_id));
        self.0
            .entered
            .borrow_mut()
            .push((entry.clone(), post.cloned()));
        if let Some(err) = self.0.enter_error.borrow().clone() {
            return Err(err);
        }
        Ok(Box::new(Scope(self.0.clone())))
    }
}

/// An entered screen; dropping it logs `leave` (the Memento's restore).
struct Scope(Rc<Screen>);

impl Drop for Scope {
    fn drop(&mut self) {
        self.0.current.set(false);
        self.0.note("leave".into());
    }
}

impl ScreenScope for Scope {
    fn set_screen(&self) -> Result<(), AdminError> {
        self.0.note("set_screen".into());
        if self.0.screen_unbound.get() {
            return Err(AdminError::Unavailable {
                area: "screen".into(),
            });
        }
        if self.0.screen_fails.get() {
            return Err(AdminError::Handler {
                code: "ss_admin_screen_failed".into(),
                message: "A current_screen callback failed.".into(),
                status: 500,
            });
        }
        self.0.current.set(true);
        Ok(())
    }
    fn do_action(&self, hook: &str, _: &[Value]) -> Result<String, Interrupted> {
        self.0.note(format!("do_action {hook}"));
        if self.0.exits_on.borrow().contains(hook) {
            self.0.exiting.set(true);
            return Err(Interrupted::Exited);
        }
        let printer = self
            .0
            .printers
            .borrow()
            .as_ref()
            .and_then(|printers| printers.borrow().get(hook).cloned());
        if let Some(print) = printer {
            return print().map_err(|failure| match failure {
                ShellFailure::Died { message, status } => Interrupted::Died { message, status },
                ShellFailure::Thrown { detail } => Interrupted::Died {
                    message: detail,
                    status: 500,
                },
            });
        }
        self.0
            .actions
            .borrow()
            .get(hook)
            .cloned()
            .unwrap_or_else(|| Ok(String::new()))
    }
    fn capture_action(&self, _: &str, _: &[Value], _: &[&str]) -> Vec<CapturedOutput> {
        unimplemented!()
    }
    fn capture_action_stopping(
        &self,
        _: &str,
        _: &[Value],
    ) -> (Vec<CapturedOutput>, Option<Interrupted>) {
        unimplemented!()
    }
    fn capture_assets(&self, run: &mut dyn FnMut()) -> CapturedAssets {
        self.0.note("assets begin".into());
        run();
        self.0.note("assets end".into());
        CapturedAssets {
            scripts: self.0.scripts.borrow().iter().map(|h| asset(h)).collect(),
            styles: vec![asset("acme-style")],
            ajaxurl: "/wp-admin/admin-ajax.php".into(),
        }
    }
    fn call_page(&self, _: &str) -> Result<String, Interrupted> {
        unimplemented!()
    }
    fn exited(&self) -> bool {
        self.0.exiting.get()
    }
}

pub fn asset(handle: &str) -> CapturedAsset {
    CapturedAsset {
        handle: handle.into(),
        src: format!("/{handle}.js"),
        same_origin: true,
        data: String::new(),
        before: String::new(),
        after: String::new(),
        translations: String::new(),
        media: String::new(),
    }
}

/// `$wp_settings_sections` and `$wp_settings_fields`: those added on `current_screen` show only while the screen is
/// current. A callback prints `<input name="{id}" />` unless `renders` says otherwise.
pub struct Registrations {
    pub log: Log,
    pub current: Rc<Cell<bool>>,
    /// Page => sections, in order.
    pub sections: RefCell<HashMap<String, Vec<SettingsSection>>>,
    /// (page, section) => fields, in order.
    pub fields: RefCell<HashMap<(String, String), Vec<SettingsField>>>,
    /// (page, section) => fields added on `current_screen`.
    pub late_fields: RefCell<HashMap<(String, String), Vec<SettingsField>>>,
    /// Field or section id => what its callback answers.
    pub renders: RefCell<HashMap<String, RenderedPart>>,
    /// The screen's exit switch.
    pub exiting: Rc<Cell<bool>>,
    /// The field or section ids whose callback calls `exit`.
    pub exits_on: RefCell<HashSet<String>>,
}

impl Registrations {
    pub fn new(log: Log, current: Rc<Cell<bool>>, exiting: Rc<Cell<bool>>) -> Rc<Registrations> {
        Rc::new(Registrations {
            log,
            current,
            sections: RefCell::default(),
            fields: RefCell::default(),
            late_fields: RefCell::default(),
            renders: RefCell::default(),
            exiting,
            exits_on: RefCell::default(),
        })
    }

    /// `add_settings_field( $id, $title, …, $page, $section )`.
    pub fn field(&self, page: &str, section: &str, id: &str) {
        self.fields
            .borrow_mut()
            .entry((page.into(), section.into()))
            .or_default()
            .push(field(id));
    }

    /// `add_settings_field()` from a `current_screen` callback.
    pub fn late_field(&self, page: &str, section: &str, id: &str) {
        self.late_fields
            .borrow_mut()
            .entry((page.into(), section.into()))
            .or_default()
            .push(field(id));
    }

    /// `add_settings_section( $id, $title, $callback, $page )`.
    pub fn section(&self, page: &str, section: SettingsSection) {
        self.sections
            .borrow_mut()
            .entry(page.into())
            .or_default()
            .push(section);
    }

    fn note(&self, what: String) {
        self.log.borrow_mut().push(what);
    }

    fn rendered(&self, id: &str) -> RenderedPart {
        if self.exits_on.borrow().contains(id) {
            self.exiting.set(true);
            return RenderedPart {
                html: String::new(),
                error: true,
            };
        }
        self.renders
            .borrow()
            .get(id)
            .cloned()
            .unwrap_or_else(|| RenderedPart {
                html: format!("<input name=\"{id}\" />"),
                error: false,
            })
    }
}

pub fn field(id: &str) -> SettingsField {
    SettingsField {
        id: id.into(),
        title: id.to_uppercase(),
        label_for: String::new(),
        class: String::new(),
    }
}

pub fn section(id: &str) -> SettingsSection {
    SettingsSection {
        id: id.into(),
        title: id.to_uppercase(),
        before_section: String::new(),
        after_section: String::new(),
        section_class: String::new(),
        has_callback: false,
    }
}

impl SettingsSections for Registrations {
    fn sections(&self, page: &str) -> Vec<SettingsSection> {
        self.note(format!("sections {page}"));
        self.sections
            .borrow()
            .get(page)
            .cloned()
            .unwrap_or_default()
    }
    fn fields(&self, page: &str, section: &str) -> Vec<SettingsField> {
        self.note(format!("fields {page} {section}"));
        let key = (page.to_owned(), section.to_owned());
        let mut fields = self.fields.borrow().get(&key).cloned().unwrap_or_default();
        if self.current.get() {
            fields.extend(
                self.late_fields
                    .borrow()
                    .get(&key)
                    .cloned()
                    .unwrap_or_default(),
            );
        }
        fields
    }
    fn render_section(&self, page: &str, section: &str) -> RenderedPart {
        self.note(format!("render_section {page} {section}"));
        self.rendered(section)
    }
    fn render_field(&self, page: &str, section: &str, field: &str) -> RenderedPart {
        self.note(format!("render_field {page} {section} {field}"));
        self.rendered(field)
    }
}
