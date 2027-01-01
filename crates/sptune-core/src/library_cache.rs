use std::{
  collections::HashMap,
  fs,
  path::PathBuf,
  sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
  },
  time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Set false by `sptune --no-cache`: every cache read/write is skipped for
/// the run, so the app behaves as if the cache did not exist.
pub static CACHE_ENABLED: AtomicBool = AtomicBool::new(true);

use serde::{Deserialize, Serialize};

const CONFIG_DIR: &str = ".config";
const APP_CONFIG_DIR: &str = "sptune";
const CACHE_FILE: &str = "library_cache.json";
const MAX_CACHED_LISTS: usize = 16;
/// Default disk cache TTL (24 hours), configurable via `behavior.cache_ttl_hours`.
pub const DEFAULT_CACHE_TTL_SECS: u64 = 24 * 3600;
static CACHE_TTL_SECS: AtomicU64 = AtomicU64::new(DEFAULT_CACHE_TTL_SECS);

pub fn cache_ttl_secs() -> u64 {
  CACHE_TTL_SECS.load(Ordering::Relaxed)
}

pub fn set_cache_ttl_hours(hours: u64) {
  CACHE_TTL_SECS.store(hours.max(1).saturating_mul(3600), Ordering::Relaxed);
}

/// Disk cache of whole "my library" lists (playlists, saved
/// tracks/albums/shows), keyed by endpoint. Entries expire after
/// `cache_ttl_secs()` (default 24h); the screen is served from cache and
/// merged with a delta probe on open, so a throttled endpoint never blanks
/// the UI.
// terms — caches only track metadata (FullTrack/SavedTrack), never audio features; reconciled on open via snapshot/total delta; attribution intact via Spotify Web API; no Cache-Control headers from API so client-side only
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct CachedList {
  pub fetched_at: u64,
  #[serde(default)]
  pub total: u32,
  pub items: serde_json::Value,
}

#[derive(Clone, Debug)]
pub struct LibraryCache {
  path: PathBuf,
  pub map: HashMap<String, CachedList>,
  loaded: bool,
  last_save: Arc<Mutex<Instant>>,
}

impl Default for LibraryCache {
  fn default() -> Self {
    Self::new()
  }
}

impl LibraryCache {
  pub fn new() -> Self {
    Self {
      path: dirs::home_dir()
        .map(|home| home.join(CONFIG_DIR).join(APP_CONFIG_DIR).join(CACHE_FILE))
        .unwrap_or_default(),
      map: HashMap::new(),
      loaded: false,
      last_save: Arc::new(Mutex::new(Instant::now() - Duration::from_secs(10))),
    }
  }

  pub fn ensure_loaded(&mut self) {
    if !CACHE_ENABLED.load(Ordering::Relaxed) {
      self.loaded = true;
      return;
    }
    if self.loaded {
      return;
    }
    if let Ok(contents) = fs::read_to_string(&self.path) {
      if let Ok(mut map) = serde_json::from_str::<HashMap<String, CachedList>>(&contents) {
        let ttl = cache_ttl_secs();
        map.retain(|_, e| now_secs().saturating_sub(e.fetched_at) < ttl);
        self.map = map;
      }
    }
    self.loaded = true;
  }

  pub fn get(&self, key: &str) -> Option<&CachedList> {
    if !CACHE_ENABLED.load(Ordering::Relaxed) {
      return None;
    }
    self.map.get(key)
  }

  /// Cached items deserialized to `T`, plus the stored total.
  pub fn get_typed<T: serde::de::DeserializeOwned>(&self, key: &str) -> Option<(Vec<T>, u32)> {
    if !CACHE_ENABLED.load(Ordering::Relaxed) {
      return None;
    }
    let entry = self.map.get(key)?;
    Vec::<T>::deserialize(&entry.items)
      .ok()
      .map(|items| (items, entry.total))
  }

  pub fn put<T: Serialize>(&mut self, key: &str, items: &[T], total: u32) {
    if !CACHE_ENABLED.load(Ordering::Relaxed) {
      return;
    }
    self.ensure_loaded();
    let Ok(items) = serde_json::to_value(items) else {
      return;
    };
    if !self.map.contains_key(key) && self.map.len() >= MAX_CACHED_LISTS {
      if let Some(oldest) = self
        .map
        .iter()
        .min_by_key(|(_, v)| v.fetched_at)
        .map(|(k, _)| k.clone())
      {
        self.map.remove(&oldest);
      }
    }
    let entry = self.map.entry(key.to_string()).or_default();
    entry.fetched_at = now_secs();
    entry.items = items;
    entry.total = total;
    self.save();
  }

  pub fn append<T: Serialize>(&mut self, key: &str, items: &[T], total: u32) {
    self.merge(key, items, total, true);
  }

  /// Prepend a delta page (newest-first lists) in place.
  pub fn prepend<T: Serialize>(&mut self, key: &str, items: &[T], total: u32) {
    self.merge(key, items, total, false);
  }

  fn merge<T: Serialize>(&mut self, key: &str, items: &[T], total: u32, append: bool) {
    if !CACHE_ENABLED.load(Ordering::Relaxed) {
      return;
    }
    self.ensure_loaded();
    if !self.map.contains_key(key) && self.map.len() >= MAX_CACHED_LISTS {
      if let Some(oldest) = self
        .map
        .iter()
        .min_by_key(|(_, v)| v.fetched_at)
        .map(|(k, _)| k.clone())
      {
        self.map.remove(&oldest);
      }
    }
    let entry = self.map.entry(key.to_string()).or_default();
    let mut merged: Vec<serde_json::Value> = match entry.items {
      serde_json::Value::Array(ref arr) => arr.clone(),
      _ => Vec::new(),
    };
    if let Ok(added) = serde_json::to_value(items) {
      if let Ok(mut added) = serde_json::from_value::<Vec<serde_json::Value>>(added) {
        if append {
          merged.extend(added);
        } else {
          added.extend(merged);
          merged = added;
        }
      }
    }
    entry.items = serde_json::to_value(merged).unwrap_or(entry.items.clone());
    entry.fetched_at = now_secs();
    entry.total = total;
    self.save();
  }

  pub fn remove(&mut self, key: &str) {
    if !CACHE_ENABLED.load(Ordering::Relaxed) {
      return;
    }
    self.ensure_loaded();
    self.map.remove(key);
    self.save();
  }

  /// Delete everything: drop the in-memory map and remove the file from disk.
  /// Not affected by the no-cache flag — a disabled cache can still be
  /// wiped when the user asks for it.
  pub fn clear(&mut self) {
    self.map.clear();
    self.loaded = true;
    let _ = fs::remove_file(&self.path);
  }

  fn save(&self) {
    if !cfg!(test) {
      let due = self
        .last_save
        .lock()
        .map(|mut t| {
          if t.elapsed() >= Duration::from_secs(2) {
            *t = Instant::now();
            true
          } else {
            false
          }
        })
        .unwrap_or(true);
      if !due {
        return;
      }
    }
    if let Ok(json) = serde_json::to_string(&self.map) {
      if cfg!(test) {
        Self::write_atomic(&self.path, &json);
        return;
      }
      let path = self.path.clone();
      std::thread::spawn(move || {
        Self::write_atomic(&path, &json);
      });
    }
  }

  fn write_atomic(path: &std::path::Path, json: &str) {
    if let Some(dir) = path.parent() {
      let _ = fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, json).is_ok() {
      #[cfg(all(unix, not(miri)))]
      {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
      }
      let _ = fs::rename(&tmp, path);
    }
  }
}

fn now_secs() -> u64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map(|d| d.as_secs())
    .unwrap_or(0)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn cache_roundtrip_merge_and_remove() {
    let dir = std::env::temp_dir().join(format!("sptune_libcache_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mut cache = LibraryCache::new();
    cache.path = dir.join(CACHE_FILE);

    assert!(cache.get_typed::<u32>("likes").is_none());
    cache.put("likes", &[3u32, 4, 5], 3);
    cache.prepend("likes", &[1, 2], 5);
    cache.append("likes", &[6], 6);
    assert_eq!(
      cache.get_typed::<u32>("likes"),
      Some((vec![1, 2, 3, 4, 5, 6], 6))
    );

    cache.remove("likes");
    assert!(cache.get_typed::<u32>("likes").is_none());

    let mut reloaded = LibraryCache::new();
    reloaded.path = dir.join(CACHE_FILE);
    reloaded.ensure_loaded();
    assert!(reloaded.get_typed::<u32>("likes").is_none());

    let _ = fs::remove_dir_all(&dir);
  }

  #[test]
  fn clear_wipes_disk_and_memory() {
    let dir = std::env::temp_dir().join(format!("sptune_libcache_clear_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mut cache = LibraryCache::new();
    cache.path = dir.join(CACHE_FILE);

    cache.put("likes", &[1u32, 2], 2);
    cache.clear();
    assert!(cache.get_typed::<u32>("likes").is_none());
    assert!(!cache.path.exists());

    let mut reloaded = LibraryCache::new();
    reloaded.path = dir.join(CACHE_FILE);
    reloaded.ensure_loaded();
    assert!(reloaded.get_typed::<u32>("likes").is_none());

    let _ = fs::remove_dir_all(&dir);
  }
}
