//! OS keyring credential storage (desktop only).
//!
//! All entries live under the service name `"noter"`:
//! - user `<email>`        → JSON `{"email","base_url","token"}` (sync session)
//! - user `sync-last-user` → the email of the stored sync session. Not a
//!   secret: a plain pointer so startup can find the session entry without
//!   enumerating the store.
//! - user `ai-api-key`     → the AI provider API key.
//!
//! The keyring is best-effort: any failure (missing Secret Service on a
//! headless Linux box, locked keychain, ...) degrades to credentials kept
//! in memory only, with a note on stderr. Keyring error variants never
//! embed the stored secret, so printing them is safe; secret values are
//! never formatted into logs.

use serde::{Deserialize, Serialize};

/// Keyring service name shared by every noter entry.
const SERVICE: &str = "noter";
/// Pointer entry (user name) holding the email of the stored sync session.
const SYNC_POINTER: &str = "sync-last-user";
/// Entry (user name) holding the AI provider API key.
const AI_KEY_USER: &str = "ai-api-key";

/// One stored sync session: which server and which bearer token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SyncCreds {
    pub email: String,
    pub base_url: String,
    pub token: String,
}

/// Note a keyring failure without leaking anything sensitive.
fn note(op: &str, e: &keyring::Error) {
    eprintln!("noter: keyring {op} unavailable, keeping credentials in memory ({e})");
}

fn entry(user: &str) -> Option<keyring::Entry> {
    keyring::Entry::new(SERVICE, user)
        .map_err(|e| note("entry open", &e))
        .ok()
}

fn set(user: &str, value: &str) -> bool {
    let Some(e) = entry(user) else { return false };
    e.set_password(value).map_err(|e| note("write", &e)).is_ok()
}

fn get(user: &str) -> Option<String> {
    let e = entry(user)?;
    match e.get_password() {
        Ok(v) => Some(v),
        // Absent entry is a normal "nothing stored" answer, not an error.
        Err(keyring::Error::NoEntry) => None,
        Err(e) => {
            note("read", &e);
            None
        }
    }
}

fn del(user: &str) {
    let Some(e) = entry(user) else { return };
    match e.delete_credential() {
        Ok(()) => {}
        Err(keyring::Error::NoEntry) => {}
        Err(e) => note("delete", &e),
    }
}

/// Persist the sync session (email + base URL + token). Returns false when
/// the keyring is unavailable (caller keeps the session in memory only).
pub(crate) fn save_sync(creds: &SyncCreds) -> bool {
    let Ok(json) = serde_json::to_string(creds) else { return false };
    let saved = set(&creds.email, &json);
    let pointed = set(SYNC_POINTER, &creds.email);
    saved && pointed
}

/// Load the stored sync session, if the keyring holds one.
pub(crate) fn load_sync() -> Option<SyncCreds> {
    let email = get(SYNC_POINTER)?;
    let json = get(&email)?;
    serde_json::from_str(&json).ok()
}

/// Remove the stored sync session (token entry + pointer). Best-effort.
pub(crate) fn clear_sync() {
    if let Some(email) = get(SYNC_POINTER) {
        del(&email);
    }
    del(SYNC_POINTER);
}

/// Persist the AI API key. Returns false when the keyring is unavailable.
pub(crate) fn save_ai_key(key: &str) -> bool {
    set(AI_KEY_USER, key)
}

/// Load the stored AI API key, if the keyring holds one.
pub(crate) fn load_ai_key() -> Option<String> {
    get(AI_KEY_USER)
}

/// Remove the stored AI API key. Best-effort.
// Not wired to a UI affordance yet (no "remove key" button this milestone);
// kept for symmetry with the sync-session API.
#[allow(dead_code)]
pub(crate) fn clear_ai_key() {
    del(AI_KEY_USER);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stored payload round-trips through serde (pure, no store).
    #[test]
    fn sync_creds_payload_roundtrip() {
        let creds = SyncCreds {
            email: String::from("user@example.com"),
            base_url: String::from("http://127.0.0.1:18080"),
            token: String::from("tok-1"),
        };
        let json = serde_json::to_string(&creds).unwrap();
        let back: SyncCreds = serde_json::from_str(&json).unwrap();
        assert_eq!(back, creds);
    }

    /// Round-trip against the real OS store. Opt-in only (it touches the
    /// user's actual credential store): run with NOTER_KEYRING_SMOKE=1.
    #[test]
    fn real_store_smoke() {
        if std::env::var("NOTER_KEYRING_SMOKE").as_deref() != Ok("1") {
            return;
        }
        let creds = SyncCreds {
            email: String::from("smoke@example.com"),
            base_url: String::from("http://127.0.0.1:18080"),
            token: String::from("smoke-token"),
        };
        assert!(save_sync(&creds));
        assert_eq!(load_sync().as_ref(), Some(&creds));
        clear_sync();
        assert_eq!(load_sync(), None);
        assert!(save_ai_key("sk-smoke"));
        assert_eq!(load_ai_key().as_deref(), Some("sk-smoke"));
        clear_ai_key();
        assert_eq!(load_ai_key(), None);
    }
}
