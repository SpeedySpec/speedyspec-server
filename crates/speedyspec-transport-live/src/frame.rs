//! The frame run: one `POST /live` message, from bytes to the replies.

use std::rc::Rc;

use speedyspec_admin_contracts::{AdminCall, AdminReply};
use speedyspec_live_contracts::{
    Frame, LiveCredential, LiveDispatch, LiveGuard, RpcError, RpcId, RpcReply, codes,
};
use speedyspec_operation_contracts::Value;

use crate::codec::{decode_frame, replies_value, rpc_error};
use crate::resolve::CallResolver;
use crate::rest_map::reply_for;

/// What serves one frame. A Template Method: [`FrameRun::run`] fixes the order of the steps, and the resolver, the
/// dispatch and the guard are the parts that vary.
pub struct FrameRun {
    /// Finds the admin route of each call.
    pub resolver: CallResolver,
    /// Runs a resolved call as its REST route would.
    pub dispatch: Rc<dyn LiveDispatch>,
    /// Re-checks the caller before each call after the first.
    pub guard: Rc<dyn LiveGuard>,
    /// The most calls a batch may hold (WordPress's `rest_get_max_batch_size`).
    pub max_batch: Rc<dyn Fn() -> usize>,
}

impl FrameRun {
    /// Serves the frame `frame` carries in its body: 200 with the replies as one object (a single call) or a list (a
    /// batch), or 204 when every call was a notification. A batch runs in order, one call at a time.
    ///
    /// The first call rides on the frame's own WordPress authentication; before each later call the guard re-checks
    /// the credential, and a refusal answers that call and every later one with [`codes::SESSION_ENDED`].
    pub fn run(&self, frame: &AdminCall) -> AdminReply {
        let (calls, batch) = match decode_frame(&frame.raw_body) {
            Err(error) => return answer(vec![error_reply(RpcId::Null, error)], false),
            Ok(Frame::Single(call)) => (vec![call], false),
            Ok(Frame::Batch(calls)) => (calls, true),
        };
        if calls.len() > (self.max_batch)() {
            let error = rpc_error(
                codes::INVALID_REQUEST,
                "Invalid Request",
                Some("batch size"),
            );
            return answer(vec![error_reply(RpcId::Null, error)], false);
        }
        let credential = credential(frame);
        let mut refused: Option<(u16, String)> = None;
        let mut ran = 0usize;
        let mut replies = Vec::new();
        for parsed in calls {
            let call = match parsed {
                Ok(call) => call,
                Err((id, error)) => {
                    replies.push(error_reply(id, error));
                    continue;
                }
            };
            if refused.is_none() && ran > 0 {
                refused = self.guard.recheck(&credential, frame.user).err();
            }
            ran += 1;
            let reply = match &refused {
                Some((status, code)) => Err(refusal(*status, code)),
                None => self.resolver.resolve(&call).map(|resolved| {
                    reply_for(
                        call.id.clone().unwrap_or(RpcId::Null),
                        self.dispatch.dispatch(&resolved, frame),
                    )
                }),
            };
            // A notification is never answered, whatever happened to it.
            if let Some(id) = call.id {
                replies.push(reply.unwrap_or_else(|error| error_reply(id, error)));
            }
        }
        answer(replies, batch)
    }
}

fn error_reply(id: RpcId, error: RpcError) -> RpcReply {
    RpcReply::Error { id, error }
}

fn refusal(status: u16, code: &str) -> RpcError {
    RpcError {
        code: codes::SESSION_ENDED,
        message: "Session ended".to_owned(),
        data: Some(Value::map([
            ("status", Value::Int(i64::from(status))),
            ("code", Value::from(code)),
        ])),
    }
}

fn answer(replies: Vec<RpcReply>, batch: bool) -> AdminReply {
    match replies_value(replies, batch) {
        Some(body) => AdminReply::ok(body),
        None => AdminReply {
            status: 204,
            body: Value::Null,
            headers: Vec::new(),
        },
    }
}

/// The credential `frame` arrived with: `Authorization` (`Bearer` or `Basic`), else `Cookie`, else none.
pub fn credential(frame: &AdminCall) -> LiveCredential {
    if let Some(value) = frame.header("authorization") {
        let value = value.trim();
        if let Some((scheme, secret)) = value.split_once(' ') {
            let secret = secret.trim();
            if scheme.eq_ignore_ascii_case("bearer") {
                return LiveCredential::Bearer(secret.to_owned());
            }
            if scheme.eq_ignore_ascii_case("basic") {
                return LiveCredential::Basic(secret.to_owned());
            }
        }
    }
    match frame.header("cookie") {
        Some(cookie) if !cookie.is_empty() => LiveCredential::Cookie(cookie.to_owned()),
        _ => LiveCredential::None,
    }
}
