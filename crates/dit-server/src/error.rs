//! What a handler can fail with, and the one place each failure becomes
//! an HTTP status and a JSON body.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use dit_core::DitError;

/// What a handler can fail with, before it becomes an HTTP response.
pub(crate) enum ServerError {
    /// Passed through from the workspace; carries its own message.
    Dit(DitError),
    /// The request named something that isn't a type/priority we know.
    BadRequest(String),
    /// Resolution found nothing under that id or short ref.
    NotFound(String),
    /// The person asking may not do this (team mode, ADR 0037).
    Forbidden(String),
    /// A state the workspace cannot be in after a successful write — the
    /// kind of thing that means a bug, reported rather than panicked on.
    Internal(String),
}

impl From<DitError> for ServerError {
    fn from(e: DitError) -> Self {
        ServerError::Dit(e)
    }
}

/// The `{ "error": ... }` body every failure returns — one shape, so the
/// client has one thing to parse.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    pub(crate) fn bad_request(message: String) -> ApiError {
        ApiError {
            status: StatusCode::BAD_REQUEST,
            message,
        }
    }

    pub(crate) fn not_found(message: String) -> ApiError {
        ApiError {
            status: StatusCode::NOT_FOUND,
            message,
        }
    }

    pub(crate) fn internal(message: &str) -> ApiError {
        ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: message.to_owned(),
        }
    }
}

impl From<ServerError> for ApiError {
    fn from(e: ServerError) -> Self {
        match e {
            // Busy is the one conflict-shaped failure: another writer holds
            // the lock, and the client's honest move is to retry, not to
            // report breakage.
            ServerError::Dit(err @ DitError::Busy { .. }) => ApiError {
                status: StatusCode::CONFLICT,
                message: err.to_string(),
            },
            // A DQL string the compiler rejects is the request's fault.
            ServerError::Dit(DitError::Query(q)) => ApiError {
                status: StatusCode::BAD_REQUEST,
                message: q.to_string(),
            },
            // A missing issue is the request naming something that isn't
            // there — the same 404 the resolver produces directly.
            ServerError::Dit(DitError::NotFound(m)) => ApiError::not_found(m),
            ServerError::Dit(err @ DitError::Missing(_)) => ApiError::not_found(err.to_string()),
            // A reference matching several issues (ADR 0018): the client
            // must restate it; the candidate list rides the message.
            ServerError::Dit(err @ DitError::Ambiguous { .. }) => ApiError {
                status: StatusCode::CONFLICT,
                message: err.to_string(),
            },
            // A page path that is not a legal location (wrong root,
            // traversal shape, not `.md`) is a malformed request the
            // editor can show inline — same class as a DQL parse error.
            ServerError::Dit(err @ DitError::DocPath(_)) => ApiError {
                status: StatusCode::BAD_REQUEST,
                message: err.to_string(),
            },
            // A picture over the cap is too large, not malformed.
            ServerError::Dit(
                err @ DitError::Attachment(dit_core::AttachmentError::TooLarge(_)),
            ) => ApiError {
                status: StatusCode::PAYLOAD_TOO_LARGE,
                message: err.to_string(),
            },
            // Not an image, or a path outside an `attachments/` folder.
            ServerError::Dit(err @ DitError::Attachment(_)) => ApiError {
                status: StatusCode::BAD_REQUEST,
                message: err.to_string(),
            },
            // The facade refusing a takeover (migrating a dirty tree, a
            // layout the workspace already has) is a state the client can
            // surface and retry from — not a server fault.
            ServerError::Dit(err @ DitError::Refuse(_)) => ApiError {
                status: StatusCode::CONFLICT,
                message: err.to_string(),
            },
            ServerError::Dit(e) => ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: e.to_string(),
            },
            ServerError::BadRequest(m) => ApiError::bad_request(m),
            ServerError::NotFound(m) => ApiError::not_found(m),
            ServerError::Forbidden(m) => ApiError {
                status: StatusCode::FORBIDDEN,
                message: m,
            },
            ServerError::Internal(m) => ApiError::internal(&m),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = serde_json::json!({ "error": self.message });
        (self.status, Json(body)).into_response()
    }
}

pub(crate) type CResult<T> = Result<T, ServerError>;
