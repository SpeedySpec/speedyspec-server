//! The JSON-RPC 2.0 codec: bytes to [`Frame`] and replies to bytes.

use std::collections::BTreeMap;

use indexmap::IndexMap;
use serde_json::{Map, Number, Value as Json};
use speedyspec_live_contracts::{Frame, LiveParams, RpcCall, RpcError, RpcId, RpcReply, codes};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;

/// The error data `{reason}` that names which part of a call was wrong.
pub(crate) fn reason(reason: &str) -> Option<Value> {
    Some(Value::map([("reason", Value::from(reason))]))
}

pub(crate) fn rpc_error(code: i64, message: &str, why: Option<&str>) -> RpcError {
    RpcError {
        code,
        message: message.to_owned(),
        data: why.and_then(reason),
    }
}

type Parsed = Result<RpcCall, (RpcId, RpcError)>;

/// Decodes one frame. `Err` answers the whole frame with a null id: [`codes::PARSE_ERROR`] for bad JSON,
/// [`codes::INVALID_REQUEST`] for an empty batch or a frame that is neither an object nor an array. A call that is
/// wrong on its own comes back inside the [`Frame`], with its id.
pub fn decode_frame(bytes: &[u8]) -> Result<Frame, RpcError> {
    let json: Json = serde_json::from_slice(bytes)
        .map_err(|_| rpc_error(codes::PARSE_ERROR, "Parse error", None))?;
    match json {
        Json::Array(items) if items.is_empty() => Err(rpc_error(
            codes::INVALID_REQUEST,
            "Invalid Request",
            Some("empty batch"),
        )),
        Json::Array(items) => Ok(Frame::Batch(items.into_iter().map(call_of).collect())),
        Json::Object(_) => Ok(Frame::Single(call_of(json))),
        _ => Err(rpc_error(codes::INVALID_REQUEST, "Invalid Request", None)),
    }
}

// The error shape is `Frame`'s own, from the contracts crate.
#[allow(clippy::result_large_err)]
fn call_of(json: Json) -> Parsed {
    let Json::Object(mut object) = json else {
        return Err((
            RpcId::Null,
            rpc_error(codes::INVALID_REQUEST, "Invalid Request", None),
        ));
    };
    // The id first, so every later error can carry it.
    let id = match object.remove("id") {
        None => None,
        Some(Json::Null) => Some(RpcId::Null),
        Some(Json::String(s)) => Some(RpcId::String(s)),
        Some(Json::Number(n)) => match n.as_i64() {
            Some(n) => Some(RpcId::Number(n)),
            None => {
                return Err((
                    RpcId::Null,
                    rpc_error(codes::INVALID_REQUEST, "Invalid Request", Some("id")),
                ));
            }
        },
        Some(_) => {
            return Err((
                RpcId::Null,
                rpc_error(codes::INVALID_REQUEST, "Invalid Request", Some("id")),
            ));
        }
    };
    let error_id = id.clone().unwrap_or(RpcId::Null);
    let invalid = |why: &str| {
        (
            error_id.clone(),
            rpc_error(codes::INVALID_REQUEST, "Invalid Request", Some(why)),
        )
    };
    if object.get("jsonrpc") != Some(&Json::String("2.0".to_owned())) {
        return Err(invalid("jsonrpc"));
    }
    let Some(Json::String(method)) = object.remove("method") else {
        return Err(invalid("method"));
    };
    let params = match object.remove("params") {
        None | Some(Json::Null) => LiveParams::default(),
        Some(Json::Object(params)) => params_of(params).map_err(|e| (error_id.clone(), e))?,
        Some(_) => {
            return Err((
                error_id,
                rpc_error(codes::INVALID_PARAMS, "Invalid params", Some("params")),
            ));
        }
    };
    Ok(RpcCall { id, method, params })
}

fn params_of(mut params: Map<String, Json>) -> Result<LiveParams, RpcError> {
    let bad = |why: &str| rpc_error(codes::INVALID_PARAMS, "Invalid params", Some(why));
    let method = match params.remove("method") {
        None | Some(Json::Null) => None,
        Some(Json::String(name)) => Some(RestMethod::parse(&name).ok_or_else(|| bad("method"))?),
        Some(_) => return Err(bad("method")),
    };
    let path = match params.remove("path") {
        None | Some(Json::Null) => BTreeMap::new(),
        Some(Json::Object(entries)) => entries
            .into_iter()
            .map(|(k, v)| match v {
                Json::String(s) => Ok((k, s)),
                Json::Number(n) => Ok((k, n.to_string())),
                _ => Err(bad("path")),
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(bad("path")),
    };
    let query = match params.remove("query") {
        None | Some(Json::Null) => BTreeMap::new(),
        Some(Json::Object(entries)) => entries.into_iter().map(|(k, v)| (k, to_value(v))).collect(),
        Some(_) => return Err(bad("query")),
    };
    let body = match params.remove("body") {
        None | Some(Json::Null) => None,
        Some(body @ Json::Object(_)) => Some(to_value(body)),
        Some(_) => return Err(bad("body")),
    };
    let site = match params.remove("site") {
        None | Some(Json::Null) => None,
        Some(Json::String(site)) => Some(site),
        Some(Json::Number(n)) => Some(n.to_string()),
        Some(_) => return Err(bad("site")),
    };
    Ok(LiveParams {
        method,
        path,
        query,
        body,
        site,
    })
}

fn to_value(json: Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Float(n.as_f64().unwrap_or(f64::NAN)),
        },
        Json::String(s) => Value::String(s),
        Json::Array(items) => Value::List(items.into_iter().map(to_value).collect()),
        Json::Object(entries) => Value::Map(
            entries
                .into_iter()
                .map(|(k, v)| (k, to_value(v)))
                .collect::<IndexMap<_, _>>(),
        ),
    }
}

fn to_json(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Int(i) => Json::Number((*i).into()),
        Value::Float(f) => Number::from_f64(*f).map_or(Json::Null, Json::Number),
        Value::String(s) => Json::String(s.clone()),
        Value::Binary(bytes) => Json::String(String::from_utf8_lossy(bytes).into_owned()),
        Value::DateTime(dt) => Json::String(dt.format("%Y-%m-%dT%H:%M:%S").to_string()),
        Value::List(items) => Json::Array(items.iter().map(to_json).collect()),
        Value::Map(entries) => Json::Object(
            entries
                .iter()
                .map(|(k, v)| (k.clone(), to_json(v)))
                .collect(),
        ),
    }
}

/// The replies as one value: an object for a single call, a list for a batch; `None` when there is nothing to send
/// (every call was a notification).
pub(crate) fn replies_value(replies: Vec<RpcReply>, batch: bool) -> Option<Value> {
    if replies.is_empty() {
        return None;
    }
    if batch {
        Some(Value::List(
            replies.iter().map(RpcReply::to_value).collect(),
        ))
    } else {
        replies.first().map(RpcReply::to_value)
    }
}

/// Encodes `replies` as JSON: one object when `batch` is false, an array when it is true. `None`: nothing to send.
pub fn encode_replies(replies: Vec<RpcReply>, batch: bool) -> Option<Vec<u8>> {
    let value = replies_value(replies, batch)?;
    serde_json::to_vec(&to_json(&value)).ok()
}
