//! The dashboard area's fakes: the classic screens ([`FakeClassic`]), the dashboard setup, the community events, the feeds and the happy checks, each call
//! written to one shared list ([`DashboardCalls`]) as `{port}.{method}`, each answering an empty dashboard. And the
//! Dashboard's registered page ([`dashboard_page`]).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminContext, AdminError, AdminPage, AdminPath, CapturedAssets, CapturedOutput,
    ClassicEnvironment, ComponentId, FormPost, Interrupted, PageCapabilityFilter, PageData,
    ScreenEntry, ScreenScope,
};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_dashboard_contracts::{
    BrowserCheck, CapturedBox, ClassicCall, CommunityEvents, DashboardError, DashboardMemento,
    DashboardSetup, EventsError, FeedError, FeedItems, Feeds, HappyChecks, LayoutColumns,
    MetaBoxContext, MetaBoxLayout, PhpCheck, PhpUpdateUrls, ScreenBoxes,
};

/// Every dashboard port call, in order (`setup.set_up`, `events.events`, `feeds.fetch`, `checks.browser`, ...).
pub type DashboardCalls = Rc<RefCell<Vec<String>>>;

fn record(calls: &DashboardCalls, call: &str) {
    calls.borrow_mut().push(call.to_owned());
}

/// The Dashboard's page at `path` (`index.php`, `network/index.php`, `user/index.php`), its capability `capability`,
/// with `filter` as its `capability_callback` when given.
pub fn dashboard_page(
    path: &str,
    capability: &str,
    filter: Option<Rc<dyn PageCapabilityFilter>>,
) -> AdminPage {
    AdminPage {
        path: AdminPath::new(path).expect("a dashboard path"),
        title: "Dashboard".into(),
        capability: capability.into(),
        capability_filter: filter,
        component: ComponentId::new("core/dashboard").expect("a component id"),
        module: None,
        menu: None,
        menu_current: None,
        text_domains: Vec::new(),
        script_translations: Vec::new(),
        parts: Vec::new(),
        data: PageData::None,
        writes: Vec::new(),
        legacy_queries: Vec::new(),
        screen_setup: None,
        screen_scripts: None,
        screen_render: None,
    }
}

/// `$wp_meta_boxes` saved; dropping it is recorded as `setup.restore`.
struct Memento(DashboardCalls);

impl DashboardMemento for Memento {}

impl Drop for Memento {
    fn drop(&mut self) {
        record(&self.0, "setup.restore");
    }
}

/// The classic dashboard's setup: by default no boxes, no columns, nothing printed; a test sets what each method
/// answers. Every call is recorded (`setup.preserve`, `setup.set_up:{context}`, `setup.contexts:{screen}`, ...).
#[derive(Default)]
pub struct FakeDashboardSetup {
    pub calls: DashboardCalls,
    /// What `set_up` answers; unset, `Ok`.
    pub set_up_failure: RefCell<Option<DashboardError>>,
    /// What `contexts` answers; unset, no boxes.
    pub contexts: RefCell<Option<Result<Vec<MetaBoxContext>, DashboardError>>>,
    /// What `capture_boxes` answers.
    pub captured: RefCell<Vec<CapturedBox>>,
    /// The core ids each `capture_boxes` call was given.
    pub capture_core_ids: RefCell<Vec<Vec<String>>>,
    /// What `layout` answers; unset, no contexts and no boxes.
    pub layout: RefCell<Option<Result<MetaBoxLayout, DashboardError>>>,
    /// What `layout_columns` answers; unset, `Ok(None)`.
    pub columns: RefCell<Option<Result<Option<LayoutColumns>, DashboardError>>>,
    /// What `reordering_enabled` answers; unset, `Ok(true)`.
    pub reordering: RefCell<Option<Result<bool, DashboardError>>>,
    /// What `classic_html` answers; unset, `Ok("")`.
    pub classic_html: RefCell<Option<Result<String, DashboardError>>>,
    /// What `on_this_day_posts` answers.
    pub on_this_day: RefCell<Vec<u64>>,
    /// What `show_screen_options` answers; unset, `Ok(true)`.
    pub show_screen_options: RefCell<Option<Result<bool, DashboardError>>>,
    /// What `screen_boxes` answers; unset, the screen has no boxes registered.
    pub screen_boxes: RefCell<Option<Result<ScreenBoxes, DashboardError>>>,
    /// What `has_received_comments` answers; unset, `Ok(false)`.
    pub received_comments: RefCell<Option<Result<bool, DashboardError>>>,
}

impl FakeDashboardSetup {
    /// A failure as an implementation reports one.
    pub fn failure(label: &str) -> DashboardError {
        DashboardError::Failed {
            label: label.to_owned(),
            detail: "failed".to_owned(),
        }
    }
}

impl DashboardSetup for FakeDashboardSetup {
    fn preserve(&self) -> Box<dyn DashboardMemento> {
        record(&self.calls, "setup.preserve");
        Box::new(Memento(self.calls.clone()))
    }
    fn set_up(&self, context: AdminContext) -> Result<(), DashboardError> {
        record(&self.calls, &format!("setup.set_up:{}", context.as_str()));
        match self.set_up_failure.borrow().clone() {
            Some(failure) => Err(failure),
            None => Ok(()),
        }
    }
    fn contexts(&self, screen_id: &str) -> Result<Vec<MetaBoxContext>, DashboardError> {
        record(&self.calls, &format!("setup.contexts:{screen_id}"));
        self.contexts.borrow().clone().unwrap_or(Ok(Vec::new()))
    }
    fn capture_boxes(&self, screen_id: &str, core_ids: &[String]) -> Vec<CapturedBox> {
        record(&self.calls, &format!("setup.capture_boxes:{screen_id}"));
        self.capture_core_ids.borrow_mut().push(core_ids.to_vec());
        self.captured.borrow().clone()
    }
    fn dequeue_site_health(&self) {
        record(&self.calls, "setup.dequeue_site_health");
    }
    fn layout(&self, screen_id: &str) -> Result<MetaBoxLayout, DashboardError> {
        record(&self.calls, &format!("setup.layout:{screen_id}"));
        self.layout.borrow().clone().unwrap_or(Ok(MetaBoxLayout {
            contexts: Vec::new(),
            boxes: Vec::new(),
        }))
    }
    fn layout_columns(&self) -> Result<Option<LayoutColumns>, DashboardError> {
        record(&self.calls, "setup.layout_columns");
        self.columns.borrow().clone().unwrap_or(Ok(None))
    }
    fn reordering_enabled(&self) -> Result<bool, DashboardError> {
        record(&self.calls, "setup.reordering_enabled");
        self.reordering.borrow().clone().unwrap_or(Ok(true))
    }
    fn show_screen_options(&self) -> Result<bool, DashboardError> {
        record(&self.calls, "setup.show_screen_options");
        self.show_screen_options
            .borrow()
            .clone()
            .unwrap_or(Ok(true))
    }
    fn screen_boxes(&self, screen_id: &str) -> Result<ScreenBoxes, DashboardError> {
        record(&self.calls, &format!("setup.screen_boxes:{screen_id}"));
        self.screen_boxes
            .borrow()
            .clone()
            .unwrap_or(Ok(ScreenBoxes {
                registered: false,
                any: false,
                options: Vec::new(),
            }))
    }
    fn has_received_comments(&self) -> Result<bool, DashboardError> {
        record(&self.calls, "setup.has_received_comments");
        self.received_comments.borrow().clone().unwrap_or(Ok(false))
    }
    fn on_this_day_posts(&self) -> Result<Vec<u64>, DashboardError> {
        record(&self.calls, "setup.on_this_day_posts");
        Ok(self.on_this_day.borrow().clone())
    }
    fn classic_html(&self, call: ClassicCall) -> Result<String, DashboardError> {
        record(&self.calls, &format!("setup.classic_html:{call:?}"));
        self.classic_html
            .borrow()
            .clone()
            .unwrap_or(Ok(String::new()))
    }
}

/// The classic screens: entering one always works unless a test sets `failure` (what `set_screen` answers, the scope
/// then dropped). Every call is recorded (`classic.enter_screen:{screen}`, `classic.capture_assets`,
/// `classic.capture_assets.end`, `classic.restore`); `capture_assets` runs its callback and answers `assets`.
#[derive(Default)]
pub struct FakeClassic {
    pub calls: DashboardCalls,
    /// Every screen entered.
    pub entered: RefCell<Vec<ScreenEntry>>,
    /// What `set_screen` answers; unset, `Ok`.
    pub failure: RefCell<Option<AdminError>>,
    /// What `capture_assets` answers (its `ajaxurl` `/wp-admin/admin-ajax.php` unless set).
    pub assets: RefCell<Option<CapturedAssets>>,
    /// What each action's callbacks print when an entered scope captures it (`capture_action`), by hook; an action
    /// not listed prints nothing.
    pub actions: Rc<RefCell<BTreeMap<String, Vec<CapturedOutput>>>>,
}

impl ClassicEnvironment for FakeClassic {
    fn enter(
        &self,
        entry: &ScreenEntry,
        _: Option<&FormPost>,
    ) -> Result<Box<dyn ScreenScope>, AdminError> {
        record(
            &self.calls,
            &format!("classic.enter_screen:{}", entry.screen_id),
        );
        self.entered.borrow_mut().push(entry.clone());
        Ok(Box::new(FakeScope {
            calls: self.calls.clone(),
            actions: self.actions.clone(),
            failure: self.failure.borrow().clone(),
            assets: self.assets.borrow().clone().unwrap_or(CapturedAssets {
                scripts: Vec::new(),
                styles: Vec::new(),
                ajaxurl: "/wp-admin/admin-ajax.php".to_owned(),
            }),
        }))
    }
}

/// An entered fake screen; dropping it is recorded as `classic.restore`.
struct FakeScope {
    calls: DashboardCalls,
    actions: Rc<RefCell<BTreeMap<String, Vec<CapturedOutput>>>>,
    failure: Option<AdminError>,
    assets: CapturedAssets,
}

impl Drop for FakeScope {
    fn drop(&mut self) {
        record(&self.calls, "classic.restore");
    }
}

impl ScreenScope for FakeScope {
    fn set_screen(&self) -> Result<(), AdminError> {
        match self.failure.clone() {
            Some(failure) => Err(failure),
            None => Ok(()),
        }
    }
    fn do_action(&self, _: &str, _: &[Value]) -> Result<String, Interrupted> {
        Ok(String::new())
    }
    /// Recorded as `classic.capture_action:{hook}` (then `-{skip}` for each callback skipped); answers `actions`.
    fn capture_action(&self, hook: &str, _: &[Value], skip: &[&str]) -> Vec<CapturedOutput> {
        let skipped: String = skip.iter().map(|s| format!("-{s}")).collect();
        record(
            &self.calls,
            &format!("classic.capture_action:{hook}{skipped}"),
        );
        self.actions.borrow().get(hook).cloned().unwrap_or_default()
    }
    fn capture_action_stopping(
        &self,
        _: &str,
        _: &[Value],
    ) -> (Vec<CapturedOutput>, Option<Interrupted>) {
        (Vec::new(), None)
    }
    fn capture_assets(&self, run: &mut dyn FnMut()) -> CapturedAssets {
        record(&self.calls, "classic.capture_assets");
        run();
        record(&self.calls, "classic.capture_assets.end");
        self.assets.clone()
    }
    fn call_page(&self, _: &str) -> Result<String, Interrupted> {
        Ok(String::new())
    }
    fn exited(&self) -> bool {
        false
    }
}

/// One `WP_Community_Events::get_events()` call: the user, the location, the search and the time zone.
pub type EventsCall = (u64, Value, String, String);

/// `WP_Community_Events`: by default no address, nothing cached and no events; a test sets what it answers. Every
/// call is recorded (`events.client_ip`, `events.cached_events`, `events.events`), and the arguments of
/// `cached_events` and `events`.
#[derive(Default)]
pub struct FakeCommunityEvents {
    pub calls: DashboardCalls,
    /// What `get_unsafe_client_ip()` answers.
    pub ip: RefCell<Option<String>>,
    /// What `get_cached_events()` answers.
    pub cached: RefCell<Option<Value>>,
    /// What `get_events()` answers; unset, `{events: []}`.
    pub response: RefCell<Option<Result<Value, EventsError>>>,
    /// Every `get_cached_events()` call's user and location.
    pub cache_asked: RefCell<Vec<(u64, Value)>>,
    /// Every `get_events()` call.
    pub asked: RefCell<Vec<EventsCall>>,
}

impl CommunityEvents for FakeCommunityEvents {
    fn client_ip(&self) -> Option<String> {
        record(&self.calls, "events.client_ip");
        self.ip.borrow().clone()
    }
    fn cached_events(&self, user_id: u64, location: &Value) -> Option<Value> {
        record(&self.calls, "events.cached_events");
        self.cache_asked
            .borrow_mut()
            .push((user_id, location.clone()));
        self.cached.borrow().clone()
    }
    fn events(
        &self,
        user_id: u64,
        location: &Value,
        search: &str,
        timezone: &str,
    ) -> Result<Value, EventsError> {
        record(&self.calls, "events.events");
        self.asked.borrow_mut().push((
            user_id,
            location.clone(),
            search.to_owned(),
            timezone.to_owned(),
        ));
        self.response
            .borrow()
            .clone()
            .unwrap_or_else(|| Ok(Value::map([("events", Value::List(Vec::new()))])))
    }
}

/// `fetch_feed()`: what a test sets for a URL (its items cut to the `max` asked, as `get_items( 0, $max )`), every
/// other feed empty. Every call is recorded (`feeds.fetch:{url}`), and its URL and `max`.
#[derive(Default)]
pub struct FakeFeeds {
    pub calls: DashboardCalls,
    /// What each feed answers, by URL.
    pub answers: RefCell<BTreeMap<String, Result<FeedItems, FeedError>>>,
    /// Every `fetch` call's URL and `max`.
    pub asked: RefCell<Vec<(String, usize)>>,
}

impl Feeds for FakeFeeds {
    fn fetch(&self, url: &str, max: usize) -> Result<FeedItems, FeedError> {
        record(&self.calls, &format!("feeds.fetch:{url}"));
        self.asked.borrow_mut().push((url.to_owned(), max));
        match self.answers.borrow().get(url).cloned() {
            Some(Ok(mut feed)) => {
                feed.items.truncate(max);
                Ok(feed)
            }
            Some(Err(error)) => Err(error),
            None => Ok(FeedItems {
                quantity: 0,
                items: Vec::new(),
            }),
        }
    }
}

/// The browser and PHP checks: by default nothing to report and empty URLs; a test sets what each answers. Every
/// call is recorded (`checks.browser:{user_agent}`, `checks.php`, `checks.php_update_urls`).
#[derive(Default)]
pub struct FakeHappyChecks {
    pub calls: DashboardCalls,
    /// What `wp_check_browser_version()` answers.
    pub browser: RefCell<Option<BrowserCheck>>,
    /// What `wp_check_php_version()` answers.
    pub php: RefCell<Option<PhpCheck>>,
    /// What the Update PHP URLs are; unset, all empty.
    pub urls: RefCell<Option<PhpUpdateUrls>>,
}

impl HappyChecks for FakeHappyChecks {
    fn browser(&self, user_agent: &str) -> Option<BrowserCheck> {
        record(&self.calls, &format!("checks.browser:{user_agent}"));
        self.browser.borrow().clone()
    }
    fn php(&self) -> Option<PhpCheck> {
        record(&self.calls, "checks.php");
        self.php.borrow().clone()
    }
    fn php_update_urls(&self) -> PhpUpdateUrls {
        record(&self.calls, "checks.php_update_urls");
        self.urls.borrow().clone().unwrap_or(PhpUpdateUrls {
            update_url: String::new(),
            annotation: String::new(),
            default_url: String::new(),
            direct_url: String::new(),
            php_version: String::new(),
        })
    }
}
