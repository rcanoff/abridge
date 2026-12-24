//! Bearer token parsing and validation for authenticated HTTP routes.

use axum::{
  Json,
  extract::State,
  http::{Request, StatusCode, header::WWW_AUTHENTICATE},
  middleware::Next,
  response::{IntoResponse, Response},
};
use serde_json::json;
use std::sync::{Arc, RwLock};
use zeroize::Zeroizing;

use crate::mcp::McpState;

pub(crate) struct BotSession {
  pub token: Zeroizing<String>,
  pub tunnel: Arc<crate::tunnel::TunnelSlot>,
  pub state: Arc<McpState>,
}

/// The live credential table. Replacing its entries takes effect on the next request, without rebinding.
pub(crate) type Sessions = Arc<RwLock<Vec<Arc<BotSession>>>>;

pub fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
  if left.len() != right.len() {
    return false;
  }

  let mut diff = 0u8;
  for (a, b) in left.iter().zip(right.iter()) {
    diff |= a ^ b;
  }
  diff == 0
}

pub fn parse_bearer_token(header_value: &str) -> Option<&str> {
  let trimmed = header_value.trim();
  let (scheme, token) = trimmed.split_once(' ')?;
  if !scheme.eq_ignore_ascii_case("bearer") {
    return None;
  }

  let token = token.trim();
  if token.is_empty() {
    return None;
  }

  Some(token)
}

pub fn unauthorized_response() -> Response {
  (
    StatusCode::UNAUTHORIZED,
    [(WWW_AUTHENTICATE, "Bearer")],
    Json(json!({
      "error": "unauthorized",
      "message": "missing or invalid bearer token"
    })),
  )
    .into_response()
}

fn request_token(request: &Request<axum::body::Body>) -> Option<&str> {
  let path_token = request.uri().path().strip_prefix("/mcp/");
  let mut headers = request.headers().get_all(http::header::AUTHORIZATION).iter();
  let Some(header) = headers.next() else {
    return path_token;
  };
  let token = parse_bearer_token(header.to_str().ok()?)?;
  if headers.next().is_some() || path_token.is_some_and(|path| !constant_time_eq(token.as_bytes(), path.as_bytes())) {
    return None;
  }
  Some(token)
}

pub async fn require_bearer(
  State(sessions): State<Sessions>,
  mut request: Request<axum::body::Body>,
  next: Next,
) -> Response {
  let Some(provided) = request_token(&request) else {
    return unauthorized_response();
  };
  // Compare every key. Only the matching immutable state, never the credentials, reaches dispatch.
  // The block releases the table before dispatch, so a slow request never delays a replacement.
  let (selected, traffic) = {
    let Ok(sessions) = sessions.read() else {
      return unauthorized_response();
    };
    let mut selected = None;
    let mut traffic = None;
    let tunnel = request.uri().path() == "/mcp" && provided.starts_with(crate::tunnel::PREFIX);
    for session in sessions.iter() {
      if constant_time_eq(provided.as_bytes(), session.token.as_bytes()) {
        selected = Some(&session.state);
      }
      if tunnel && let Some(observation) = session.tunnel.authenticate(provided) {
        selected = Some(&session.state);
        traffic = Some(observation);
      }
    }
    (selected.cloned(), traffic)
  };
  let Some(state) = selected else {
    return unauthorized_response();
  };
  request.extensions_mut().insert(state);
  if let Some(traffic) = traffic {
    request.extensions_mut().insert(traffic);
  }
  next.run(request).await
}

#[cfg(test)]
mod tests {
  use super::{constant_time_eq, parse_bearer_token};

  #[test]
  fn parse_bearer_accepts_standard_header() {
    assert_eq!(parse_bearer_token("Bearer secret-token"), Some("secret-token"));
  }

  #[test]
  fn parse_bearer_rejects_missing_scheme() {
    assert_eq!(parse_bearer_token("secret-token"), None);
  }

  #[test]
  fn parse_bearer_rejects_empty_token() {
    assert_eq!(parse_bearer_token("Bearer "), None);
  }

  #[test]
  fn constant_time_eq_matches_equal_strings() {
    assert!(constant_time_eq(b"abc", b"abc"));
  }

  #[test]
  fn constant_time_eq_rejects_different_lengths() {
    assert!(!constant_time_eq(b"abc", b"abcd"));
  }
}
