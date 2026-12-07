//! The Adapter from a route's REST answer to a JSON-RPC reply.

use speedyspec_live_contracts::{LiveOutcome, RpcError, RpcId, RpcReply, codes};
use speedyspec_operation_contracts::Value;

/// The reply for `id` from what its route answered. A status below 400 is a result (`null` for 204). From 400 it is
/// an error [`codes::ROUTE_ERROR`] with WordPress's `message` and `{status, code, data}`; a body that is not
/// WordPress's error shape keeps the message `route error` and the whole body in `data.body`. Response headers are
/// not carried.
pub fn reply_for(id: RpcId, outcome: LiveOutcome) -> RpcReply {
    let LiveOutcome { status, body } = outcome;
    if status < 400 {
        let result = if status == 204 { Value::Null } else { body };
        return RpcReply::Result { id, result };
    }
    let status_value = Value::Int(i64::from(status));
    let error = match body.get("message") {
        Some(Value::String(message)) => RpcError {
            code: codes::ROUTE_ERROR,
            message: message.clone(),
            data: Some(Value::map([
                ("status", status_value),
                ("code", body.get("code").cloned().unwrap_or(Value::Null)),
                ("data", body.get("data").cloned().unwrap_or(Value::Null)),
            ])),
        },
        _ => RpcError {
            code: codes::ROUTE_ERROR,
            message: "route error".to_owned(),
            data: Some(Value::map([("status", status_value), ("body", body)])),
        },
    };
    RpcReply::Error { id, error }
}
