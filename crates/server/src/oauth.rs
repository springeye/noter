//! GitHub OAuth login (standard web application flow, hand-rolled on reqwest).
//!
//! Flow (fragment-redirect variant; the frontend extracts `token` from the
//! URL fragment and stores it like a login token):
//!
//! 1. `GET /api/auth/github` -> 302 to GitHub's authorize URL.
//!    If `NOTER_GITHUB_CLIENT_ID` / `NOTER_GITHUB_SECRET` /
//!    `NOTER_GITHUB_REDIRECT_URL` are not all set: `501 {error: "github
//!    oauth not configured"}`.
//! 2. GitHub redirects the user to `NOTER_GITHUB_REDIRECT_URL?code=...`;
//!    the frontend then navigates to `GET /api/auth/github/callback?code=...`.
//! 3. Callback exchanges `code` for an access token, fetches the GitHub
//!    profile, resolves an email (profile email -> noreply fallback ->
//!    primary email via /user/emails), upserts the local user
//!    (`password_hash = ''` marks an OAuth-only account), and issues this
//!    system's usual JWT, then `302` to `<redirect_url>#token=<jwt>`.
//!
//! Merge policy: an existing password account with the same email keeps its
//! password; the OAuth login simply signs into that account. Password login
//! against an OAuth-only account (`password_hash = ''`) returns an explicit
//! 400 error instead of a generic 401.

#![forbid(unsafe_code)]

use axum::{
    Json,
    extract::{Query, State},
    http::{StatusCode, header::LOCATION},
    response::IntoResponse,
};
use serde::Deserialize;
use sqlx::Row;

use crate::{ApiError, SharedState, server_error};

/// GitHub authorize endpoint (path appended to `state.github_web_base`).
const AUTHORIZE_PATH: &str = "/login/oauth/authorize";
/// GitHub access-token endpoint.
const TOKEN_PATH: &str = "/login/oauth/access_token";
/// Marker stored in `users.password_hash` for accounts that have no local
/// password (OAuth-only).
pub const OAUTH_PASSWORD_MARKER: &str = "";

#[derive(Deserialize)]
pub struct CallbackParams {
    pub code: String,
}

/// Build the 302 response to GitHub's authorize page.
fn authorize_url(state: &SharedState) -> String {
    format!(
        "{}{}?client_id={}&redirect_uri={}&scope=read:user%20user:email",
        state.github_web_base,
        AUTHORIZE_PATH,
        urlencode(&state.github_client_id.clone().unwrap_or_default()),
        urlencode(state.github_redirect_url.as_deref().unwrap_or_default()),
    )
}

/// Minimal percent-encoding for query parameter values.
fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// `GET /api/auth/github`: redirect the browser to GitHub, or 501 when the
/// OAuth environment is not configured.
pub async fn github_start(State(state): State<SharedState>) -> Result<impl IntoResponse, ApiError> {
    if !github_configured(&state) {
        return Err(not_configured());
    }
    let url = authorize_url(&state);
    Ok((
        StatusCode::FOUND,
        [(LOCATION, url)],
    ))
}

fn github_configured(state: &SharedState) -> bool {
    state.github_client_id.is_some()
        && state.github_client_secret.is_some()
        && state.github_redirect_url.is_some()
}

fn not_configured() -> ApiError {
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(serde_json::json!({ "error": "github oauth not configured" })),
    )
}

fn bad_request(msg: &str) -> ApiError {
    (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({ "error": msg })),
    )
}

#[derive(Deserialize, serde::Serialize)]
struct TokenResponse {
    access_token: String,
}

#[derive(Deserialize, Default)]
struct GithubUser {
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    login: Option<String>,
    #[serde(default)]
    email: Option<String>,
}

#[derive(Deserialize)]
struct GithubEmail {
    email: String,
    #[serde(default)]
    primary: bool,
}

/// `GET /api/auth/github/callback?code=...`: finish the OAuth flow and
/// redirect to `<redirect_url>#token=<jwt>`.
pub async fn github_callback(
    State(state): State<SharedState>,
    Query(params): Query<CallbackParams>,
) -> Result<impl IntoResponse, ApiError> {
    let (client_id, client_secret, redirect_url) = match (
        state.github_client_id.clone(),
        state.github_client_secret.clone(),
        state.github_redirect_url.clone(),
    ) {
        (Some(a), Some(b), Some(c)) => (a, b, c),
        _ => return Err(not_configured()),
    };

    // Step 1: exchange the authorization code for an access token.
    let token: TokenResponse = state
        .http_client
        .post(format!("{}{}", state.github_web_base, TOKEN_PATH))
        .header("Accept", "application/json")
        .form(&[
            ("client_id", client_id.as_str()),
            ("client_secret", client_secret.as_str()),
            ("code", params.code.as_str()),
            ("redirect_uri", redirect_url.as_str()),
        ])
        .send()
        .await
        .map_err(server_error)?
        .error_for_status()
        .map_err(server_error)?
        .json()
        .await
        .map_err(server_error)?;

    // Step 2: fetch the GitHub profile.
    let user: GithubUser = state
        .http_client
        .get(format!("{}/user", state.github_api_base))
        .bearer_auth(&token.access_token)
        .send()
        .await
        .map_err(server_error)?
        .error_for_status()
        .map_err(server_error)?
        .json()
        .await
        .map_err(server_error)?;

    // Step 3: resolve an email. Order: profile email -> noreply address ->
    // first primary email from /user/emails.
    let email = match user.email.filter(|e| !e.is_empty()) {
        Some(e) => e,
        None => match (&user.id, &user.login) {
            (Some(id), Some(login)) => format!("{id}+{login}@users.noreply.github.com"),
            _ => {
                let emails: Vec<GithubEmail> = state
                    .http_client
                    .get(format!("{}/user/emails", state.github_api_base))
                    .bearer_auth(&token.access_token)
                    .send()
                    .await
                    .map_err(server_error)?
                    .error_for_status()
                    .map_err(server_error)?
                    .json()
                    .await
                    .map_err(server_error)?;
                emails
                    .into_iter()
                    .find(|e| e.primary)
                    .map(|e| e.email)
                    .ok_or_else(|| bad_request("github account has no usable email"))?
            }
        },
    };
    let email = email.trim().to_lowercase();

    // Step 4: upsert the local user. Existing accounts keep their password
    // (merge); new accounts get the empty password_hash OAuth marker.
    let id: i64 = sqlx::query(
        "INSERT INTO users (email, password_hash, created_at) VALUES ($1, $2, $3) \
         ON CONFLICT (email) DO UPDATE SET email = EXCLUDED.email RETURNING id",
    )
    .bind(&email)
    .bind(OAUTH_PASSWORD_MARKER)
    .bind(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0),
    )
    .fetch_one(&state.pool)
    .await
    .map_err(server_error)?
    .get("id");

    // Step 5: issue our own JWT and hand it back via the URL fragment.
    let jwt = crate::auth::issue_token(&state, id)?;
    Ok((
        StatusCode::FOUND,
        [(LOCATION, format!("{redirect_url}#token={jwt}"))],
    ))
}
