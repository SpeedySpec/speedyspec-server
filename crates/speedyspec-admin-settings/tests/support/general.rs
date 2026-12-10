//! The area ports the general screen reads, faked: the editable roles, the installed languages, the available
//! translations, the site icon and the network.

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{HookValue, Key};
use speedyspec_wp_i18n_contracts::{AvailableTranslation, AvailableTranslations};
use speedyspec_wp_media_contracts::SiteIcons;
use speedyspec_wp_sites_contracts::{MySites, UserSite};
use speedyspec_wp_users_contracts::{Locales, UserError, UserId, UserWriteResult, UserWrites};

/// `get_editable_roles()`: WordPress's five roles, in their order.
pub struct Roles;

impl UserWrites for Roles {
    fn editable_roles(&self) -> Result<HookValue, UserError> {
        let role = |key: &str, name: &str| {
            (
                Key::Str(key.into()),
                HookValue::Array(vec![(Key::Str("name".into()), HookValue::Str(name.into()))]),
            )
        };
        Ok(HookValue::Array(vec![
            role("administrator", "Administrator"),
            role("editor", "Editor"),
            role("author", "Author"),
            role("contributor", "Contributor"),
            role("subscriber", "Subscriber"),
        ]))
    }
    fn insert_user(&self, _: &PhpValue) -> Result<UserWriteResult, UserError> {
        unimplemented!()
    }
    fn update_user(&self, _: &PhpValue) -> Result<UserWriteResult, UserError> {
        unimplemented!()
    }
    fn create_user(
        &self,
        _: &PhpValue,
        _: &PhpValue,
        _: &PhpValue,
    ) -> Result<UserWriteResult, UserError> {
        unimplemented!()
    }
    fn delete_user(&self, _: &PhpValue, _: &PhpValue) -> Result<bool, UserError> {
        unimplemented!()
    }
    fn username_exists(&self, _: &PhpValue) -> Result<HookValue, UserError> {
        unimplemented!()
    }
    fn email_exists(&self, _: &PhpValue) -> Result<HookValue, UserError> {
        unimplemented!()
    }
    fn validate_username(&self, _: &PhpValue) -> Result<HookValue, UserError> {
        unimplemented!()
    }
    fn register_new_user(&self, _: &PhpValue, _: &PhpValue) -> Result<HookValue, UserError> {
        unimplemented!()
    }
    fn send_new_user_notifications(&self, _: &PhpValue, _: &PhpValue) -> Result<(), UserError> {
        unimplemented!()
    }
    fn send_confirmation_on_profile_email(&self, _: &PhpValue) -> Result<PhpValue, UserError> {
        unimplemented!()
    }
    fn new_user_email_admin_notice(&self) -> Result<(), UserError> {
        unimplemented!()
    }
    fn register_persisted_preferences_meta(&self) -> Result<(), UserError> {
        unimplemented!()
    }
}

/// `get_available_languages()`: the locales given.
pub struct Installed(pub Vec<&'static str>);

impl Locales for Installed {
    fn available_languages(&self) -> Result<PhpValue, UserError> {
        Ok(PhpValue::Array(
            self.0
                .iter()
                .enumerate()
                .map(|(i, l)| (PhpKey::Int(i as i64), PhpValue::Str(l.as_bytes().to_vec())))
                .collect(),
        ))
    }
    fn switch_to_user_locale(&self, _: i64) -> Result<bool, UserError> {
        unimplemented!()
    }
    fn restore_previous_locale(&self) -> Result<(), UserError> {
        unimplemented!()
    }
}

/// `wp_get_available_translations()`: the translations given.
pub struct Offered(pub Vec<AvailableTranslation>);

impl Offered {
    /// German, Spanish and French, as the reference's tests offer them.
    pub fn three() -> Offered {
        let translation = |language: &str, native: &str, iso: &str| AvailableTranslation {
            language: language.into(),
            english_name: language.into(),
            native_name: native.into(),
            iso: vec![iso.into()],
        };
        Offered(vec![
            translation("de_DE", "Deutsch", "de"),
            translation("es_ES", "Español", "es"),
            translation("fr_FR", "Français", "fr"),
        ])
    }
}

impl AvailableTranslations for Offered {
    fn available_translations(&self) -> Vec<AvailableTranslation> {
        self.0.clone()
    }
}

/// A site icon with a small rendition and an alt text.
pub struct Icons;

impl SiteIcons for Icons {
    fn icon_url(&self, size: u32) -> Option<String> {
        Some(format!("https://site.test/icon-{size}.png"))
    }
    fn alt(&self, attachment: u64) -> String {
        format!("Logo {attachment}")
    }
}

/// A network with a name.
pub struct Network(pub &'static str);

impl MySites for Network {
    fn network_name(&self) -> Option<String> {
        Some(self.0.into())
    }
    fn blogs_of_user(&self, _: UserId) -> Vec<UserSite> {
        unimplemented!()
    }
    fn site(&self, _: u64) -> Option<UserSite> {
        unimplemented!()
    }
    fn home_url(&self, _: u64) -> String {
        unimplemented!()
    }
    fn rest_url(&self, _: u64) -> String {
        unimplemented!()
    }
    fn switch_to(&self, _: u64) {
        unimplemented!()
    }
    fn restore(&self) {
        unimplemented!()
    }
}
