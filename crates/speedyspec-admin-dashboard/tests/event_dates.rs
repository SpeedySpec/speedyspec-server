//! `_wp_admin_dashboard_format_events()` and `_wp_admin_dashboard_time_zone_abbreviation()`: the reference's
//! `test_event_dates` and `test_time_zone_names`, and the edge cases they stand on (offset zones, the abbreviation
//! fallback, the type label, the user's zone checked against the identifiers).

mod support;

use chrono::{TimeZone, Utc};
use speedyspec_admin_content::ContentHelpers;
use speedyspec_admin_dashboard::event_dates::{
    Zone, format_events, name_or_abbreviation, time_zone_abbreviation, zone,
};
use speedyspec_operation_contracts::Value;
use support::fakes::{World, s};

/// `Y-m-d H:i:s`, UTC, as a timestamp.
fn at(utc: &str) -> i64 {
    let (date, time) = utc.split_once(' ').unwrap();
    let d: Vec<u32> = date.split('-').map(|n| n.parse().unwrap()).collect();
    let t: Vec<u32> = time.split(':').map(|n| n.parse().unwrap()).collect();
    Utc.with_ymd_and_hms(d[0] as i32, d[1], d[2], t[0], t[1], t[2])
        .unwrap()
        .timestamp()
}

/// An event as the events API sends it (the reference's `event()`).
fn event(kind: &str, start: &str, end: &str) -> Value {
    Value::map([
        ("type", s(kind)),
        ("title", s("Event &amp; more")),
        ("url", s("https://example.org/event")),
        ("meetup", s("")),
        ("meetup_url", s("")),
        ("date", s(start)),
        ("end_date", s(end)),
        ("start_unix_timestamp", Value::Int(at(start))),
        ("end_unix_timestamp", Value::Int(at(end))),
        (
            "location",
            Value::map([
                ("location", s("Chicago, IL, USA")),
                ("country", s("US")),
                ("latitude", Value::Float(41.8)),
                ("longitude", Value::Float(-87.6)),
            ]),
        ),
    ])
}

fn format(world: &World, events: &[Value], timezone: &str) -> Vec<Value> {
    let site = world.helpers.site_timezone();
    format_events(world.helpers.as_ref(), events, &site, timezone, "g:i a")
}

fn date_of(kind: &str, start: &str, end: &str, timezone: &str) -> String {
    let world = World::default();
    let formatted = format(&world, &[event(kind, start, end)], timezone);
    match formatted[0].get("date") {
        Some(Value::String(date)) => date.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn single_day() {
    assert_eq!(
        date_of(
            "meetup",
            "2031-03-04 18:00:00",
            "2031-03-04 20:00:00",
            "Europe/Paris"
        ),
        "Tuesday, Mar 4, 2031"
    );
}

#[test]
fn next_day_shift_in_user_zone() {
    assert_eq!(
        date_of(
            "meetup",
            "2031-03-04 18:00:00",
            "2031-03-04 20:00:00",
            "Asia/Tokyo"
        ),
        "Wednesday, Mar 5, 2031"
    );
}

#[test]
fn multiple_days_same_month() {
    assert_eq!(
        date_of(
            "wordcamp",
            "2031-01-15 09:00:00",
            "2031-01-17 18:00:00",
            "Asia/Tokyo"
        ),
        "January 15–18, 2031"
    );
    assert_eq!(
        date_of(
            "meetup",
            "2031-03-04 09:00:00",
            "2031-03-06 18:00:00",
            "UTC"
        ),
        "March 4–6, 2031"
    );
}

#[test]
fn across_months() {
    assert_eq!(
        date_of(
            "meetup",
            "2031-03-30 09:00:00",
            "2031-04-02 18:00:00",
            "UTC"
        ),
        "March 30 – April 2, 2031"
    );
}

#[test]
fn kathmandu() {
    assert_eq!(
        date_of(
            "meetup",
            "2031-03-04 09:00:00",
            "2031-03-04 18:00:00",
            "Asia/Kathmandu"
        ),
        "Tuesday, Mar 4, 2031"
    );
}

/// The day comparisons are the site's zone's; the date shown the user's.
#[test]
fn days_compared_in_the_site_zone() {
    let world = World::default();
    *world.helpers.site_zone.borrow_mut() = Some("Asia/Tokyo".to_owned());
    // 2031-03-04 10:00 to 20:00 UTC: one day in UTC (the user's), two in Tokyo (the site's), so the range form,
    // its days in the user's zone.
    let formatted = format(
        &world,
        &[event(
            "meetup",
            "2031-03-04 10:00:00",
            "2031-03-04 20:00:00",
        )],
        "UTC",
    );
    assert_eq!(formatted[0].get("date"), Some(&s("March 4–4, 2031")));
    let dates = world.helpers.wp_dates.borrow();
    assert_eq!(
        dates[0],
        (
            "Y-m-d".to_owned(),
            at("2031-03-04 10:00:00"),
            "Asia/Tokyo".to_owned()
        )
    );
}

/// No end: a single day.
#[test]
fn no_end_is_a_single_day() {
    let world = World::default();
    let mut no_end = event("meetup", "2031-03-04 18:00:00", "2031-03-04 18:00:00");
    if let Value::Map(map) = &mut no_end {
        map.shift_remove("end_unix_timestamp");
    }
    let formatted = format(&world, &[no_end], "UTC");
    assert_eq!(formatted[0].get("date"), Some(&s("Tuesday, Mar 4, 2031")));
}

fn names(name: &str, utc: &str) -> (Option<String>, String) {
    time_zone_abbreviation(at(utc), &zone(name).unwrap())
}

#[test]
fn zone_names() {
    let at = "2031-03-04 09:00:00";
    assert_eq!(
        names("Asia/Kathmandu", at),
        (Some("GMT+5:45".to_owned()), "+5.75".to_owned())
    );
    assert_eq!(
        names("America/Sao_Paulo", at),
        (Some("GMT-3".to_owned()), "-3".to_owned())
    );
    assert_eq!(
        names("America/Chicago", at),
        (Some("CST".to_owned()), "-6".to_owned())
    );
    assert_eq!(names("+00:00", at).1, "+0");
    assert_eq!(
        names("Asia/Tokyo", at),
        (Some("GMT+9".to_owned()), "+9".to_owned())
    );
}

/// A named zone at UTC+0 with no name of its own is `GMT`, as ICU's localised GMT format writes a zero offset (PHP
/// intl), not `GMT+0`: London, Dublin and Lisbon in winter, the Azores in summer.
#[test]
fn zero_offset_named_zones_are_gmt() {
    let winter = "2031-03-04 09:00:00";
    let summer = "2031-08-30 09:00:00";
    assert_eq!(
        names("Europe/London", winter),
        (Some("GMT".to_owned()), "+0".to_owned())
    );
    assert_eq!(
        names("Europe/London", summer),
        (Some("GMT+1".to_owned()), "+1".to_owned())
    );
    assert_eq!(
        names("Europe/Dublin", winter),
        (Some("GMT".to_owned()), "+0".to_owned())
    );
    assert_eq!(
        names("Atlantic/Azores", summer),
        (Some("GMT".to_owned()), "+0".to_owned())
    );
    assert_eq!(names("WET", winter).0.as_deref(), Some("GMT"));
}

/// The POSIX-style zones are ICU's links to the US zones, named as they are: `CST6CDT` is `CST` in winter and `CDT`
/// in summer, as PHP intl (ICU 77) names it.
#[test]
fn posix_us_zones_named_as_their_cities() {
    let winter = "2031-03-04 09:00:00";
    let summer = "2031-08-30 09:00:00";
    assert_eq!(
        names("CST6CDT", winter),
        (Some("CST".to_owned()), "-6".to_owned())
    );
    assert_eq!(
        names("CST6CDT", summer),
        (Some("CDT".to_owned()), "-5".to_owned())
    );
    assert_eq!(names("EST5EDT", winter).0.as_deref(), Some("EST"));
    assert_eq!(names("MST7MDT", summer).0.as_deref(), Some("MDT"));
    assert_eq!(names("PST8PDT", winter).0.as_deref(), Some("PST"));
}

/// Offset zones (a site without `timezone_string`) are named as ICU names `GMT±HH:MM`: the localised GMT format,
/// `GMT` alone at zero.
#[test]
fn offset_zone_names() {
    let at = "2031-03-04 09:00:00";
    assert_eq!(
        names("+00:00", at),
        (Some("GMT".to_owned()), "+0".to_owned())
    );
    assert_eq!(
        names("+05:45", at),
        (Some("GMT+5:45".to_owned()), "+5.75".to_owned())
    );
    assert_eq!(
        names("-03:30", at),
        (Some("GMT-3:30".to_owned()), "-3.5".to_owned())
    );
    assert!(matches!(zone("+05:45"), Some(Zone::Offset(20700))));
    assert!(matches!(zone("-03:30"), Some(Zone::Offset(-12600))));
}

/// Daylight time is the zone's at that moment.
#[test]
fn daylight_names() {
    assert_eq!(
        names("America/Chicago", "2031-07-04 09:00:00"),
        (Some("CDT".to_owned()), "-5".to_owned())
    );
}

/// When ICU names nothing: PHP's abbreviation, unless it is an offset (`+0545`, `GMT+0000`) or empty; an empty ICU
/// name is no name.
#[test]
fn abbreviation_fallback() {
    assert_eq!(name_or_abbreviation(None, "CST"), Some("CST".to_owned()));
    assert_eq!(name_or_abbreviation(None, "+0545"), None);
    assert_eq!(name_or_abbreviation(None, "-03"), None);
    assert_eq!(name_or_abbreviation(None, "GMT+0000"), None);
    assert_eq!(name_or_abbreviation(None, ""), None);
    assert_eq!(name_or_abbreviation(Some(String::new()), "CST"), None);
    assert_eq!(
        name_or_abbreviation(Some("GMT+9".to_owned()), "JST"),
        Some("GMT+9".to_owned())
    );
}

#[test]
fn type_label_title_case() {
    let world = World::default();
    let label = |kind: &str| {
        let formatted = format(
            &world,
            &[event(kind, "2031-03-04 18:00:00", "2031-03-04 20:00:00")],
            "UTC",
        );
        formatted[0].get("typeLabel").cloned()
    };
    assert_eq!(label("meetup"), Some(s("Meetup")));
    assert_eq!(label("wordcamp"), Some(s("WordCamp")));
    assert_eq!(label("über event"), Some(s("Über Event")));
    assert_eq!(label("MEETUP-day"), Some(s("Meetup-day")));
    assert_eq!(label("-x  yZ"), Some(s("-X  Yz")));
    assert_eq!(label(""), Some(s("")));
}

/// A time zone that is not an identifier (`Not/A_Zone`, an offset, another case) is the site's.
#[test]
fn invalid_timezone_uses_site_zone() {
    for timezone in ["Not/A_Zone", "+05:00", "asia/tokyo", ""] {
        let world = World::default();
        *world.helpers.site_zone.borrow_mut() = Some("+05:45".to_owned());
        let formatted = format(
            &world,
            &[event(
                "meetup",
                "2031-03-04 18:00:00",
                "2031-03-04 20:00:00",
            )],
            timezone,
        );
        assert!(
            world
                .helpers
                .wp_dates
                .borrow()
                .iter()
                .all(|(_, _, zone)| zone == "+05:45"),
            "{timezone}: {:?}",
            world.helpers.wp_dates.borrow()
        );
        assert_eq!(
            formatted[0].get("timeZone"),
            Some(&Value::map([
                ("abbreviation", s("GMT+5:45")),
                ("offset", s("+5.75")),
            ])),
            "{timezone}"
        );
    }
}

#[test]
fn meetup_has_time_wordcamp_null() {
    let world = World::default();
    let formatted = format(
        &world,
        &[
            event("meetup", "2031-03-04 18:00:00", "2031-03-04 20:00:00"),
            event("wordcamp", "2031-03-04 18:00:00", "2031-03-04 20:00:00"),
        ],
        "America/Chicago",
    );
    assert_eq!(formatted[0].get("time"), Some(&s("12:00 pm")));
    assert_eq!(formatted[1].get("time"), Some(&Value::Null));
}

/// Each event's keys, in order; the title as sent (the API's own entities), the city from its location; events
/// that are not arrays skipped; missing fields empty.
#[test]
fn event_keys_and_fields() {
    let world = World::default();
    let formatted = format(
        &world,
        &[
            s("not an event"),
            event("meetup", "2031-03-04 18:00:00", "2031-03-04 20:00:00"),
            Value::map([("start_unix_timestamp", s("1930500000"))]),
        ],
        "America/Chicago",
    );
    assert_eq!(formatted.len(), 2);
    assert_eq!(
        formatted[0],
        Value::map([
            ("type", s("meetup")),
            ("typeLabel", s("Meetup")),
            ("title", s("Event &amp; more")),
            ("url", s("https://example.org/event")),
            ("city", s("Chicago, IL, USA")),
            ("date", s("Tuesday, Mar 4, 2031")),
            ("time", s("12:00 pm")),
            (
                "timeZone",
                Value::map([("abbreviation", s("CST")), ("offset", s("-6"))]),
            ),
        ])
    );
    assert_eq!(formatted[1].get("type"), Some(&s("")));
    assert_eq!(formatted[1].get("city"), Some(&s("")));
    assert_eq!(formatted[1].get("time"), Some(&Value::Null));
}

/// The formats are translated: `__( 'l, M j, Y' )` and the `_x()` month, day and year formats.
#[test]
fn formats_are_translated() {
    let world = World::default();
    world.helpers.with_context.borrow_mut().insert(
        ("F".to_owned(), "upcoming events month format".to_owned()),
        "M".to_owned(),
    );
    let formatted = format(
        &world,
        &[event(
            "meetup",
            "2031-03-04 09:00:00",
            "2031-03-06 18:00:00",
        )],
        "UTC",
    );
    assert_eq!(formatted[0].get("date"), Some(&s("Mar 4–6, 2031")));
}
