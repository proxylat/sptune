//! Now-playing cover art: fetch (Spotify CDN URLs), decode, disk-cache.
//!
//! The image bytes come from URLs the Web API already returns in
//! `album.images` — no new Spotify endpoint, artwork shown unmodified.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::time::SystemTime;

use anyhow::{Context, Result};
use image::DynamicImage;

/// Maximum on-disk size for `~/.config/sptune/covers/` before oldest files are pruned.
pub const COVER_DISK_CAP_BYTES: u64 = 80 * 1024 * 1024;

/// Detected terminal image protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverProtocol {
  Kitty,
  Sixel,
  ITerm2,
  HalfBlock,
}

/// Terminal graphics capabilities detected without blocking stdin queries.
#[derive(Debug, Clone, Copy)]
pub struct CoverCaps {
  pub kitty: bool,
  pub protocol: CoverProtocol,
  pub font_size: (u16, u16),
}

impl CoverCaps {
  pub const fn halfblocks() -> Self {
    Self {
      kitty: false,
      protocol: CoverProtocol::HalfBlock,
      font_size: (10, 20),
    }
  }

  pub fn detect() -> Self {
    let term_prog = std::env::var("TERM_PROGRAM")
      .unwrap_or_default()
      .to_ascii_lowercase();
    let term = std::env::var("TERM")
      .unwrap_or_default()
      .to_ascii_lowercase();
    let kitty = std::env::var_os("KITTY_WINDOW_ID").is_some()
      || std::env::var_os("GHOSTTY_RESOURCES_DIR").is_some()
      || matches!(term_prog.as_str(), "ghostty" | "kitty" | "wezterm")
      || term.contains("kitty")
      || term.contains("ghostty");
    let protocol = if kitty {
      CoverProtocol::Kitty
    } else if term_prog == "iterm.app" {
      CoverProtocol::ITerm2
    } else if term.contains("mlterm") || term.contains("foot") || term.contains("sixel") {
      CoverProtocol::Sixel
    } else {
      CoverProtocol::HalfBlock
    };
    let font_size = crossterm::terminal::window_size()
      .ok()
      .and_then(|ws| {
        if ws.columns > 0 && ws.rows > 0 && ws.width > 0 && ws.height > 0 {
          Some(((ws.width / ws.columns).max(1), (ws.height / ws.rows).max(1)))
        } else {
          None
        }
      })
      .unwrap_or((10, 20));
    Self {
      kitty,
      protocol,
      font_size,
    }
  }
}

/// Extract a vibrant dominant RGB accent from album cover art (8x8 downsample,
/// picks highest saturation * brightness pixel for visualizer/UI accents).
pub fn extract_dominant_rgb(img: &DynamicImage) -> (u8, u8, u8) {
  let small = img
    .resize_exact(8, 8, image::imageops::FilterType::Triangle)
    .to_rgb8();
  let mut best = (217u8, 119u8, 87u8);
  let mut best_score = 0.0f32;
  for p in small.pixels() {
    let [r, g, b] = p.0;
    let max = r.max(g).max(b) as f32;
    let min = r.min(g).min(b) as f32;
    if max < 40.0 {
      continue;
    }
    let sat = (max - min) / max;
    let score = sat * (max / 255.0);
    if score > best_score {
      best_score = score;
      best = (r, g, b);
    }
  }
  best
}

/// Pre-encoded thumbnail ready for zero-cost render-thread drawing.
pub struct PreparedThumb {
  /// Pre-encoded base64 PNG sized to `(6 * cell_w, 3 * cell_h)` for Kitty.
  pub kitty_b64: String,
  /// Pre-computed 6x3 half-block `(top_rgb, bot_rgb)` cells for song rows.
  pub halfblocks: [[([u8; 3], [u8; 3]); 6]; 3],
  /// Pre-computed 4x2 half-block `(top_rgb, bot_rgb)` cells for sidebar playlists.
  pub halfblocks_sm: [[([u8; 3], [u8; 3]); 4]; 2],
}

fn prepare_thumb(img: &DynamicImage, caps: CoverCaps) -> PreparedThumb {
  let half_img = img
    .resize_exact(6, 6, image::imageops::FilterType::Triangle)
    .to_rgb8();
  let mut halfblocks = [[([0u8; 3], [0u8; 3]); 6]; 3];
  for (ry, row) in halfblocks.iter_mut().enumerate() {
    for (rx, slot) in row.iter_mut().enumerate() {
      let top = half_img.get_pixel(rx as u32, (ry * 2) as u32).0;
      let bot = half_img.get_pixel(rx as u32, (ry * 2 + 1) as u32).0;
      *slot = (top, bot);
    }
  }
  let sm_img = img
    .resize_exact(4, 4, image::imageops::FilterType::Triangle)
    .to_rgb8();
  let mut halfblocks_sm = [[([0u8; 3], [0u8; 3]); 4]; 2];
  for (ry, row) in halfblocks_sm.iter_mut().enumerate() {
    for (rx, slot) in row.iter_mut().enumerate() {
      let top = sm_img.get_pixel(rx as u32, (ry * 2) as u32).0;
      let bot = sm_img.get_pixel(rx as u32, (ry * 2 + 1) as u32).0;
      *slot = (top, bot);
    }
  }
  let kitty_b64 = if caps.kitty {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
    use image::ImageEncoder as _;
    let pw = (6 * caps.font_size.0 as u32).max(24);
    let ph = (3 * caps.font_size.1 as u32).max(24);
    let rgb = img
      .resize_exact(pw, ph, image::imageops::FilterType::Triangle)
      .to_rgb8();
    let mut png = Vec::with_capacity((rgb.width() * rgb.height()) as usize);
    let enc = PngEncoder::new_with_quality(&mut png, CompressionType::Fast, PngFilter::NoFilter);
    if enc
      .write_image(
        rgb.as_raw(),
        rgb.width(),
        rgb.height(),
        image::ExtendedColorType::Rgb8,
      )
      .is_ok()
    {
      STANDARD.encode(&png)
    } else {
      String::new()
    }
  } else {
    String::new()
  };
  PreparedThumb {
    kitty_b64,
    halfblocks,
    halfblocks_sm,
  }
}

const THUMB_MAGIC: &[u8; 4] = b"SPT1";
const THUMB_HEADER_LEN: usize = 4 + 108 + 48;

pub fn thumb_cache_file(url: &str, caps: CoverCaps) -> PathBuf {
  let mut h = DefaultHasher::new();
  url.hash(&mut h);
  let mut dir = dirs::home_dir()
    .map(|h| h.join(".config").join("sptune"))
    .unwrap_or_default();
  dir.push("covers");
  let tag = if caps.kitty {
    format!("{}x{}", caps.font_size.0, caps.font_size.1)
  } else {
    "hb".to_string()
  };
  dir.push(format!("{:016x}_{tag}.thumb", h.finish()));
  dir
}

fn load_cached_thumb_at(path: &std::path::Path) -> Option<PreparedThumb> {
  let fresh = path
    .metadata()
    .and_then(|m| m.modified())
    .ok()
    .and_then(|t| SystemTime::now().duration_since(t).ok())
    .is_some_and(|age| age.as_secs() < crate::library_cache::cache_ttl_secs());
  if !fresh {
    return None;
  }
  let bytes = std::fs::read(path).ok()?;
  if bytes.len() < THUMB_HEADER_LEN || &bytes[0..4] != THUMB_MAGIC {
    return None;
  }
  let mut halfblocks = [[([0u8; 3], [0u8; 3]); 6]; 3];
  let mut off = 4;
  for row in &mut halfblocks {
    for slot in row {
      slot.0 = [bytes[off], bytes[off + 1], bytes[off + 2]];
      slot.1 = [bytes[off + 3], bytes[off + 4], bytes[off + 5]];
      off += 6;
    }
  }
  let mut halfblocks_sm = [[([0u8; 3], [0u8; 3]); 4]; 2];
  for row in &mut halfblocks_sm {
    for slot in row {
      slot.0 = [bytes[off], bytes[off + 1], bytes[off + 2]];
      slot.1 = [bytes[off + 3], bytes[off + 4], bytes[off + 5]];
      off += 6;
    }
  }
  let kitty_b64 = String::from_utf8(bytes[off..].to_vec()).ok()?;
  Some(PreparedThumb {
    kitty_b64,
    halfblocks,
    halfblocks_sm,
  })
}

fn save_cached_thumb_at(path: &std::path::Path, thumb: &PreparedThumb) {
  let mut out = Vec::with_capacity(THUMB_HEADER_LEN + thumb.kitty_b64.len());
  out.extend_from_slice(THUMB_MAGIC);
  for row in &thumb.halfblocks {
    for (top, bot) in row {
      out.extend_from_slice(top);
      out.extend_from_slice(bot);
    }
  }
  for row in &thumb.halfblocks_sm {
    for (top, bot) in row {
      out.extend_from_slice(top);
      out.extend_from_slice(bot);
    }
  }
  out.extend_from_slice(thumb.kitty_b64.as_bytes());
  if let Some(parent) = path.parent() {
    let _ = std::fs::create_dir_all(parent);
  }
  let _ = std::fs::write(path, out);
}

fn load_cached_thumb(url: &str, caps: CoverCaps) -> Option<PreparedThumb> {
  load_cached_thumb_at(&thumb_cache_file(url, caps))
}

fn save_cached_thumb(url: &str, caps: CoverCaps, thumb: &PreparedThumb) {
  save_cached_thumb_at(&thumb_cache_file(url, caps), thumb);
}

/// Desired thumbnail placement for one visible song row (Kitty Graphics Protocol).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThumbPlacement {
  pub url: String,
  pub x: u16,
  pub y: u16,
  pub cols: u16,
  pub rows: u16,
}

/// Upload-once Kitty Graphics Protocol thumbnail manager.
/// Zero resize, zero PNG encode, zero base64 on the UI thread — uses pre-encoded
/// `PreparedThumb::kitty_b64` built on the background worker.
#[derive(Default)]
pub struct KittyThumbCache {
  ids: std::collections::HashMap<(String, u16, u16), u32>,
  next_id: u32,
  rendered: Vec<ThumbPlacement>,
  active_ids: Vec<u32>,
}

impl KittyThumbCache {
  const MAX_IMAGES: usize = 200;
  const BASE_ID: u32 = 100;

  pub fn new() -> Self {
    Self {
      ids: std::collections::HashMap::new(),
      next_id: Self::BASE_ID,
      rendered: Vec::new(),
      active_ids: Vec::new(),
    }
  }

  /// Clear all uploaded thumbnail IDs and active placements (used on fullscreen
  /// view switches and terminal resizes so returning to the track list always
  /// re-uploads and re-places visible covers cleanly).
  pub fn invalidate(&mut self, is_tmux: bool) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let mut seen = std::collections::HashSet::new();
    for id in self.active_ids.drain(..).chain(self.ids.values().copied()) {
      if seen.insert(id) {
        let _ = write!(
          out,
          "{}",
          kitty_apc(&format!("a=d,d=I,i={id},q=2"), is_tmux)
        );
      }
    }
    self.ids.clear();
    self.rendered.clear();
    self.next_id = Self::BASE_ID;
    out
  }

  /// Build the Kitty escape sequence to display `desired` placements, or `None`
  /// if identical to the last rendered frame.
  pub fn diff_sequence(
    &mut self,
    desired: &[ThumbPlacement],
    _caps: CoverCaps,
    loader: &ThumbLoader,
    is_tmux: bool,
  ) -> Option<String> {
    if self.rendered == desired {
      return None;
    }
    self.rendered = desired.to_vec();
    use std::fmt::Write as _;
    let mut out = String::from("\x1b7");
    if desired.is_empty() {
      for old_id in self.active_ids.drain(..) {
        let _ = write!(
          out,
          "{}",
          kitty_apc(&format!("a=d,d=I,i={old_id},q=2"), is_tmux)
        );
      }
      self.ids.clear();
      self.next_id = Self::BASE_ID;
      out.push_str("\x1b8");
      return Some(out);
    }
    for old_id in self.active_ids.drain(..) {
      let _ = write!(
        out,
        "{}",
        kitty_apc(&format!("a=d,d=i,i={old_id},q=2"), is_tmux)
      );
    }
    if self.ids.len() + desired.len() > Self::MAX_IMAGES {
      for &id in self.ids.values() {
        let _ = write!(
          out,
          "{}",
          kitty_apc(&format!("a=d,d=I,i={id},q=2"), is_tmux)
        );
      }
      self.ids.clear();
      self.next_id = Self::BASE_ID;
    }
    let mut pid = 0u32;
    for p in desired {
      let key = (p.url.clone(), p.cols, p.rows);
      let id = if let Some(&id) = self.ids.get(&key) {
        id
      } else {
        let Some(thumb) = loader.get(&p.url) else {
          continue;
        };
        if thumb.kitty_b64.is_empty() {
          continue;
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(Self::BASE_ID);
        let bytes = thumb.kitty_b64.as_bytes();
        let mut off = 0;
        while off < bytes.len() {
          let end = (off + 4096).min(bytes.len());
          let more = if end < bytes.len() { 1 } else { 0 };
          let chunk = std::str::from_utf8(&bytes[off..end]).unwrap_or("");
          if off == 0 {
            let _ = write!(
              out,
              "{}",
              kitty_apc(&format!("a=t,f=100,i={id},q=2,m={more};{chunk}"), is_tmux)
            );
          } else {
            let _ = write!(out, "{}", kitty_apc(&format!("m={more};{chunk}"), is_tmux));
          }
          off = end;
        }
        self.ids.insert(key, id);
        id
      };
      pid += 1;
      self.active_ids.push(id);
      let _ = write!(
        out,
        "\x1b[{};{}H{}",
        p.y + 1,
        p.x + 1,
        kitty_apc(
          &format!("a=p,i={id},p={pid},c={},r={},C=1,q=2", p.cols, p.rows),
          is_tmux
        )
      );
    }
    out.push_str("\x1b8");
    Some(out)
  }
}

/// Zero-lag thumbnail cache + bounded off-thread fetcher for visible song rows.
#[derive(Default)]
pub struct ThumbLoader {
  mem: std::sync::Arc<
    std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<PreparedThumb>>>,
  >,
  in_flight: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
  rt: std::sync::Mutex<Option<tokio::runtime::Handle>>,
  pub placements: std::cell::RefCell<Vec<ThumbPlacement>>,
}

impl ThumbLoader {
  pub fn new() -> Self {
    Self::default()
  }

  /// Register the app's Tokio runtime handle so the synchronous UI render thread
  /// can spawn background thumbnail fetches.
  pub fn set_runtime(&self, handle: tokio::runtime::Handle) {
    if let Ok(mut guard) = self.rt.lock() {
      *guard = Some(handle);
    }
  }

  /// Pre-seed an in-memory thumbnail for offline `--mock` views.
  pub fn insert_mock(&self, url: String, img: &DynamicImage, caps: CoverCaps) {
    let prepared = prepare_thumb(img, caps);
    if let Ok(mut m) = self.mem.lock() {
      m.insert(url, std::sync::Arc::new(prepared));
    }
  }

  /// O(1) RAM-only lookup — NEVER touches disk or decodes images on the UI thread.
  pub fn get(&self, url: &str) -> Option<std::sync::Arc<PreparedThumb>> {
    self.mem.lock().ok().and_then(|m| m.get(url).cloned())
  }

  /// Queue a background load (disk cache first, then HTTP into 7-day disk cache)
  /// and pre-encode `PreparedThumb` off-thread. Wakes UI when ready.
  pub fn request(&self, url: &str, caps: CoverCaps, wake: Option<crate::event::UiWake>) {
    self.request_with_cap(url, caps, wake, 32);
  }

  /// Opportunistically prefetch an offscreen thumbnail when few fetches are active.
  pub fn prefetch(&self, url: &str, caps: CoverCaps, wake: Option<crate::event::UiWake>) {
    self.request_with_cap(url, caps, wake, 16);
  }

  fn request_with_cap(
    &self,
    url: &str,
    caps: CoverCaps,
    wake: Option<crate::event::UiWake>,
    max_inflight: usize,
  ) {
    if let Ok(m) = self.mem.lock() {
      if m.contains_key(url) {
        return;
      }
    }
    {
      let Ok(mut inflight) = self.in_flight.lock() else {
        return;
      };
      if inflight.len() >= max_inflight || !inflight.insert(url.to_string()) {
        return;
      }
    }
    let url_owned = url.to_string();
    let mem = self.mem.clone();
    let in_flight = self.in_flight.clone();
    let handle = self
      .rt
      .lock()
      .ok()
      .and_then(|g| g.clone())
      .or_else(|| tokio::runtime::Handle::try_current().ok());
    if let Some(handle) = handle {
      handle.spawn(async move {
        let u_disk = url_owned.clone();
        let disk_prepared = tokio::task::spawn_blocking(move || {
          load_cached_thumb(&u_disk, caps).or_else(|| {
            load_cached(&u_disk).map(|img| {
              let thumb = prepare_thumb(&img, caps);
              save_cached_thumb(&u_disk, caps, &thumb);
              thumb
            })
          })
        })
        .await
        .ok()
        .flatten();
        let prepared = match disk_prepared {
          Some(thumb) => Some(thumb),
          None => match fetch(&url_owned).await.ok() {
            Some(img) => {
              let u_save = url_owned.clone();
              tokio::task::spawn_blocking(move || {
                let thumb = prepare_thumb(&img, caps);
                save_cached_thumb(&u_save, caps, &thumb);
                thumb
              })
              .await
              .ok()
            }
            None => None,
          },
        };
        if let Some(thumb) = prepared {
          if let Ok(mut m) = mem.lock() {
            if m.len() > 256 {
              m.clear();
            }
            m.insert(url_owned.clone(), std::sync::Arc::new(thumb));
          }
          if let Some(w) = wake {
            w.wake();
          }
        }
        if let Ok(mut inflight) = in_flight.lock() {
          inflight.remove(&url_owned);
        }
      });
    } else if let Ok(mut inflight) = self.in_flight.lock() {
      inflight.remove(&url_owned);
    }
  }
}

/// Pick the smallest album image >= 64px wide (ideal for 4x2 song thumbnails).
pub fn pick_thumb_url(images: &[rspotify::model::Image]) -> Option<String> {
  images
    .iter()
    .filter(|i| !i.url.is_empty())
    .min_by_key(|i| {
      let w = i.width.unwrap_or(640);
      if w >= 64 {
        w
      } else {
        u32::MAX
      }
    })
    .map(|i| i.url.clone())
}

/// Render an image into `area` using Unicode half-block (`▀`) cells.
pub fn draw_halfblock(f: &mut ratatui::Frame, area: ratatui::layout::Rect, img: &DynamicImage) {
  let w = area.width as u32;
  let h = (area.height as u32) * 2;
  if w == 0 || h == 0 {
    return;
  }
  let rgb = img
    .resize_exact(w, h, image::imageops::FilterType::Triangle)
    .to_rgb8();
  let buf = f.buffer_mut();
  for row in 0..area.height {
    let py_top = (row as u32) * 2;
    let py_bot = py_top + 1;
    for col in 0..area.width {
      if let Some(cell) = buf.cell_mut((area.x + col, area.y + row)) {
        let top = rgb.get_pixel(col as u32, py_top).0;
        let bot = rgb.get_pixel(col as u32, py_bot).0;
        cell
          .set_symbol("▀")
          .set_fg(ratatui::style::Color::Rgb(top[0], top[1], top[2]))
          .set_bg(ratatui::style::Color::Rgb(bot[0], bot[1], bot[2]));
      }
    }
  }
}

/// Largest dimension fetched images are kept at before resizing.
/// Covers <= 640px (Spotify's standard CDN size) are cached as raw CDN bytes with zero re-encoding.
const COVER_MAX_PX: u32 = 640;
const COVER_JPEG_QUALITY: u8 = 92;

pub fn cache_dir() -> PathBuf {
  dirs::home_dir()
    .map(|h| h.join(".config").join("sptune").join("covers"))
    .unwrap_or_default()
}

/// Encode an already-resized cover as compact JPEG for disk storage.
fn encode_cached_cover(img: &DynamicImage) -> Option<Vec<u8>> {
  let rgb = img.to_rgb8();
  let mut buf = Vec::with_capacity(16 * 1024);
  let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, COVER_JPEG_QUALITY);
  enc.encode_image(&rgb).ok()?;
  Some(buf)
}

/// Evict expired cover files (> `cache_ttl_secs()`) and enforce `COVER_DISK_CAP_BYTES` LRU.
pub fn prune_disk_cache() {
  let dir = cache_dir();
  if dir.as_os_str().is_empty() {
    return;
  }
  prune_disk_cache_at(
    &dir,
    COVER_DISK_CAP_BYTES,
    crate::library_cache::cache_ttl_secs(),
  );
}

fn prune_disk_cache_at(dir: &std::path::Path, max_bytes: u64, ttl_secs: u64) {
  let Ok(entries) = std::fs::read_dir(dir) else {
    return;
  };
  let now = SystemTime::now();
  let mut kept: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
  let mut total_bytes: u64 = 0;

  for entry in entries.flatten() {
    let path = entry.path();
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
      continue;
    };
    if !matches!(ext, "img" | "thumb" | "tmp") {
      continue;
    }
    let Ok(meta) = entry.metadata() else {
      continue;
    };
    if !meta.is_file() {
      continue;
    }
    let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    let age = now.duration_since(mtime).map(|d| d.as_secs()).unwrap_or(0);
    if ext == "tmp" || age >= ttl_secs {
      let _ = std::fs::remove_file(&path);
      continue;
    }
    let len = meta.len();
    total_bytes = total_bytes.saturating_add(len);
    kept.push((path, len, mtime));
  }

  if total_bytes <= max_bytes {
    return;
  }
  // Evict oldest modified files first until total size fits within cap.
  kept.sort_by_key(|(_, _, mtime)| *mtime);
  for (path, len, _) in kept {
    if total_bytes <= max_bytes {
      break;
    }
    if std::fs::remove_file(&path).is_ok() {
      total_bytes = total_bytes.saturating_sub(len);
    }
  }
}

/// Pick the cover URL to fetch: the largest image available (Spotify serves
/// 640/300/64 — take the 640; Soloist supplies one undimensioned cover).
pub fn pick_url(images: &[rspotify::model::Image]) -> Option<String> {
  images
    .iter()
    .max_by_key(|i| i.width.unwrap_or(0))
    .map(|i| i.url.clone())
}

/// (item id, cover url) for the now-playing item, if it has both.
/// Direct CDN fetch + fast target-size PNG encoding is already fast enough
/// that a separate 64px LQIP pre-pass is unnecessary.
pub fn now_playing(item: Option<&rspotify::model::PlayableItem>) -> Option<(String, String)> {
  match item {
    Some(rspotify::model::PlayableItem::Track(t)) => {
      let id = t.id.as_ref().map(|id| id.to_string())?;
      let url = pick_url(&t.album.images)?;
      Some((format!("track:{id}"), url))
    }
    Some(rspotify::model::PlayableItem::Episode(e)) => {
      let url = pick_url(&e.images)?;
      Some((format!("episode:{}", e.id), url))
    }
    _ => None,
  }
}

/// Delete all cached cover files under `~/.config/sptune/covers/`.
pub fn clear_cache() {
  let Some(dir) = dirs::home_dir().map(|h| h.join(".config").join("sptune").join("covers")) else {
    return;
  };
  let _ = std::fs::remove_dir_all(dir);
}

/// Content-addressed cache file for a cover URL (raw downloaded bytes).
pub fn cache_file(url: &str) -> PathBuf {
  let mut h = DefaultHasher::new();
  url.hash(&mut h);
  let mut dir = dirs::home_dir()
    .map(|h| h.join(".config").join("sptune"))
    .unwrap_or_default();
  dir.push("covers");
  dir.push(format!("{:016x}.img", h.finish()));
  dir
}

/// Load a fresh-enough cached cover, if present.
pub fn load_cached(url: &str) -> Option<DynamicImage> {
  let path = cache_file(url);
  let bytes = std::fs::read(&path).ok()?;
  let fresh = path
    .metadata()
    .and_then(|m| m.modified())
    .ok()
    .and_then(|t| SystemTime::now().duration_since(t).ok())
    .is_some_and(|age| age.as_secs() < crate::library_cache::cache_ttl_secs());
  if !fresh {
    return None;
  }
  image::load_from_memory(&bytes).ok()
}

/// Download, decode, and asynchronously cache a cover image.
pub async fn fetch(url: &str) -> Result<DynamicImage> {
  let bytes = crate::backend::shared_http_client()
    .get(url)
    .send()
    .await
    .with_context(|| format!("cover download failed for {url}"))?
    .error_for_status()?
    .bytes()
    .await?;
  let owned = bytes.to_vec();
  let cache_path = cache_file(url);
  let (img, raw_bytes_if_unresized) =
    tokio::task::spawn_blocking(move || -> Result<(DynamicImage, Option<Vec<u8>>)> {
      let img = image::load_from_memory(&owned)?;
      if img.width() > COVER_MAX_PX || img.height() > COVER_MAX_PX {
        let resized = img.resize(
          COVER_MAX_PX,
          COVER_MAX_PX,
          image::imageops::FilterType::Lanczos3,
        );
        Ok((resized, None))
      } else {
        Ok((img, Some(owned)))
      }
    })
    .await??;
  let for_disk = if raw_bytes_if_unresized.is_none() {
    Some(img.clone())
  } else {
    None
  };
  // Persist raw CDN bytes (when <= 640px) or high-quality resized JPEG in the background.
  tokio::spawn(async move {
    let _ = tokio::task::spawn_blocking(move || {
      let bytes =
        raw_bytes_if_unresized.or_else(|| for_disk.as_ref().and_then(encode_cached_cover));
      if let Some(encoded) = bytes {
        if let Some(parent) = cache_path.parent() {
          let _ = std::fs::create_dir_all(parent);
        }
        let tmp = cache_path.with_extension("tmp");
        if std::fs::write(&tmp, &encoded).is_ok() {
          let _ = std::fs::rename(&tmp, &cache_path);
        }
      }
    })
    .await;
  });
  Ok(img)
}

const KITTY_COVER_ID: u32 = 1;
pub const KITTY_PLAYBAR_COVER_ID: u32 = 2;

fn kitty_apc(payload: &str, is_tmux: bool) -> String {
  if is_tmux {
    format!("\x1bPtmux;\x1b\x1b_G{payload}\x1b\x1b\\\x1b\\")
  } else {
    format!("\x1b_G{payload}\x1b\\")
  }
}

/// Delete a placed Kitty image by ID without touching text cells.
pub fn kitty_delete_id_seq(id: u32, is_tmux: bool) -> String {
  kitty_apc(&format!("a=d,d=i,i={id},q=2"), is_tmux)
}

/// Delete the placed Kitty cover image without touching text cells.
pub fn kitty_delete_seq(is_tmux: bool) -> String {
  kitty_delete_id_seq(KITTY_COVER_ID, is_tmux)
}

/// Resize `img` to target terminal pixel bounds (when larger), fast-encode as PNG,
/// and build chunked Kitty direct-placement sequences for `id`.
pub fn kitty_place_id_seq(
  id: u32,
  img: &DynamicImage,
  cols: u16,
  rows: u16,
  font_px: (u16, u16),
  is_tmux: bool,
) -> Result<String> {
  use base64::Engine as _;
  use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
  use image::ImageEncoder as _;
  use std::fmt::Write as _;

  let target_w = (cols as u32 * font_px.0.max(1) as u32).max(1);
  let target_h = (rows as u32 * font_px.1.max(1) as u32).max(1);
  let resized = if id == KITTY_PLAYBAR_COVER_ID {
    std::borrow::Cow::Owned(img.resize_exact(
      target_w,
      target_h,
      image::imageops::FilterType::Triangle,
    ))
  } else if img.width() > target_w || img.height() > target_h {
    std::borrow::Cow::Owned(img.resize(target_w, target_h, image::imageops::FilterType::Triangle))
  } else {
    std::borrow::Cow::Borrowed(img)
  };
  let rgb = resized.to_rgb8();
  let mut png = Vec::with_capacity((rgb.width() * rgb.height()) as usize);
  let enc = PngEncoder::new_with_quality(&mut png, CompressionType::Fast, PngFilter::Sub);
  enc.write_image(
    rgb.as_raw(),
    rgb.width(),
    rgb.height(),
    image::ExtendedColorType::Rgb8,
  )?;
  let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
  let chunks: Vec<&str> = b64
    .as_bytes()
    .chunks(4096)
    .map(|c| std::str::from_utf8(c).unwrap_or_default())
    .collect();
  let mut out = String::with_capacity(b64.len() + chunks.len() * 48);
  let total = chunks.len();
  for (idx, chunk) in chunks.into_iter().enumerate() {
    let more = u8::from(idx + 1 < total);
    let body = if idx == 0 {
      format!("a=T,f=100,t=d,i={id},c={cols},r={rows},C=1,q=2,m={more};{chunk}")
    } else {
      format!("m={more};{chunk}")
    };
    let _ = write!(out, "{}", kitty_apc(&body, is_tmux));
  }
  Ok(out)
}

/// Resize `img` to target terminal pixel bounds (when larger), fast-encode as PNG,
/// and build chunked Kitty direct-placement sequences
/// (`a=T,f=100,t=d,i=1,c=cols,r=rows,C=1,q=2`).
pub fn kitty_place_seq(
  img: &DynamicImage,
  cols: u16,
  rows: u16,
  font_px: (u16, u16),
  is_tmux: bool,
) -> Result<String> {
  kitty_place_id_seq(KITTY_COVER_ID, img, cols, rows, font_px, is_tmux)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn img(w: Option<u32>, url: &str) -> rspotify::model::Image {
    rspotify::model::Image {
      height: None,
      width: w,
      url: url.to_string(),
    }
  }

  #[test]
  fn picks_largest_width() {
    let images = vec![
      img(Some(64), "small"),
      img(Some(640), "large"),
      img(Some(300), "medium"),
    ];
    assert_eq!(pick_url(&images).as_deref(), Some("large"));
  }

  #[test]
  fn picks_first_cover_when_no_dimensions() {
    let images = vec![img(None, "a"), img(None, "b")];
    assert!(pick_url(&images).is_some());
  }

  #[test]
  fn empty_images_pick_none() {
    assert_eq!(pick_url(&[]), None);
  }

  #[test]
  fn cache_file_is_stable_and_hex() {
    let a = cache_file("https://i.scdn.co/image/abc");
    let b = cache_file("https://i.scdn.co/image/abc");
    assert_eq!(a, b);
    assert_ne!(a, cache_file("https://i.scdn.co/image/abd"));
    assert_eq!(a.extension().and_then(|e| e.to_str()), Some("img"));
  }

  #[test]
  fn missing_cache_loads_none() {
    assert!(load_cached("https://i.scdn.co/image/does-not-exist-12345").is_none());
  }

  #[test]
  fn kitty_delete_seq_formats_plain_and_tmux() {
    assert_eq!(kitty_delete_seq(false), "\x1b_Ga=d,d=i,i=1,q=2\x1b\\");
    assert_eq!(
      kitty_delete_seq(true),
      "\x1bPtmux;\x1b\x1b_Ga=d,d=i,i=1,q=2\x1b\x1b\\\x1b\\"
    );
  }

  #[test]
  fn kitty_place_seq_chunks_png_and_sets_cell_bounds() {
    let img = DynamicImage::new_rgb8(64, 64);
    let seq = kitty_place_seq(&img, 24, 12, (9, 18), false).unwrap();
    assert!(seq.starts_with("\x1b_Ga=T,f=100,t=d,i=1,c=24,r=12,C=1,q=2,m="));
    assert!(seq.ends_with("\x1b\\"));
    assert!(seq.contains("m=0;"));
  }

  #[test]
  fn kitty_thumb_cache_reuploads_after_invalidate() {
    let caps = CoverCaps {
      kitty: true,
      protocol: CoverProtocol::Kitty,
      font_size: (10, 20),
    };
    let loader = ThumbLoader::new();
    let img = DynamicImage::new_rgb8(32, 32);
    loader.insert_mock("mock://cover/1".to_string(), &img, caps);
    let mut cache = KittyThumbCache::new();
    let desired = vec![ThumbPlacement {
      url: "mock://cover/1".to_string(),
      x: 2,
      y: 4,
      cols: 4,
      rows: 2,
    }];
    let first = cache.diff_sequence(&desired, caps, &loader, false).unwrap();
    assert!(first.contains("a=t,f=100,i=100"));
    assert!(first.contains("a=p,i=100,p=1"));
    assert!(cache
      .diff_sequence(&desired, caps, &loader, false)
      .is_none());

    let clear = cache.invalidate(false);
    assert!(clear.contains("a=d,d=I,i=100"));

    let restored = cache.diff_sequence(&desired, caps, &loader, false).unwrap();
    assert!(restored.contains("a=t,f=100,i=100"));
    assert!(restored.contains("a=p,i=100,p=1"));
  }

  #[test]
  fn thumb_binary_cache_round_trip() {
    let caps = CoverCaps {
      kitty: true,
      protocol: CoverProtocol::Kitty,
      font_size: (10, 20),
    };
    let img = DynamicImage::new_rgb8(32, 32);
    let thumb = prepare_thumb(&img, caps);
    assert!(!thumb.kitty_b64.is_empty());

    let path = std::env::current_dir()
      .unwrap()
      .join("target")
      .join("test_thumb_roundtrip.thumb");
    let _ = std::fs::remove_file(&path);
    save_cached_thumb_at(&path, &thumb);
    let loaded = load_cached_thumb_at(&path).expect("thumb should load");
    let _ = std::fs::remove_file(&path);

    assert_eq!(loaded.halfblocks, thumb.halfblocks);
    assert_eq!(loaded.halfblocks_sm, thumb.halfblocks_sm);
    assert_eq!(loaded.kitty_b64, thumb.kitty_b64);
  }

  #[test]
  #[cfg_attr(miri, ignore = "640x640 pure-Rust JPEG codec exceeds Miri timeout")]
  fn encode_cached_cover_roundtrips_jpeg() {
    let img = DynamicImage::new_rgb8(640, 640);
    let encoded = encode_cached_cover(&img).expect("jpeg encode");
    assert!(!encoded.is_empty());
    assert!(encoded.len() < 640 * 640 * 3);
    let decoded = image::load_from_memory(&encoded).expect("jpeg decode");
    assert_eq!(decoded.width(), 640);
    assert_eq!(decoded.height(), 640);
  }

  #[test]
  fn cache_ttl_hours_updates_and_clamps_minimum() {
    crate::library_cache::set_cache_ttl_hours(0);
    assert_eq!(crate::library_cache::cache_ttl_secs(), 3600);
    crate::library_cache::set_cache_ttl_hours(48);
    assert_eq!(crate::library_cache::cache_ttl_secs(), 48 * 3600);
    crate::library_cache::set_cache_ttl_hours(24);
    assert_eq!(
      crate::library_cache::cache_ttl_secs(),
      crate::library_cache::DEFAULT_CACHE_TTL_SECS
    );
  }

  #[test]
  fn prune_disk_cache_enforces_lru_cap() {
    let dir = std::env::current_dir()
      .unwrap()
      .join("target")
      .join(format!("test_cover_prune_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let a = dir.join("aaa.img");
    let b = dir.join("bbb.img");
    let stale_tmp = dir.join("partial.tmp");
    std::fs::write(&a, vec![1u8; 200]).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&b, vec![2u8; 200]).unwrap();
    std::fs::write(&stale_tmp, vec![3u8; 50]).unwrap();

    prune_disk_cache_at(&dir, 250, 3600);
    assert!(!stale_tmp.exists(), "partial .tmp must be removed");
    assert!(!a.exists(), "oldest file must be evicted to fit cap");
    assert!(b.exists(), "newest file must remain under cap");

    let _ = std::fs::remove_dir_all(&dir);
  }
}
