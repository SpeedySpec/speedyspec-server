//! The dashboard area's fakes: the dashboard setup, the community events, the feeds and the happy checks, each call
//! written to one shared list ([`DashboardCalls`]) as `{port}.{method}`, each answering an empty dashboard. And the
//! Dashboard's registered page ([`dashboard_page`]).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminContext, AdminPage, AdminPath, ComponentId, PageCapabilityFilter, PageData,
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

/// The classic dashboard's setup: no boxes, no columns, nothing printed.
#[derive(Default)]
pub struct FakeDashboardSetup {
    pub calls: DashboardCalls,
}

impl DashboardSetup for FakeDashboardSetup {
    fn preserve(&self) -> Box<dyn DashboardMemento> {
        record(&self.calls, "setup.preserve");
        Box::new(Memento(self.calls.clone()))
    }
    fn set_up(&self, context: AdminContext) -> Result<(), DashboardError> {
        record(&self.calls, &format!("setup.set_up:{}", context.as_str()));
        Ok(())
    }
    fn contexts(&self, _: &str) -> Result<Vec<MetaBoxContext>, DashboardError> {
        record(&self.calls, "setup.contexts");
        Ok(Vec::new())
    }
    fn capture_boxes(&self, _: &str, _: &[String]) -> Vec<CapturedBox> {
        record(&self.calls, "setup.capture_boxes");
        Vec::new()
    }
    fn dequeue_site_health(&self) {
        record(&self.calls, "setup.dequeue_site_health");
    }
    fn layout(&self, _: &str) -> Result<MetaBoxLayout, DashboardError> {
        record(&self.calls, "setup.layout");
        Ok(MetaBoxLayout {
            contexts: Vec::new(),
            boxes: Vec::new(),
        })
    }
    fn layout_columns(&self) -> Result<Option<LayoutColumns>, DashboardError> {
        record(&self.calls, "setup.layout_columns");
        Ok(None)
    }
    fn reordering_enabled(&self) -> Result<bool, DashboardError> {
        record(&self.calls, "setup.reordering_enabled");
        Ok(true)
    }
    fn show_screen_options(&self) -> Result<bool, DashboardError> {
        record(&self.calls, "setup.show_screen_options");
        Ok(true)
    }
    fn screen_boxes(&self, _: &str) -> Result<ScreenBoxes, DashboardError> {
        record(&self.calls, "setup.screen_boxes");
        Ok(ScreenBoxes {
            registered: false,
            any: false,
            options: Vec::new(),
        })
    }
    fn has_received_comments(&self) -> Result<bool, DashboardError> {
        record(&self.calls, "setup.has_received_comments");
        Ok(false)
    }
    fn on_this_day_posts(&self) -> Result<Vec<u64>, DashboardError> {
        record(&self.calls, "setup.on_this_day_posts");
        Ok(Vec::new())
    }
    fn classic_html(&self, _: ClassicCall) -> Result<String, DashboardError> {
        record(&self.calls, "setup.classic_html");
        Ok(String::new())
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

/// The browser and PHP checks: nothing to report.
#[derive(Default)]
pub struct FakeHappyChecks {
    pub calls: DashboardCalls,
}

impl HappyChecks for FakeHappyChecks {
    fn browser(&self, user_agent: &str) -> Option<BrowserCheck> {
        record(&self.calls, &format!("checks.browser:{user_agent}"));
        None
    }
    fn php(&self) -> Option<PhpCheck> {
        record(&self.calls, "checks.php");
        None
    }
    fn php_update_urls(&self) -> PhpUpdateUrls {
        record(&self.calls, "checks.php_update_urls");
        PhpUpdateUrls {
            update_url: String::new(),
            annotation: String::new(),
            default_url: String::new(),
            direct_url: String::new(),
            php_version: String::new(),
        }
    }
}
