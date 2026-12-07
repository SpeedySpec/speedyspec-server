//! The end-to-end cases, each run over every transport (`every_case!` in `tests/websocket.rs` and
//! `tests/webtransport.rs`). Every call is signed out: nothing binds `Authentication` in the stand-in.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use speedyspec_live_contracts::codes::{
    INVALID_PARAMS, METHOD_NOT_FOUND, PARSE_ERROR, ROUTE_ERROR,
};
use speedyspec_runtime_contract::live::{BEARER_PREFIX, SUBPROTOCOL};

use super::{
    ADMIN_ORIGIN, Options, Rest, Server, Transport, admin_path, open, open_plain, ready_path, rpc,
};

const TRANSLATIONS: &str = "ss-admin-api/translations";
const ROUTER: &str = "ss-admin-api/router";
const SCREEN_PREFERENCES: &str = "ss-admin-api/screen-preferences";

fn translations_call(id: i64) -> Value {
    rpc(
        id,
        TRANSLATIONS,
        json!({"query": {"domain": "wp-admin-site", "locale": "en_US"}}),
    )
}

/// The REST answer of `GET translations?domain=wp-admin-site&locale=en_US`.
async fn rest_translations(server: &Server) -> Value {
    let (status, body) = Rest::connect(server).await.get_json(&ready_path()).await;
    assert_eq!(status, 200, "{body}");
    body
}

/// The live result equals the REST body of the same route.
pub async fn translations_over_live_equals_rest(transport: Transport) {
    let server = Server::start(Options::default());
    let rest = rest_translations(&server).await;
    let mut live = open_plain(&server, transport).await;
    let reply = live.call(&translations_call(1)).await;
    assert_eq!(reply["jsonrpc"], "2.0", "{reply}");
    assert_eq!(reply["id"], 1, "{reply}");
    assert!(reply.get("error").is_none(), "{reply}");
    assert_eq!(reply["result"], rest, "{reply}");
    live.close().await;
}

/// Signed out, `router` is the route's own 401, carried as a route error with the REST body's code and message.
pub async fn router_signed_out_is_route_error_401(transport: Transport) {
    let server = Server::start(Options::default());
    let (status, rest) = Rest::connect(&server)
        .await
        .get_json(&admin_path("/router"))
        .await;
    assert_eq!(status, 401, "{rest}");
    let mut live = open_plain(&server, transport).await;
    let reply = live.call(&rpc(7, ROUTER, json!({}))).await;
    assert_eq!(reply["id"], 7, "{reply}");
    let error = &reply["error"];
    assert_eq!(error["code"], ROUTE_ERROR, "{reply}");
    assert_eq!(error["data"]["status"], 401, "{reply}");
    assert_eq!(error["data"]["code"], rest["code"], "{reply}");
    assert_eq!(error["message"], rest["message"], "{reply}");
    live.close().await;
}

/// A batch answers its calls in order, and the notification in the middle gets no reply.
pub async fn batch_of_three_in_order_with_a_notification(transport: Transport) {
    let server = Server::start(Options::default());
    let rest = rest_translations(&server).await;
    let mut live = open_plain(&server, transport).await;
    let batch = json!([
        translations_call(1),
        {"jsonrpc": "2.0", "method": ROUTER},
        rpc(3, ROUTER, json!({})),
    ]);
    let replies = live.call(&batch).await;
    let replies = replies.as_array().unwrap_or_else(|| panic!("{replies}"));
    assert_eq!(replies.len(), 2, "{replies:?}");
    assert_eq!(replies[0]["id"], 1, "{replies:?}");
    assert_eq!(replies[0]["result"], rest, "{replies:?}");
    assert_eq!(replies[1]["id"], 3, "{replies:?}");
    assert_eq!(replies[1]["error"]["data"]["status"], 401, "{replies:?}");
    live.close().await;
}

/// A method that names no route is "method not found".
pub async fn unknown_method_is_32601(transport: Transport) {
    let server = Server::start(Options::default());
    let mut live = open_plain(&server, transport).await;
    let reply = live
        .call(&rpc(2, "ss-admin-api/no-such-route", json!({})))
        .await;
    assert_eq!(reply["id"], 2, "{reply}");
    assert_eq!(reply["error"]["code"], METHOD_NOT_FOUND, "{reply}");
    live.close().await;
}

/// A path parameter that would leave its segment is "invalid params", never another route.
pub async fn bad_path_param_is_32602(transport: Transport) {
    let server = Server::start(Options::default());
    let mut live = open_plain(&server, transport).await;
    let reply = live
        .call(&rpc(
            4,
            SCREEN_PREFERENCES,
            json!({"path": {"screen": "../router"}, "body": {}}),
        ))
        .await;
    assert_eq!(reply["id"], 4, "{reply}");
    assert_eq!(reply["error"]["code"], INVALID_PARAMS, "{reply}");
    assert_eq!(reply["error"]["data"]["reason"], "path", "{reply}");
    live.close().await;
}

/// Cross-site WebSocket hijacking: a foreign `Origin` is refused at the upgrade with the app's 403.
pub async fn foreign_origin_is_refused(transport: Transport) {
    let server = Server::start(Options::default());
    let refused = match open(
        &server,
        transport,
        &[SUBPROTOCOL],
        &[("origin", "https://evil.example")],
    )
    .await
    {
        Ok(_) => panic!("{transport:?}: a foreign origin was upgraded"),
        Err(refused) => refused,
    };
    assert_eq!(refused.status, 403, "{refused:?}");
    assert_eq!(refused.body["code"], "ss_admin_live_origin", "{refused:?}");
}

/// The allow-listed admin origin is upgraded, and its calls answer.
pub async fn allowed_admin_origin_is_accepted(transport: Transport) {
    let server = Server::start(Options::default());
    let rest = rest_translations(&server).await;
    let mut live = open(
        &server,
        transport,
        &[SUBPROTOCOL],
        &[("origin", ADMIN_ORIGIN)],
    )
    .await
    .unwrap_or_else(|refused| panic!("{transport:?}: refused: {refused:?}"));
    let reply = live.call(&translations_call(1)).await;
    assert_eq!(reply["result"], rest, "{reply}");
    live.close().await;
}

/// A bearer token that is not a session is refused before any upgrade, with WordPress's REST authentication answer.
pub async fn forged_bearer_is_refused_at_upgrade(transport: Transport) {
    let server = Server::start(Options::default());
    let forged = format!("{BEARER_PREFIX}not-a-token");
    let refused = match open(&server, transport, &[SUBPROTOCOL, &forged], &[]).await {
        Ok(_) => panic!("{transport:?}: a forged bearer was upgraded"),
        Err(refused) => refused,
    };
    assert_eq!(refused.status, 401, "{refused:?}");
    assert_eq!(
        refused.body["code"], "ss_admin_invalid_session",
        "{refused:?}"
    );
}

/// A frame that is not JSON answers a parse error, and the same session's next call is served.
pub async fn worker_survives_a_bad_frame(transport: Transport) {
    let server = Server::start(Options::default());
    let rest = rest_translations(&server).await;
    let mut live = open_plain(&server, transport).await;
    let reply = live.send_raw("{").await;
    assert_eq!(reply["error"]["code"], PARSE_ERROR, "{reply}");
    assert_eq!(reply["id"], Value::Null, "{reply}");
    let reply = live.call(&translations_call(2)).await;
    assert_eq!(reply["id"], 2, "{reply}");
    assert_eq!(reply["result"], rest, "{reply}");
    live.close().await;
}

/// One session's frames are served by more than one worker: with two workers, 20 frames sent without waiting all
/// answer, and the app's own record of each request shows both workers' PIDs on the frames.
pub async fn session_not_pinned(transport: Transport) {
    const FRAMES: i64 = 20;
    let server = Server::start(Options {
        workers: 2,
        ..Options::default()
    });
    let mut live = open_plain(&server, transport).await;
    for id in 1..=FRAMES {
        live.send(&translations_call(id).to_string()).await;
    }
    let mut ids = BTreeSet::new();
    for _ in 0..FRAMES {
        let reply: Value = serde_json::from_str(&live.recv().await).unwrap();
        assert!(reply.get("result").is_some(), "{reply}");
        ids.insert(reply["id"].as_i64().unwrap());
    }
    assert_eq!(ids, (1..=FRAMES).collect::<BTreeSet<_>>());
    live.close().await;

    let live_path = super::live_path();
    let frames: Vec<_> = server
        .requests()
        .into_iter()
        .filter(|served| served.method == "POST" && served.uri == live_path)
        .collect();
    assert_eq!(frames.len(), FRAMES as usize, "{frames:?}");
    let pids: BTreeSet<u64> = frames.iter().map(|served| served.pid).collect();
    assert_eq!(pids.len(), 2, "every frame went to one worker: {frames:?}");
}
