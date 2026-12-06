//! `FastCgiLiveRelay`: a live app's connections relayed through its worker pool (docs/live-mounts.md). The handshake
//! is a `GET` of the upgrade's URI and every message a `POST` to it, each an ordinary request built as
//! [`PhpRequestHandler`] builds a visitor's, on a visitor's worker, bounded by `request_timeout`.

use std::sync::Arc;

use bytes::Bytes;
use http::{HeaderValue, Method, StatusCode, header};
use speedyspec_runtime_contract::live::{MAX_MESSAGE, close};
use speedyspec_server_presentation::handlers::text;
use speedyspec_server_presentation::live_session::{frame_answer, handshake_answer};
use speedyspec_server_presentation::{FrameAnswer, Handshake, LiveEndpoint, LiveRequest, PhpCall};

use super::handler::{InternalError, PhpRequestHandler};

/// The largest handshake answer passed on to the client (a refusal's body).
const HANDSHAKE_LIMIT: usize = 64 * 1024;

/// See the module docs.
#[derive(Debug)]
pub struct FastCgiLiveRelay {
    handler: Arc<PhpRequestHandler>,
}

impl FastCgiLiveRelay {
    pub fn new(handler: Arc<PhpRequestHandler>) -> FastCgiLiveRelay {
        FastCgiLiveRelay { handler }
    }
}

#[salvo::async_trait]
impl LiveEndpoint for FastCgiLiveRelay {
    async fn handshake(
        &self,
        call: &PhpCall,
        request: &LiveRequest,
        offered: &[String],
    ) -> Handshake {
        let answer = self
            .handler
            .relay(
                call,
                request,
                &Method::GET,
                &request.headers,
                Bytes::new(),
                HANDSHAKE_LIMIT,
            )
            .await;
        match answer {
            Ok(response) if response.body().len() <= HANDSHAKE_LIMIT => {
                handshake_answer(response, offered)
            }
            Ok(_) => {
                tracing::warn!(
                    event = "live_handshake_failed",
                    reason = "the answer is too big"
                );
                Handshake::Refused(text(StatusCode::BAD_GATEWAY, "bad gateway"))
            }
            Err(InternalError::Timeout) => {
                Handshake::Refused(text(StatusCode::GATEWAY_TIMEOUT, "gateway timeout"))
            }
            Err(InternalError::Unavailable(why)) => {
                tracing::warn!(event = "live_handshake_failed", reason = %why);
                Handshake::Refused(text(StatusCode::BAD_GATEWAY, "bad gateway"))
            }
        }
    }

    async fn frame(&self, call: &PhpCall, request: &LiveRequest, body: Bytes) -> FrameAnswer {
        let mut headers = request.headers.clone();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from(body.len()));
        let answer = self
            .handler
            .relay(call, request, &Method::POST, &headers, body, MAX_MESSAGE)
            .await;
        match answer {
            Ok(response) => {
                let status = response.status();
                frame_answer(status, response.into_body())
            }
            Err(err) => {
                tracing::warn!(event = "live_message_failed", reason = %err);
                FrameAnswer::Close(close::INTERNAL)
            }
        }
    }
}
