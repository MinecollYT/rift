//! Opt-in in-memory cache of unlocked (decrypted) private keys
//! (`Settings::remember_unlocked_keys`, default off).
//!
//! Trade-off: later connects skip the passphrase prompt and the bcrypt KDF
//! (137-580 ms), but the unlocked key stays in Rift's memory until Rift
//! exits, where a memory dump could expose it. Never written to disk or
//! logged; `PrivateKey` zeroizes its secret on drop.
//!
//! Only keys that needed a passphrase are cached. An entry is bound to the
//! exact (encrypted) key text it came from, so an edited key file is never
//! served stale. Callers must still `forget` an identity when it is edited or
//! deleted and `clear` when the setting is turned off or the profile changes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use russh::keys::ssh_key::PrivateKey;
use uuid::Uuid;

struct Entry {
    /// The encrypted key text the key was decrypted from (not secret).
    source: String,
    key: Arc<PrivateKey>,
}

static CACHE: Mutex<Option<HashMap<Uuid, Entry>>> = Mutex::new(None);

fn cache() -> MutexGuard<'static, Option<HashMap<Uuid, Entry>>> {
    CACHE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The cached key of identity `id`, if it was unlocked from `source`.
pub(super) fn get(id: Uuid, source: &str) -> Option<Arc<PrivateKey>> {
    cache()
        .as_ref()?
        .get(&id)
        .filter(|e| e.source == source)
        .map(|e| e.key.clone())
}

/// Remembers the unlocked `key` of identity `id`.
pub(super) fn put(id: Uuid, source: &str, key: Arc<PrivateKey>) {
    cache().get_or_insert_with(HashMap::new).insert(
        id,
        Entry {
            source: source.to_string(),
            key,
        },
    );
}

/// Drops the key of one identity (edited or deleted).
#[allow(dead_code, reason = "wired up by the identity editor redesign")]
pub fn forget(id: Uuid) {
    if let Some(map) = cache().as_mut() {
        map.remove(&id);
    }
}

/// Drops every cached key (setting turned off, profile switch).
#[allow(
    dead_code,
    reason = "wired up with the settings row and profile switch"
)]
pub fn clear() {
    *cache() = None;
}

/// Call when `Settings::remember_unlocked_keys` changes: turning it off
/// drops every cached key at once.
#[allow(dead_code, reason = "wired up with the settings row")]
pub fn apply_setting(enabled: bool) {
    if !enabled {
        clear();
    }
}

#[cfg(test)]
pub(super) fn contains(id: Uuid) -> bool {
    cache().as_ref().is_some_and(|m| m.contains_key(&id))
}
