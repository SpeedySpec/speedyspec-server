//! The People users routes: stock WordPress's `wp-admin/v1` against SpeedySpec's `ss-admin-api/v1`, signed in as an
//! administrator, over the same MySQL data. Reported, never a gate. The sides and the environment are in
//! `people/mod.rs`.
//!
//! - `users/generate-password` (GET): a new password, `wp_generate_password( 24 )`.
//! - `users/me/color-scheme` (POST `scheme=light`): the administrator's `admin_color` meta. The first request changes
//!   it; every later one writes the same value again.
//! - `users/delete` with no ids (POST `ids=[]`): the redirect path, back to the referer, with nothing deleted.

mod people;

use std::time::Duration;

use criterion::Criterion;
use people::{Side, Stock, Worker, request};
use speedyspec_admin_parity::transport::Request;

/// One case: the route, its method and body, and the status both sides are expected to answer.
struct Case {
    name: &'static str,
    method: &'static str,
    route: &'static str,
    body: Option<&'static str>,
    status: u16,
}

const CASES: [Case; 3] = [
    Case {
        name: "users/generate-password",
        method: "GET",
        route: "/users/generate-password",
        body: None,
        status: 200,
    },
    Case {
        name: "users/me/color-scheme",
        method: "POST",
        route: "/users/me/color-scheme",
        body: Some(r#"{"scheme":"light"}"#),
        status: 200,
    },
    Case {
        name: "users/delete/no-ids-redirect",
        method: "POST",
        route: "/users/delete",
        body: Some(r#"{"ids":[],"referer":"users.php?paged=2"}"#),
        status: 200,
    },
];

fn ss_request(case: &Case) -> Request {
    request(Side::SpeedySpec, None, case.method, case.route, case.body)
}

/// Cold: a fresh worker (or a restarted php-fpm), then the first request. Printed, not criterion.
fn cold(database: &[(String, String)], stock: Option<&Stock>, samples: usize) {
    for case in &CASES {
        let mut firsts = Vec::new();
        for _ in 0..samples {
            let (worker, up, status) = Worker::start_with(database, &ss_request(case));
            firsts.push((up, status));
            drop(worker);
        }
        people::print_cold(
            Side::SpeedySpec,
            case.name,
            "spawn to first answer",
            &firsts,
            case.status,
        );
    }
    let (Some(stock), Some(container)) = (stock, people::stock_php()) else {
        println!("cold  stock       skipped (SPEEDYSPEC_BENCH_STOCK_PHP not set)");
        return;
    };
    for case in &CASES {
        let req = request(Side::Stock, Some(stock), case.method, case.route, case.body);
        let firsts: Vec<(Duration, u16)> = (0..samples)
            .map(|_| people::stock_cold_once(&container, stock, &req))
            .collect();
        people::print_cold(
            Side::Stock,
            case.name,
            "first request after a php-fpm restart",
            &firsts,
            case.status,
        );
    }
}

fn main() {
    let database = match people::database_env() {
        Ok(database) => database,
        Err(why) => {
            eprintln!(
                "{why}: the SpeedySpec side needs the stock site's database; nothing is measured"
            );
            return;
        }
    };
    let stock = Stock::from_env();
    if stock.is_none() {
        eprintln!("SPEEDYSPEC_BENCH_STOCK_URL is not set: the stock side is skipped");
    }
    let (worker, up, _) = Worker::start_with(&database, &ss_request(&CASES[0]));
    println!("speedyspec worker up in {}", people::ms(up));

    let mut c = Criterion::default()
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(3))
        .sample_size(50)
        .configure_from_args();
    for case in &CASES {
        let mut group = c.benchmark_group(case.name);
        let ss = ss_request(case);
        people::check(
            case.name,
            Side::SpeedySpec,
            &worker.target,
            &ss,
            case.status,
        );
        group.bench_function(Side::SpeedySpec.name(), |b| {
            b.iter(|| people::send(&worker.target, &ss))
        });
        if let Some(stock) = &stock {
            let req = request(Side::Stock, Some(stock), case.method, case.route, case.body);
            people::check(case.name, Side::Stock, &stock.target, &req, case.status);
            group.bench_function(Side::Stock.name(), |b| {
                b.iter(|| people::send(&stock.target, &req))
            });
        }
        group.finish();
    }
    c.final_summary();
    drop(worker);
    if let Some(samples) = people::cold_samples() {
        cold(&database, stock.as_ref(), samples);
    }
}
