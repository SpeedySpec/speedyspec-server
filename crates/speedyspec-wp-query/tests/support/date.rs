//! The date query's test doubles: compat/date-query/setup.php's options table, a recording `Notices`, a recording
//! `Escaper`, and a `DateParser` answering from the recording, plus the world the replays run in.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use speedyspec_php_serialize::semantics::{get, is_empty, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_query::{DateQueryApi, wp_timezone_string};
use speedyspec_wp_query_contracts::{DateParser, Escaper, Notices, QueryError};

use super::{Scenario, TestWpdb, assoc, decode, list, s};

/// What a step's clock is when it sets none.
pub const CLOCK: i64 = 1_795_867_200;

/// The time zones the scenarios set that `sanitize_option( 'timezone_string' )` accepts (a sample of
/// `timezone_identifiers_list()`; `Not/AZone` is not in it).
const ZONES: [&str; 4] = ["UTC", "America/Chicago", "Pacific/Auckland", "Asia/Tokyo"];

/// The named zones' offsets at the recordings' clock (28 November 2026: Chicago on CST, Auckland on NZDT).
const ZONE_OFFSETS: [(&str, i64); 4] = [
    ("UTC", 0),
    ("America/Chicago", -6 * 3600),
    ("Pacific/Auckland", 13 * 3600),
    ("Asia/Tokyo", 9 * 3600),
];

/// setup.php's world: the hooks, the wpdb, the options table (empty, as each scenario starts), the notices, the
/// date parser and the API over them.
pub struct DateWorld {
    pub hooks: Rc<WpHookApi>,
    pub wpdb: Rc<TestWpdb>,
    pub options: Rc<TestOptions>,
    pub notices: Rc<TestNotices>,
    pub dates: Rc<TestDates>,
    pub escaper: Rc<TestEscaper>,
    pub api: DateQueryApi,
}

/// A fresh world; `table` answers `date_create()` for the strings the recordings hold.
pub fn date_world(multisite: bool, table: Rc<DateTable>) -> DateWorld {
    let hooks = super::hooks();
    let wpdb = Rc::new(TestWpdb::new());
    let options = Rc::new(TestOptions::default());
    let notices = Rc::new(TestNotices::default());
    let dates = Rc::new(TestDates::new(table));
    let escaper = Rc::new(TestEscaper::default());
    let api = DateQueryApi::new(
        hooks.clone(),
        wpdb.clone(),
        options.clone(),
        dates.clone(),
        escaper.clone(),
        notices.clone(),
        multisite,
    );
    DateWorld {
        hooks,
        wpdb,
        options,
        notices,
        dates,
        escaper,
        api,
    }
}

// ---- options ----

/// The options table after setup.php empties it: `get_option()` reads what `update_option()` stored, through the
/// `sanitize_option()` rules of the options the scenarios set (formatting.php L5016, L5094, L5179).
#[derive(Default)]
pub struct TestOptions {
    values: RefCell<Vec<(String, HookValue)>>,
    /// When set, `get_option()` of this option fails, as a database failure would.
    pub failing: RefCell<Option<String>>,
}

impl TestOptions {
    /// Stores `value` as it is, without `sanitize_option()`: a row written behind WordPress's back.
    pub fn force(&self, name: &str, value: HookValue) {
        let mut values = self.values.borrow_mut();
        values.retain(|(n, _)| n != name);
        values.push((name.to_owned(), value));
    }

    fn stored(&self, name: &str) -> Option<HookValue> {
        self.values
            .borrow()
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
    }

    /// `sanitize_option( $option, $value )` for `start_of_week`, `gmt_offset` and `timezone_string`.
    fn sanitize(&self, name: &str, value: HookValue) -> HookValue {
        let php = from_hook_value(&value).unwrap_or(PhpValue::Null);
        match name {
            "start_of_week" => HookValue::Int(to_php_int(&php).saturating_abs()),
            "gmt_offset" => {
                let numeric = match &php {
                    PhpValue::Int(_) | PhpValue::Float(_) => true,
                    PhpValue::Str(t) => {
                        let t = String::from_utf8_lossy(t);
                        !t.trim().is_empty() && t.trim().parse::<f64>().is_ok()
                    }
                    _ => false,
                };
                if numeric {
                    let text = String::from_utf8_lossy(&to_php_string(&php)).into_owned();
                    HookValue::Str(
                        text.chars()
                            .filter(|c| c.is_ascii_digit() || matches!(c, ':' | '.' | '-'))
                            .collect(),
                    )
                } else {
                    HookValue::Str(String::new())
                }
            }
            "timezone_string" => {
                let text = String::from_utf8_lossy(&to_php_string(&php)).into_owned();
                if is_empty(&php) || ZONES.contains(&text.as_str()) {
                    value
                } else {
                    // Not a valid zone: the error keeps the stored value (L5181, L5253).
                    self.stored(name).unwrap_or(HookValue::Bool(false))
                }
            }
            _ => value,
        }
    }
}

impl Options for TestOptions {
    fn get_option(
        &self,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        if self.failing.borrow().as_deref() == Some(name) {
            return Err(OptionsError::Db(format!("no connection reading {name}")));
        }
        Ok(self
            .stored(name)
            .or(default)
            .unwrap_or(HookValue::Bool(false)))
    }

    fn add_option(
        &self,
        name: &str,
        value: HookValue,
        _deprecated: HookValue,
        _autoload: HookValue,
    ) -> Result<bool, OptionsError> {
        if self.stored(name).is_some() {
            return Ok(false);
        }
        let value = self.sanitize(name, value);
        self.values.borrow_mut().push((name.to_owned(), value));
        Ok(true)
    }

    /// `update_option()`: false when the sanitized value is the stored one (`===`, or the same serialized form).
    fn update_option(
        &self,
        name: &str,
        value: HookValue,
        autoload: HookValue,
    ) -> Result<bool, OptionsError> {
        let value = self.sanitize(name, value);
        let Some(old) = self.stored(name) else {
            return self.add_option(name, value, HookValue::Str(String::new()), autoload);
        };
        let form = |v: &HookValue| {
            from_hook_value(v)
                .map(|p| to_php_string(&p))
                .unwrap_or_default()
        };
        if old == value || form(&old) == form(&value) {
            return Ok(false);
        }
        for (n, v) in self.values.borrow_mut().iter_mut() {
            if n == name {
                *v = value.clone();
            }
        }
        Ok(true)
    }

    fn delete_option(&self, name: &str) -> Result<bool, OptionsError> {
        let mut values = self.values.borrow_mut();
        let before = values.len();
        values.retain(|(n, _)| n != name);
        Ok(values.len() != before)
    }
}

// ---- notices ----

/// The `_doing_it_wrong()` notices since the last [`TestNotices::take`], as setup.php's
/// `compat_record_notice()` keeps them.
#[derive(Default)]
pub struct TestNotices {
    raised: RefCell<Vec<(String, String, String)>>,
}

impl TestNotices {
    /// The notices as the step reports them, and a fresh list.
    pub fn take(&self) -> Vec<(String, String, String)> {
        std::mem::take(&mut *self.raised.borrow_mut())
    }
}

impl Notices for TestNotices {
    fn doing_it_wrong(&self, function: &str, message: &[u8], version: &str) {
        self.raised.borrow_mut().push((
            function.into(),
            String::from_utf8_lossy(message).into_owned(),
            version.into(),
        ));
    }
}

/// Notices as setup.php's `compat_diagnostics()` lists them.
pub fn notice_list(notices: Vec<(String, String, String)>) -> PhpValue {
    list(
        notices
            .into_iter()
            .map(|(function, message, version)| {
                assoc(vec![
                    ("function", s(&function)),
                    ("message", s(&message)),
                    ("version", s(&version)),
                ])
            })
            .collect(),
    )
}

// ---- dates ----

/// `date_create( $text, $timezone )`'s answers, by text and time zone, as the recordings show them.
pub type DateTable = HashMap<(String, String), String>;

/// The `DateParser` double: `"now"` from the step's clock in the zone's offset, every other string from the
/// recordings' table. A string the recordings never answered is a test failure.
pub struct TestDates {
    table: Rc<DateTable>,
    pub clock: Cell<i64>,
    /// Every text that is not UTF-8 the parser was asked for, byte for byte (PHP's parser fails on them).
    pub asked_bytes: RefCell<Vec<Vec<u8>>>,
}

impl TestDates {
    pub fn new(table: Rc<DateTable>) -> Self {
        TestDates {
            table,
            clock: Cell::new(CLOCK),
            asked_bytes: RefCell::new(Vec::new()),
        }
    }
}

/// A `±HH:MM` zone's offset in seconds.
fn fixed_offset(zone: &str) -> Option<i64> {
    let (sign, rest) = match zone.as_bytes().first()? {
        b'+' => (1, &zone[1..]),
        b'-' => (-1, &zone[1..]),
        _ => return None,
    };
    let (h, m) = rest.split_once(':')?;
    Some(sign * (h.parse::<i64>().ok()? * 3600 + m.parse::<i64>().ok()? * 60))
}

/// A Unix time as `Y-m-d H:i:s` (civil-from-days).
fn format_time(t: i64) -> String {
    let (days, secs) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

impl DateParser for TestDates {
    fn parse(&self, text: &[u8], timezone: &[u8]) -> Result<Option<String>, QueryError> {
        let timezone = &*String::from_utf8_lossy(timezone);
        // new DateTimeZone( $timezone ) first: a zone it does not know is its exception.
        let Some(offset) = fixed_offset(timezone).or_else(|| {
            ZONE_OFFSETS
                .iter()
                .find(|(z, _)| *z == timezone)
                .map(|(_, o)| *o)
        }) else {
            return Err(QueryError::Thrown {
                class: "DateInvalidTimeZoneException".into(),
                message: format!(
                    "DateTimeZone::__construct(): Unknown or bad timezone ({timezone})"
                ),
            });
        };
        let Ok(text) = std::str::from_utf8(text) else {
            self.asked_bytes.borrow_mut().push(text.to_vec());
            return Ok(None);
        };
        if text == "now" {
            return Ok(Some(format_time(self.clock.get() + offset)));
        }
        match self.table.get(&(text.to_owned(), timezone.to_owned())) {
            Some(answer) => Ok(Some(answer.clone())),
            None => panic!("no recorded answer for date_create( {text:?}, {timezone:?} )"),
        }
    }
}

// ---- escaping ----

/// `esc_html()` for the values the corpus reports (numbers and plain words): `(string)` then the five HTML
/// special characters, `'` as `&#039;`. Every value it is asked to escape is logged as given, so a test can see the
/// raw `$text` WordPress's `esc_html` filter would receive. The PHP adapter calls WordPress's own function.
#[derive(Default)]
pub struct TestEscaper {
    pub asked: RefCell<Vec<PhpValue>>,
}

impl Escaper for TestEscaper {
    fn esc_html(&self, text: &PhpValue) -> Result<Vec<u8>, QueryError> {
        self.asked.borrow_mut().push(text.clone());
        if let PhpValue::Object { class, .. } = text {
            return Err(QueryError::Thrown {
                class: "Error".into(),
                message: format!("Object of class {class} could not be converted to string"),
            });
        }
        let raw = String::from_utf8_lossy(&to_php_string(text)).into_owned();
        Ok(raw
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&#039;")
            .into_bytes())
    }
}

// ---- the table from the recordings ----

/// Whether `build_mysql_datetime()` reads `text` itself (one of its four `preg_match()` forms) rather than hand
/// it to `date_create()`. A test twin of the crate's own matcher, written apart from it: only strings it rejects go
/// into the table, so a string both wrongly read as a form would pass unnoticed (the forms' unit test and the
/// replay of every form step guard the crate's side).
fn read_by_wordpress(text: &str) -> bool {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let shape = match text.len() {
        4 => "dddd",
        7 => "dddd-dd",
        10 => "dddd-dd-dd",
        16 => "dddd-dd-dd dd:dd",
        _ => return false,
    };
    text.bytes().zip(shape.bytes()).all(|(c, p)| {
        if p == b'd' {
            c.is_ascii_digit()
        } else {
            c == p
        }
    })
}

/// The time zone `wp_timezone_string()` gives after each step, as the options double holds it.
fn apply_option_step(options: &TestOptions, step: &serde_json::Value) {
    let args = step["args"].as_array().unwrap();
    let value = |i: usize| to_hook_value(&decode(&args[i]));
    match step["call"].as_str().unwrap() {
        "compat_set_timezone" => {
            options
                .update_option("timezone_string", value(0), HookValue::Null)
                .unwrap();
            options
                .update_option("gmt_offset", value(1), HookValue::Null)
                .unwrap();
        }
        "update_option" => {
            options
                .update_option(args[0].as_str().unwrap(), value(1), HookValue::Null)
                .unwrap();
        }
        _ => {}
    }
}

/// The first-order clauses' `after` and `before` values of a sanitized query, in the order `get_sql()` compiles
/// them (each clause's `after`, then its `before`).
fn range_values(query: &PhpValue, time_keys: &[String], out: &mut Vec<PhpValue>) {
    let PhpValue::Array(items) = query else {
        return;
    };
    for (key, clause) in items {
        if *key == PhpKey::Str(b"relation".to_vec()) {
            continue;
        }
        let PhpValue::Array(fields) = clause else {
            continue;
        };
        let first_order = fields.iter().any(|(k, _)| match k {
            PhpKey::Str(n) => time_keys.iter().any(|t| t.as_bytes() == n.as_slice()),
            PhpKey::Int(_) => false,
        });
        if first_order {
            for range in ["after", "before"] {
                if let Some(v) = get(fields, range).filter(|v| !is_empty(v)) {
                    out.push(v.clone());
                }
            }
        } else {
            range_values(clause, time_keys, out);
        }
    }
}

/// The `'Y-m-d H:i:s'` literals of a where, in order.
fn datetime_literals(sql: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = sql;
    while let Some(start) = rest.find('\'') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('\'') else { break };
        let literal = &after[..end];
        let shaped = literal.len() >= 19
            && literal.rsplit_once(' ').is_some_and(|(date, time)| {
                date.split('-').count() == 3 && time.split(':').count() == 3
            });
        if shaped {
            out.push(literal.to_owned());
        }
        rest = &after[end + 1..];
    }
    out
}

/// The table every `date_create()` answer the recordings hold: the strings `build_mysql_datetime()` was given
/// directly, and those of each query's `after` and `before`, paired with the datetimes its SQL compares with.
/// `"now"` is left out: the double answers it from the clock, so those steps check the time zone independently.
pub fn date_table(scenarios: &[Scenario]) -> DateTable {
    let time_keys: Vec<String> =
        match speedyspec_wp_query_contracts::DateQueryState::default().time_keys {
            PhpValue::Array(items) => items
                .iter()
                .map(|(_, k)| match k {
                    PhpValue::Str(s) => String::from_utf8_lossy(s).into_owned(),
                    _ => String::new(),
                })
                .collect(),
            _ => Vec::new(),
        };
    let mut table = DateTable::new();
    for scenario in scenarios {
        let options = TestOptions::default();
        for (step, record) in scenario.steps.iter().zip(&scenario.recorded) {
            apply_option_step(&options, step);
            let zone =
                String::from_utf8_lossy(&to_php_string(&wp_timezone_string(&options).unwrap()))
                    .into_owned();
            if record["returned"].get("threw").is_some() {
                continue;
            }
            let returned = decode(&record["returned"]);
            let PhpValue::Array(result) = &returned else {
                continue;
            };
            let mut pairs: Vec<(PhpValue, String)> = Vec::new();
            match step["call"].as_str().unwrap() {
                "compat_date_build_mysql_datetime" => {
                    let text = decode(&step["args"][0]);
                    if let Some(PhpValue::Str(answer)) = get(result, "value") {
                        pairs.push((text, String::from_utf8_lossy(answer).into_owned()));
                    }
                }
                "compat_date_query" => {
                    let (Some(queries), Some(PhpValue::Str(sql))) =
                        (get(result, "queries"), get(result, "sql"))
                    else {
                        continue;
                    };
                    let mut ranges = Vec::new();
                    range_values(queries, &time_keys, &mut ranges);
                    let literals = datetime_literals(&String::from_utf8_lossy(sql));
                    assert_eq!(
                        ranges.len(),
                        literals.len(),
                        "{}: a datetime per after/before in {:?}",
                        scenario.name,
                        String::from_utf8_lossy(sql)
                    );
                    pairs.extend(ranges.into_iter().zip(literals));
                }
                _ => {}
            }
            for (value, answer) in pairs {
                let PhpValue::Str(text) = value else { continue };
                let text = String::from_utf8_lossy(&text).into_owned();
                if text == "now" || read_by_wordpress(&text) {
                    continue;
                }
                let previous = table.insert((text.clone(), zone.clone()), answer.clone());
                assert!(
                    previous.is_none_or(|p| p == answer),
                    "date_create( {text:?}, {zone:?} ) recorded twice, differently"
                );
            }
        }
    }
    table
}
