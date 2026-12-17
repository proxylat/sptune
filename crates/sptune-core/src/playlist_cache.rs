use std::{
  collections::HashMap,
  fs,
  path::PathBuf,
  sync::Mutex,
  time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::library_cache::CACHE_ENABLED;
use rspotify::model::{Id, PlaylistItem};
use serde::{Deserialize, Serialize};

use std::sync::atomic::Ordering;

const CONFIG_DIR: &str = ".config";
const APP_CONFIG_DIR: &str = "sptune";
const PLAYLISTS_DIR: &str = "playlists_v3";
const MAX_CACHED_PLAYLISTS: usize = 30;
/// Entries older than this are evicted on load (ToS: no indefinite storage).
const CACHE_TTL_SECS: u64 = 7 * 86400;

/// Strip unused Spotify metadata fields (URLs, markets, redundant album
/// artists, extra cover thumbnails) from a cached item to cut disk & heap size.
fn slim_playlist_item(item: &mut PlaylistItem) {
  item.added_by = None;
  if let Some(rspotify::model::PlayableItem::Track(t)) = &mut item.item {
    t.external_urls.clear();
    t.external_ids.clear();
    t.href = None;
    t.preview_url = None;
    t.restrictions = None;
    for a in &mut t.artists {
      a.external_urls.clear();
      a.href = None;
    }
    t.album.artists.clear();
    t.album.external_urls.clear();
    t.album.href = None;
    if t.album.images.len() > 1 {
      if let Some(best) = t
        .album
        .images
        .iter()
        .max_by_key(|i| i.width.unwrap_or(0))
        .cloned()
      {
        t.album.images = vec![best];
      }
    }
  }
}

#[cfg(all(target_env = "gnu", not(miri)))]
fn trim_heap() {
  extern "C" {
    fn malloc_trim(pad: usize) -> i32;
  }
  // SAFETY: `malloc_trim(0)` is a thread-safe glibc extension with no pointer arguments;
  // it releases free heap arenas back to the OS.
  unsafe {
    malloc_trim(0);
  }
}

#[cfg(not(all(target_env = "gnu", not(miri))))]
fn trim_heap() {}

/// Stable identity of a playlist item (track or episode uri).
pub fn playlist_item_uri(item: &PlaylistItem) -> Option<String> {
  match &item.item {
    Some(rspotify::model::PlayableItem::Track(t)) => t.id.as_ref().map(|id| id.uri()),
    Some(rspotify::model::PlayableItem::Episode(e)) => Some(e.id.uri()),
    _ => None,
  }
}

/// Cached track list of a playlist, keyed by playlist id. Entries live 7
/// days; the screen is served from cache and merged with a delta probe
// terms — only PlaylistItem/FullTrack metadata, no audio features; reconciled via snapshot_id tail probe (backend.rs:1787); SAVED_CHECK_TTL 300s (backend.rs:643) for ❤️
/// (tail fetch) on open, so a changed playlist picks up new tracks only.
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct CachedPlaylist {
  pub snapshot: String,
  pub fetched_at: u64,
  #[serde(default)]
  pub items: Vec<PlaylistItem>,
  #[serde(default)]
  pub total: u32,
}

#[derive(Clone, Debug)]
pub struct PlaylistCache {
  path: PathBuf,
  pub map: HashMap<String, CachedPlaylist>,
  loaded: bool,
  // Coalesce disk writes: a 585-track fill calls update() per page, so at
  // most one write spawns per window; stragglers are covered by the next
  // spawn and, at worst, healed by the once-per-launch probe.
  last_save: std::sync::Arc<Mutex<Instant>>,
}

impl Default for PlaylistCache {
  fn default() -> Self {
    Self::new()
  }
}

impl PlaylistCache {
  pub fn new() -> Self {
    Self {
      path: dirs::home_dir()
        .map(|home| {
          home
            .join(CONFIG_DIR)
            .join(APP_CONFIG_DIR)
            .join(PLAYLISTS_DIR)
        })
        .unwrap_or_default(),
      map: HashMap::new(),
      loaded: true,
      last_save: std::sync::Arc::new(Mutex::new(
        Instant::now()
          .checked_sub(Duration::from_secs(10))
          .unwrap_or_else(Instant::now),
      )),
    }
  }

  /// Redirect the backing file (used by tests; the field is private).
  pub fn set_path(&mut self, path: std::path::PathBuf) {
    self.path = path;
    self.loaded = true;
  }

  fn playlist_dir(&self) -> PathBuf {
    if self.path.extension().is_some() {
      self
        .path
        .parent()
        .map(|p| p.join(PLAYLISTS_DIR))
        .unwrap_or_else(|| PathBuf::from(PLAYLISTS_DIR))
    } else if self.path.as_os_str().is_empty() {
      PathBuf::from(PLAYLISTS_DIR)
    } else {
      self.path.clone()
    }
  }

  fn norm_key(playlist_id: &str) -> &str {
    playlist_id
      .strip_prefix("spotify:playlist:")
      .unwrap_or(playlist_id)
  }

  fn playlist_file(&self, playlist_id: &str) -> PathBuf {
    let key = Self::norm_key(playlist_id);
    let safe: String = key
      .chars()
      .map(|c| {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
          c
        } else {
          '_'
        }
      })
      .collect();
    self.playlist_dir().join(format!("{safe}.json"))
  }

  pub fn ensure_loaded(&mut self) {
    self.loaded = true;
  }

  /// Lazily load a single playlist's cache file into memory on open.
  pub fn ensure_playlist_loaded(&mut self, playlist_id: &str) {
    if !CACHE_ENABLED.load(Ordering::Relaxed) {
      return;
    }
    self.ensure_loaded();
    let key = Self::norm_key(playlist_id);
    if self.map.contains_key(key) {
      return;
    }
    let file = self.playlist_file(key);
    if let Ok(contents) = fs::read_to_string(&file) {
      if let Ok(mut entry) = serde_json::from_str::<CachedPlaylist>(&contents) {
        if now_secs().saturating_sub(entry.fetched_at) < CACHE_TTL_SECS {
          for item in &mut entry.items {
            slim_playlist_item(item);
          }
          self.map.insert(key.to_string(), entry);
        } else {
          let _ = fs::remove_file(&file);
        }
      }
      drop(contents);
      trim_heap();
    }
  }

  pub fn lookup(&self, playlist_id: &str) -> Option<&CachedPlaylist> {
    if !CACHE_ENABLED.load(Ordering::Relaxed) {
      return None;
    }
    self.map.get(Self::norm_key(playlist_id))
  }

  pub fn all_track_uris(&self) -> HashMap<String, std::collections::HashSet<String>> {
    self
      .map
      .iter()
      .map(|(id, entry)| {
        let uris = entry
          .items
          .iter()
          .filter_map(|item| match item.item.as_ref()? {
            rspotify::model::PlayableItem::Track(t) => t.id.as_ref().map(|i| i.uri()),
            rspotify::model::PlayableItem::Episode(e) => Some(e.id.uri()),
            _ => None,
          })
          .collect();
        (id.clone(), uris)
      })
      .collect()
  }

  /// Accumulate a fetched page. `append` is true for load-more/delta pages,
  /// which land on their own `offset` (truncate + extend) so a retried or
  /// double-dispatched page converges instead of duplicating.
  pub fn update(
    &mut self,
    playlist_id: &str,
    mut items: Vec<PlaylistItem>,
    total: u32,
    offset: u32,
    append: bool,
  ) {
    if !CACHE_ENABLED.load(Ordering::Relaxed) {
      return;
    }
    for item in &mut items {
      slim_playlist_item(item);
    }
    let key = Self::norm_key(playlist_id);
    self.ensure_playlist_loaded(key);
    // cap playlists in memory (LRU by fetched_at), prevents unbounded HashMap growth
    if !self.map.contains_key(key) && self.map.len() >= MAX_CACHED_PLAYLISTS {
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
    if append {
      entry.items.truncate(offset as usize);
      entry.items.extend(items);
      if total > entry.total {
        entry.total = total;
      }
    } else {
      entry.items = items;
      entry.total = total;
    }
    self.save_playlist(key);
  }

  /// Append a single item to a complete cached playlist and record the new
  /// snapshot id, persisting immediately without evicting or refetching.
  pub fn append_item(
    &mut self,
    playlist_id: &str,
    mut item: PlaylistItem,
    snapshot: String,
  ) -> bool {
    if !CACHE_ENABLED.load(Ordering::Relaxed) {
      return false;
    }
    let key = Self::norm_key(playlist_id);
    self.ensure_playlist_loaded(key);
    let Some(entry) = self.map.get_mut(key) else {
      return false;
    };
    if (entry.items.len() as u32) != entry.total {
      return false;
    }
    slim_playlist_item(&mut item);
    entry.items.push(item);
    entry.total = entry.total.saturating_add(1);
    entry.snapshot = snapshot;
    entry.fetched_at = now_secs();
    self.flush_playlist(key);
    true
  }

  /// Record the playlist's snapshot id (changes on any edit; the open-path
  /// reconcile uses it to detect stale entries without a full re-fetch).
  pub fn set_snapshot(&mut self, playlist_id: &str, snapshot: String) {
    if !CACHE_ENABLED.load(Ordering::Relaxed) {
      return;
    }
    let key = Self::norm_key(playlist_id);
    self.ensure_playlist_loaded(key);
    if let Some(entry) = self.map.get_mut(key) {
      entry.snapshot = snapshot;
      self.flush_playlist(key);
    }
  }

  pub fn remove(&mut self, playlist_id: &str) {
    if !CACHE_ENABLED.load(Ordering::Relaxed) {
      return;
    }
    self.ensure_loaded();
    let key = Self::norm_key(playlist_id);
    self.map.remove(key);
    let _ = fs::remove_file(self.playlist_file(key));
  }

  /// Drop a single item (by uri) from a cached playlist and record the new
  /// snapshot id. Used after a successful remove-from-playlist so the local
  /// view updates without a full refetch.
  pub fn remove_item(&mut self, playlist_id: &str, uri: &str, snapshot: String) {
    if !CACHE_ENABLED.load(Ordering::Relaxed) {
      return;
    }
    let key = Self::norm_key(playlist_id);
    self.ensure_playlist_loaded(key);
    if let Some(entry) = self.map.get_mut(key) {
      entry.snapshot = snapshot;
      entry.total = entry.total.saturating_sub(1);
      entry
        .items
        .retain(|item| playlist_item_uri(item).as_deref() != Some(uri));
      self.flush_playlist(key);
    }
  }

  /// A cache entry is polluted when the same track/episode appears more than
  /// once (older sessions double-appended pages). Polluted entries must not
  /// be served: the raw_index mapping (displayed row -> playlist position)
  /// breaks, so clicks play the wrong song.
  pub fn is_polluted(&self, playlist_id: &str) -> bool {
    let Some(entry) = self.lookup(playlist_id) else {
      return false;
    };
    let mut seen = std::collections::HashSet::new();
    for item in &entry.items {
      let key = playlist_item_uri(item);
      if let Some(key) = key {
        if !seen.insert(key) {
          return true;
        }
      }
    }
    false
  }

  /// Delete everything: drop the in-memory map and remove all per-playlist files.
  /// Not affected by the no-cache flag — a disabled cache can still be
  /// wiped when the user asks for it.
  pub fn clear(&mut self) {
    self.map.clear();
    self.loaded = true;
    let _ = fs::remove_file(&self.path);
    let _ = fs::remove_dir_all(self.playlist_dir());
  }

  /// Persist a playlist entry immediately, bypassing the 2s write throttle.
  /// Call when a multi-page fill completes or a snapshot changes so the final
  /// state is never dropped.
  pub fn flush_playlist(&self, playlist_id: &str) {
    if !CACHE_ENABLED.load(Ordering::Relaxed) {
      return;
    }
    let key = Self::norm_key(playlist_id);
    let Some(entry) = self.map.get(key) else {
      return;
    };
    if let Ok(json) = serde_json::to_string(entry) {
      let file = self.playlist_file(key);
      let dir = self.playlist_dir();
      if cfg!(test) {
        Self::write_atomic(&file, &json);
        Self::prune_lru(&dir);
        return;
      }
      std::thread::spawn(move || {
        Self::write_atomic(&file, &json);
        Self::prune_lru(&dir);
      });
    }
  }

  fn save_playlist(&self, playlist_id: &str) {
    let key = Self::norm_key(playlist_id);
    let Some(entry) = self.map.get(key) else {
      return;
    };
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
    if let Ok(json) = serde_json::to_string(entry) {
      let file = self.playlist_file(key);
      let dir = self.playlist_dir();
      if cfg!(test) {
        Self::write_atomic(&file, &json);
        Self::prune_lru(&dir);
        return;
      }
      std::thread::spawn(move || {
        Self::write_atomic(&file, &json);
        Self::prune_lru(&dir);
      });
    }
  }

  fn prune_lru(dir: &std::path::Path) {
    let Ok(entries) = fs::read_dir(dir) else {
      return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
      .filter_map(|e| e.ok())
      .filter(|e| e.path().extension().is_some_and(|ext| ext == "json"))
      .filter_map(|e| {
        let mtime = e.metadata().ok()?.modified().ok()?;
        Some((mtime, e.path()))
      })
      .collect();
    if files.len() <= MAX_CACHED_PLAYLISTS {
      return;
    }
    files.sort_by_key(|(t, _)| *t);
    for (_, path) in files.iter().take(files.len() - MAX_CACHED_PLAYLISTS) {
      let _ = fs::remove_file(path);
    }
  }

  /// Temp-file + rename so a kill mid-write can never leave a truncated
  /// cache behind (a partial file used to force a full refetch next launch).
  fn write_atomic(path: &std::path::Path, json: &str) {
    if let Some(dir) = path.parent() {
      let _ = fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, json).is_ok() {
      #[cfg(unix)]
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

  fn item(uri: &str) -> PlaylistItem {
    serde_json::from_value(serde_json::json!({
      "added_at": null,
      "added_by": null,
      "is_local": false,
      "item": {
        "album": {
          "album_type": "album",
          "artists": [],
          "available_markets": [],
          "external_urls": {},
          "href": null,
          "id": "album1",
          "images": [],
          "name": "Album",
          "release_date": "2020-01-01",
          "release_date_precision": "day",
          "total_tracks": 1,
          "type": "album",
          "uri": "spotify:album:album1"
        },
        "artists": [{
          "external_urls": {},
          "href": null,
          "id": "artist1",
          "name": "Artist",
          "type": "artist",
          "uri": "spotify:artist:artist1"
        }],
        "available_markets": [],
        "disc_number": 1,
        "duration_ms": 1000,
        "explicit": false,
        "external_ids": {},
        "external_urls": {},
        "href": null,
        "id": uri.rsplit(':').next().unwrap(),
        "is_local": false,
        "is_playable": true,
        "name": "Track",
        "popularity": 0,
        "preview_url": null,
        "track_number": 1,
        "type": "track",
        "uri": uri
      }
    }))
    .unwrap()
  }

  #[test]
  fn cache_roundtrip_and_accumulate() {
    let dir = std::env::temp_dir().join(format!("sptune_cache_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mut cache = PlaylistCache::new();
    cache.set_path(dir.clone());
    cache.update("p1", vec![item("spotify:track:t1")], 1, 0, false);

    cache.update("p1", vec![item("spotify:track:t2")], 2, 1, true);
    let entry = cache.lookup("p1").unwrap();
    assert_eq!(entry.items.len(), 2);

    let mut reloaded = PlaylistCache::new();
    reloaded.set_path(dir.clone());
    reloaded.ensure_playlist_loaded("p1");
    let entry = reloaded.lookup("p1").unwrap();
    assert_eq!(entry.items.len(), 2);

    assert!(cache.lookup("p2").is_none());
    let _ = fs::remove_dir_all(&dir);
  }

  #[test]
  fn is_polluted_detects_duplicate_items() {
    let mut cache = PlaylistCache::new();
    cache.map.insert(
      "p1".to_string(),
      CachedPlaylist {
        items: vec![
          item("spotify:track:t1"),
          item("spotify:track:t2"),
          item("spotify:track:t1"),
        ],
        ..Default::default()
      },
    );
    cache.map.insert(
      "p2".to_string(),
      CachedPlaylist {
        items: vec![item("spotify:track:t1"), item("spotify:track:t2")],
        ..Default::default()
      },
    );
    assert!(cache.is_polluted("p1"));
    assert!(!cache.is_polluted("p2"));
    assert!(!cache.is_polluted("missing"));
  }

  #[test]
  fn canonical_keys_and_surgical_append_remove() {
    let dir = std::env::temp_dir().join(format!(
      "sptune_pc_canon_{}_{:?}",
      std::process::id(),
      std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mut cache = PlaylistCache::new();
    cache.set_path(dir.join("playlists_v3"));

    // Store with full URI, look up with bare ID.
    cache.update(
      "spotify:playlist:abc123",
      vec![item("spotify:track:t1")],
      1,
      0,
      false,
    );
    assert_eq!(cache.lookup("abc123").unwrap().items.len(), 1);
    assert_eq!(
      cache.lookup("spotify:playlist:abc123").unwrap().items.len(),
      1
    );

    // Surgical append via bare ID updates same entry in place.
    assert!(cache.append_item("abc123", item("spotify:track:t2"), "snap2".to_string()));
    let entry = cache.lookup("spotify:playlist:abc123").unwrap();
    assert_eq!(entry.items.len(), 2);
    assert_eq!(entry.total, 2);
    assert_eq!(entry.snapshot, "snap2");

    // Surgical remove via bare ID hits the same entry.
    cache.remove_item("abc123", "spotify:track:t1", "snap3".to_string());
    let entry = cache.lookup("spotify:playlist:abc123").unwrap();
    assert_eq!(entry.items.len(), 1);
    assert_eq!(entry.total, 1);
    assert_eq!(entry.snapshot, "snap3");

    let _ = fs::remove_dir_all(&dir);
  }
}
