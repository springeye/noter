//! Accounts: registration (argon2), login (JWT HS256), current user.
//!
//! The JWT secret comes from `NOTER_JWT_SECRET` (dev default in `run`);
//! tokens carry `sub` = user id and a short-lived `exp`.
//! Wire contract: see README "API Overview" (register 201 `{id,email}`,
//! errors `{error}`, login `{token}`, me `{id,email}`).

#![forbid(unsafe_code)]

use axum::{
    Json,
    extract::{FromRequestParts, State},
    http::{StatusCode, header::AUTHORIZATION, request::Parts},
};
use argon2::{
    Argon2, PasswordHash, PasswordHasher, PasswordVerifier,
    password_hash::{SaltString, rand_core::OsRng},
};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::{ApiError, SharedState, server_error};

#[derive(Deserialize)]
pub struct Credentials {
    pub email: String,
    pub password: String,
}

#[derive(Serialize)]
pub struct UserOut {
    id: i64,
    email: String,
}

#[derive(Serialize, Deserialize)]
struct Claims {
    sub: String,
    exp: u64,
}

/// Authenticated user extracted from the `Authorization: Bearer <jwt>` header.
/// Attached to every protected handler; missing/invalid tokens are 401.
pub struct AuthUser {
    pub user_id: i64,
}

impl FromRequestParts<SharedState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &SharedState,
    ) -> Result<Self, Self::Rejection> {
        let reject = |msg: &'static str| {
            (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({ "error": msg })),
            )
        };
        let header = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .ok_or(reject("missing Authorization header"))?;
        let token = header
            .strip_prefix("Bearer ")
            .ok_or(reject("expected Bearer token"))?;

        let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::HS256);
        validation.validate_exp = true;
        let data = jsonwebtoken::DecodingKey::from_secret(state.jwt_secret.as_bytes());
        let claims = jsonwebtoken::decode::<Claims>(token, &data, &validation)
            .map_err(|_| reject("invalid or expired token"))?;
        let user_id = claims
            .claims
            .sub
            .parse()
            .map_err(|_| reject("invalid token subject"))?;
        Ok(AuthUser { user_id })
    }
}

pub(crate) fn issue_token(state: &SharedState, user_id: i64) -> Result<String, ApiError> {
    let exp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() + 7 * 24 * 3600)
        .unwrap_or(0);
    let claims = Claims {
        sub: user_id.to_string(),
        exp,
    };
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(state.jwt_secret.as_bytes()),
    )
    .map_err(server_error)
}

fn bad_request(msg: &str) -> ApiError {
    (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": msg })))
}

/// Rough email check: exactly one `@`, non-empty local part, domain with a dot
/// and no spaces. Full RFC validation is out of scope for iteration 2.
fn valid_email(email: &str) -> bool {
    let parts: Vec<&str> = email.split('@').collect();
    if parts.len() != 2 || parts[0].is_empty() {
        return false;
    }
    let domain = parts[1];
    !domain.is_empty() && domain.contains('.') && !email.contains(' ')
}

pub async fn register(
    State(state): State<SharedState>,
    Json(req): Json<Credentials>,
) -> Result<(axum::http::StatusCode, Json<UserOut>), ApiError> {
    let email = req.email.trim().to_lowercase();
    if !valid_email(&email) {
        return Err(bad_request("invalid email"));
    }
    if req.password.len() < 8 {
        return Err(bad_request("password must be at least 8 characters"));
    }

    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(req.password.as_bytes(), &salt)
        .map_err(server_error)?
        .to_string();

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let row = sqlx::query(
        "INSERT INTO users (email, password_hash, created_at) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(&email)
    .bind(&hash)
    .bind(now)
    .fetch_one(&state.pool)
    .await;

    let id = match row {
        Ok(r) => r.get::<i64, _>("id"),
        Err(e) if e.as_database_error().map(|d| d.is_unique_violation()).unwrap_or(false) => {
            return Err((
                StatusCode::CONFLICT,
                Json(serde_json::json!({ "error": "email already registered" })),
            ));
        }
        Err(e) => return Err(server_error(e)),
    };
    Ok((StatusCode::CREATED, Json(UserOut { id, email })))
}

pub async fn login(
    State(state): State<SharedState>,
    Json(req): Json<Credentials>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let email = req.email.trim().to_lowercase();
    let found = find_password_hash(&state, &email).await.map_err(server_error)?;

    let token = match found {
        Some((id, stored)) => {
            // Empty password_hash marks an OAuth-only account: there is no
            // local password to verify, so fail with an explicit message
            // instead of a generic 401.
            if stored.is_empty() {
                return Err((
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({
                        "error": "this account signs in with GitHub OAuth; password login is not available"
                    })),
                ));
            }
            let parsed = PasswordHash::new(&stored).map_err(server_error)?;
            let ok = Argon2::default()
                .verify_password(req.password.as_bytes(), &parsed)
                .is_ok();
            if !ok {
                return Err(unauthorized());
            }
            issue_token(&state, id)?
        }
        // Same error for unknown email: do not leak account existence. The
        // argon2 hash parse keeps timing roughly comparable.
        None => {
            let _ = PasswordHash::new(
                "$argon2id$v=19$m=19456,t=2,p=1$c29tZXNhbHRzb21lc2Fsd$56o9Y6S9XTleXTMpz5pfVZtdW5vSTLV3HscbnG+fdpU",
            );
            return Err(unauthorized());
        }
    };
    Ok(Json(serde_json::json!({ "token": token })))
}

fn unauthorized() -> ApiError {
    (
        StatusCode::UNAUTHORIZED,
        Json(serde_json::json!({ "error": "invalid email or password" })),
    )
}

async fn find_password_hash(
    state: &SharedState,
    email: &str,
) -> sqlx::Result<Option<(i64, String)>> {
    let row = sqlx::query("SELECT id, password_hash FROM users WHERE email = $1")
        .bind(email)
        .fetch_optional(&state.pool)
        .await?;
    Ok(row.map(|r| (r.get::<i64, _>("id"), r.get::<String, _>("password_hash"))))
}

pub async fn me(
    State(state): State<SharedState>,
    user: AuthUser,
) -> Result<Json<UserOut>, ApiError> {
    let row = sqlx::query("SELECT id, email FROM users WHERE id = $1")
        .bind(user.user_id)
        .fetch_optional(&state.pool)
        .await
        .map_err(server_error)?
        .ok_or_else(|| {
            (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({ "error": "user no longer exists" })),
            )
        })?;

    Ok(Json(UserOut {
        id: row.get("id"),
        email: row.get("email"),
    }))
}
