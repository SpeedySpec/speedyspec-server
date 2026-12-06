//! The People privacy route `privacy/requests/bulk` with `delete` of one fixture request: stock WordPress's
//! `wp-admin/v1` against SpeedySpec's `ss-admin-api/v1`, signed in as an administrator, over the same MySQL data.
//! Reported, never a gate. The sides and the environment are in `people/mod.rs`; this bench also needs:
//!
//! - `SPEEDYSPEC_BENCH_MYSQL_CONTAINER=wp-record-people-mysql-1`: the stock site's MySQL container, where each
//!   measured request's fixture is inserted (untimed) with the `mysql` client;
//! - `SPEEDYSPEC_BENCH_WORDPRESS=<the stock site's src/>`: WordPress's own files at the pin that `wp_delete_post()`
//!   calls and no area declares yet (`WP_Post`, comment.php, revision.php), loaded by the stand-in for privacy
//!   requests. The SpeedySpec side's delete therefore runs some of WordPress's own PHP.
//!
//! Each iteration inserts one `export_personal_data` request of the seeded subscriber (untimed), then times the request
//! that deletes it, so there is one fixture pending at a time and the table holds the seed's requests plus the one
//! being deleted. The stock answer also renders the requests list over those; SpeedySpec's answers `list: null` with
//! `unavailable: ["privacy-list"]` (no list port is bound yet), so stock does more work in this row.

mod people;

use std::process::Command;
use std::time::{Duration, Instant};

use criterion::{Criterion, SamplingMode};
use people::{Side, Stock, Worker, request};
use speedyspec_admin_parity::transport::{Request, Target};

const NAME: &str = "privacy/requests/bulk/delete-one";
const ROUTE: &str = "/privacy/requests/bulk";
/// The fixture requests' mark, in `guid`.
const MARK: &str = "speedyspec-bench";

/// The fixture requests, in the stock site's MySQL.
struct Fixtures {
    container: String,
    user: String,
    password: String,
    name: String,
}

impl Fixtures {
    fn new(container: String, database: &[(String, String)]) -> Fixtures {
        let get = |key: &str| {
            database
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        Fixtures {
            container,
            user: get("DB_USER"),
            password: get("DB_PASSWORD"),
            name: get("DB_NAME"),
        }
    }

    /// Runs `statements` with the container's `mysql` client. The password goes through the environment
    /// (`MYSQL_PWD`, passed on by `docker exec -e`), never the command line.
    fn sql(&self, statements: &str) -> String {
        let out = Command::new("docker")
            .args(["exec", "-e", "MYSQL_PWD", &self.container, "mysql", "-N"])
            .arg(format!("-u{}", self.user))
            .env("MYSQL_PWD", &self.password)
            .args([&self.name, "-e", statements])
            .output()
            .expect("docker exec mysql");
        assert!(
            out.status.success(),
            "mysql: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Inserts `count` pending export requests of the seeded subscriber (user 3), as `wp_create_user_request()` would
    /// store them, and answers their IDs.
    fn insert(&self, count: u64) -> Vec<u64> {
        let out = self.sql(&format!(
            "SET SESSION cte_max_recursion_depth = {depth};
             INSERT INTO wp_posts (post_author, post_date, post_date_gmt, post_content, post_title, post_excerpt,
               post_status, comment_status, ping_status, post_password, post_name, to_ping, pinged, post_modified,
               post_modified_gmt, post_content_filtered, post_parent, guid, menu_order, post_type, post_mime_type,
               comment_count)
             WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {count})
             SELECT 3, NOW(), UTC_TIMESTAMP(), '', 'subscriber@example.com', '', 'request-pending', 'closed', 'closed',
               '', 'export_personal_data', '', '', NOW(), UTC_TIMESTAMP(), '', 0, '{MARK}', 0, 'user_request', '', 0
             FROM n;
             SELECT ID FROM wp_posts WHERE guid = '{MARK}' ORDER BY ID;",
            depth = count.max(1000)
        ));
        let ids: Vec<u64> = out
            .lines()
            .filter_map(|line| line.trim().parse().ok())
            .collect();
        assert_eq!(ids.len() as u64, count, "the fixture requests: {out}");
        ids
    }

    /// Removes any fixture request a failed delete left.
    fn clear(&self) {
        self.sql(&format!(
            "DELETE FROM wp_posts WHERE guid = '{MARK}' AND post_type = 'user_request';"
        ));
    }
}

fn delete(side: Side, stock: Option<&Stock>, id: u64) -> Request {
    let body = format!(r#"{{"action":"delete","ids":[{id}],"type":"export_personal_data"}}"#);
    request(side, stock, "POST", ROUTE, Some(&body))
}

/// `iters` deletes on `side`, each of a request inserted just before it (untimed), so one fixture is pending at a time;
/// the time of the deletes alone.
fn measure(
    fixtures: &Fixtures,
    side: Side,
    stock: Option<&Stock>,
    target: &dyn Target,
    iters: u64,
) -> Duration {
    let mut total = Duration::ZERO;
    let mut refused = 0;
    for _ in 0..iters {
        let req = delete(side, stock, fixtures.insert(1)[0]);
        let started = Instant::now();
        let answer = people::send(target, &req);
        total += started.elapsed();
        if answer.status != 200 {
            refused += 1;
            fixtures.clear();
        }
    }
    if refused > 0 {
        eprintln!(
            "NOTE {} {NAME}: {refused} of {iters} answered other than 200",
            side.name()
        );
    }
    total
}

/// Cold: a fresh worker (or a restarted php-fpm), then the first request, a delete. Printed, not criterion.
fn cold(database: &[(String, String)], fixtures: &Fixtures, stock: Option<&Stock>, samples: usize) {
    let firsts: Vec<(Duration, u16)> = (0..samples)
        .map(|_| {
            let id = fixtures.insert(1)[0];
            let (worker, up, status) =
                Worker::start_with(database, &delete(Side::SpeedySpec, None, id));
            drop(worker);
            fixtures.clear();
            (up, status)
        })
        .collect();
    people::print_cold(
        Side::SpeedySpec,
        NAME,
        "spawn to first answer",
        &firsts,
        200,
    );
    fixtures.clear();
    let (Some(stock), Some(container)) = (stock, people::stock_php()) else {
        println!("cold  stock       skipped (SPEEDYSPEC_BENCH_STOCK_PHP not set)");
        return;
    };
    let firsts: Vec<(Duration, u16)> = (0..samples)
        .map(|_| {
            let id = fixtures.insert(1)[0];
            let sample =
                people::stock_cold_once(&container, stock, &delete(Side::Stock, Some(stock), id));
            fixtures.clear();
            sample
        })
        .collect();
    people::print_cold(
        Side::Stock,
        NAME,
        "first request after a php-fpm restart",
        &firsts,
        200,
    );
    fixtures.clear();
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
    let Ok(container) = std::env::var("SPEEDYSPEC_BENCH_MYSQL_CONTAINER") else {
        eprintln!(
            "SPEEDYSPEC_BENCH_MYSQL_CONTAINER is not set: no fixture requests, nothing is measured"
        );
        return;
    };
    if std::env::var_os("SPEEDYSPEC_BENCH_WORDPRESS").is_none() {
        eprintln!(
            "SPEEDYSPEC_BENCH_WORDPRESS is not set: the SpeedySpec side cannot delete a post, nothing is measured"
        );
        return;
    }
    let fixtures = Fixtures::new(container, &database);
    fixtures.clear();
    let stock = Stock::from_env();
    if stock.is_none() {
        eprintln!("SPEEDYSPEC_BENCH_STOCK_URL is not set: the stock side is skipped");
    }
    let probe = delete(Side::SpeedySpec, None, fixtures.insert(1)[0]);
    let (worker, up, _) = Worker::start_with(&database, &probe);
    println!("speedyspec worker up in {}", people::ms(up));

    let mut c = Criterion::default()
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(3))
        .sample_size(20)
        .configure_from_args();
    let mut group = c.benchmark_group(NAME);
    // Each iteration's untimed insert takes longer than its timed request: flat sampling keeps the run short.
    group.sampling_mode(SamplingMode::Flat);
    let check = delete(Side::SpeedySpec, None, fixtures.insert(1)[0]);
    people::check(NAME, Side::SpeedySpec, &worker.target, &check, 200);
    group.bench_function(Side::SpeedySpec.name(), |b| {
        b.iter_custom(|iters| measure(&fixtures, Side::SpeedySpec, None, &worker.target, iters))
    });
    if let Some(stock) = &stock {
        let check = delete(Side::Stock, Some(stock), fixtures.insert(1)[0]);
        people::check(NAME, Side::Stock, &stock.target, &check, 200);
        group.bench_function(Side::Stock.name(), |b| {
            b.iter_custom(|iters| {
                measure(&fixtures, Side::Stock, Some(stock), &stock.target, iters)
            })
        });
    }
    group.finish();
    c.final_summary();
    drop(worker);
    if let Some(samples) = people::cold_samples() {
        cold(&database, &fixtures, stock.as_ref(), samples);
    }
    fixtures.clear();
}
