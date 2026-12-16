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

/// One unlocked key.
struct Entry {
    /// The encrypted key text the key was decrypted from (not secret).
    source: String,
    key: Arc<PrivateKey>,
}

/// Unlocked keys by secret owner (identity, or connection with its own
/// login). `None` until the first key is stored and after [`clear`].
static CACHE: Mutex<Option<HashMap<Uuid, Entry>>> = Mutex::new(None);

/// Locks the cache. A poisoned lock is used as is: the map stays valid when a
/// thread panics, and giving up here would keep keys in memory for good.
fn cache() -> MutexGuard<'static, Option<HashMap<Uuid, Entry>>> {
    CACHE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The cached key of secret owner `id`, if it was unlocked from exactly
/// `source` (the encrypted key text). A hit is only returned after the Windows
/// Hello gate, which may show a prompt and block: call it off the async
/// workers (`spawn_blocking`).
pub(super) fn get(id: Uuid, source: &str) -> Result<Option<Arc<PrivateKey>>, crate::hello::Denied> {
    let hit = cache()
        .as_ref()
        .and_then(|m| m.get(&id))
        .filter(|e| e.source == source)
        .map(|e| e.key.clone());
    // The lock is released here: the gate may wait for the user.
    if hit.is_some() {
        crate::hello::check()?;
    }
    Ok(hit)
}

/// Remembers the unlocked `key` of secret owner `id` (identity or connection).
pub(super) fn put(id: Uuid, source: &str, key: Arc<PrivateKey>) {
    cache().get_or_insert_with(HashMap::new).insert(
        id,
        Entry {
            source: source.to_string(),
            key,
        },
    );
}

/// Drops the key of one secret owner (identity edited or deleted, or a login
/// while the setting is off).
pub fn forget(id: Uuid) {
    if let Some(map) = cache().as_mut() {
        map.remove(&id);
    }
}

/// Drops every cached key (setting turned off, profile switch). A running
/// login that already holds a key keeps its own reference until it is done.
pub fn clear() {
    *cache() = None;
}

/// Call when `Settings::remember_unlocked_keys` changes: turning it off
/// drops every cached key at once.
pub fn apply_setting(enabled: bool) {
    if !enabled {
        clear();
    }
}

/// Whether `id` has a cached key, without going through the Hello gate.
#[cfg(test)]
pub(super) fn contains(id: Uuid) -> bool {
    cache().as_ref().is_some_and(|m| m.contains_key(&id))
}
