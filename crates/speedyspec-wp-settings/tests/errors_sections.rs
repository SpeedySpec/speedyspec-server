//! The settings errors and sections ports over the settings state.

mod support;

use std::rc::Rc;

use speedyspec_wp_settings::{WpSettingsErrors, WpSettingsSections};
use speedyspec_wp_settings_contracts::{
    RenderedPart, SettingsError, SettingsErrors, SettingsField, SettingsSection, SettingsSections,
};
use support::*;

fn error(setting: &str, code: &str) -> SettingsError {
    SettingsError {
        setting: setting.into(),
        code: code.into(),
        message: format!("{code} happened"),
        kind: "error".into(),
    }
}

#[test]
fn errors_are_added_and_read_in_order() {
    let state = Rc::new(FakeState::default());
    let errors = WpSettingsErrors {
        state: state.clone(),
    };
    errors.add(error("a", "one"));
    errors.add(error("b", "two"));
    assert_eq!(errors.all(), [error("a", "one"), error("b", "two")]);
    assert_eq!(state.errors.borrow().len(), 2);
}

#[test]
fn sections_and_fields_come_from_the_state_and_render_through_the_callbacks() {
    let state = Rc::new(FakeState::default());
    let section = SettingsSection {
        id: "main".into(),
        title: "Main".into(),
        before_section: "<div class=\"%s\">".into(),
        after_section: "</div>".into(),
        section_class: "acme".into(),
        has_callback: true,
    };
    let field = SettingsField {
        id: "f".into(),
        title: "F".into(),
        label_for: "f".into(),
        class: String::new(),
    };
    state
        .sections
        .borrow_mut()
        .insert("acme".into(), vec![section.clone()]);
    state
        .fields
        .borrow_mut()
        .insert(("acme".into(), "main".into()), vec![field.clone()]);
    let sections = WpSettingsSections {
        state,
        callbacks: Rc::new(NamedCallbacks),
    };
    assert_eq!(sections.sections("acme"), [section]);
    assert!(sections.sections("other").is_empty());
    assert_eq!(sections.fields("acme", "main"), [field]);
    assert_eq!(
        sections.render_section("acme", "main"),
        RenderedPart {
            html: "<p>acme/main</p>".into(),
            error: false
        }
    );
    assert_eq!(
        sections.render_field("acme", "main", "f").html,
        "<input id=\"acme-main-f\">"
    );
    assert!(sections.render_field("acme", "main", "bad").error);
}
