//! Synthetic fixture data for `--mock` mode (screenshots / demos).
//! Skips `state.json` persistence and populates placeholder playlists, tracks,
//! and generated cover art.

use crate::app::{ActiveBlock, App, RouteId, TrackTableContext};
use chrono::TimeDelta;
use image::{DynamicImage, RgbImage};
use rspotify::model::{
  CurrentPlaybackContext, CurrentlyPlayingType, CursorBasedPage, Device, DeviceType, FullTrack,
  Page, PlayHistory, PlayableItem, PrivateUser, RepeatState, SavedTrack, SimplifiedPlaylist,
};
use serde_json::json;

fn mock_cover_image() -> DynamicImage {
  let (w, h) = (256u32, 256u32);
  let mut img = RgbImage::new(w, h);
  for y in 0..h {
    let fy = y as f32 / h as f32;
    for x in 0..w {
      let fx = x as f32 / w as f32;
      let dx = fx - 0.5;
      let dy = fy - 0.42;
      let dist = (dx * dx + dy * dy).sqrt();
      let (r, g, b) = if dist < 0.24 && (y % 10 < 7 || fy < 0.40) {
        let t = (fy / 0.65).clamp(0.0, 1.0);
        (255, (190.0 - 110.0 * t) as u8, (90.0 + 70.0 * t) as u8)
      } else if fy > 0.64 {
        let grid = (x % 24 == 0) || (y % 16 == 0);
        if grid {
          (180, 60, 220)
        } else {
          (18, 12, 38)
        }
      } else {
        (
          (24.0 + 48.0 * fy) as u8,
          (16.0 + 18.0 * fy) as u8,
          (64.0 + 80.0 * (1.0 - fy)) as u8,
        )
      };
      img.put_pixel(x, y, image::Rgb([r, g, b]));
    }
  }
  DynamicImage::ImageRgb8(img)
}

fn mock_thumb_image(idx: usize) -> DynamicImage {
  const PALETTES: [([u8; 3], [u8; 3]); 10] = [
    ([56, 189, 248], [168, 85, 247]),
    ([249, 115, 22], [236, 72, 153]),
    ([239, 68, 68], [30, 41, 59]),
    ([226, 232, 240], [51, 65, 85]),
    ([251, 146, 60], [99, 102, 241]),
    ([20, 184, 166], [15, 23, 42]),
    ([217, 70, 239], [59, 130, 246]),
    ([244, 63, 94], [251, 191, 36]),
    ([16, 185, 129], [6, 78, 59]),
    ([234, 179, 8], [124, 45, 18]),
  ];
  let (c0, c1) = PALETTES[idx % PALETTES.len()];
  let mut img = RgbImage::new(16, 16);
  for y in 0..16u32 {
    let ty = y as f32 / 15.0;
    for x in 0..16u32 {
      let tx = x as f32 / 15.0;
      let t = (tx * 0.45 + ty * 0.55).clamp(0.0, 1.0);
      let r = (c0[0] as f32 * (1.0 - t) + c1[0] as f32 * t) as u8;
      let g = (c0[1] as f32 * (1.0 - t) + c1[1] as f32 * t) as u8;
      let b = (c0[2] as f32 * (1.0 - t) + c1[2] as f32 * t) as u8;
      img.put_pixel(x, y, image::Rgb([r, g, b]));
    }
  }
  DynamicImage::ImageRgb8(img)
}

fn mock_track(
  track_id: &str,
  album_id: &str,
  artist_id: &str,
  name: &str,
  artist: &str,
  album: &str,
  duration_ms: i64,
) -> FullTrack {
  serde_json::from_value(json!({
    "album": {
      "album_type": "album",
      "artists": [{ "id": artist_id, "name": artist, "type": "artist", "uri": format!("spotify:artist:{artist_id}"), "href": "", "external_urls": {} }],
      "available_markets": [],
      "external_urls": { "spotify": format!("https://open.spotify.com/album/{album_id}") },
      "href": "",
      "id": album_id,
      "images": [{ "height": 64, "width": 64, "url": format!("mock://cover/{track_id}") }],
      "name": album,
      "release_date": "2023-06-15",
      "release_date_precision": "day",
      "type": "album",
      "uri": format!("spotify:album:{album_id}")
    },
    "artists": [{
      "external_urls": {},
      "href": "",
      "id": artist_id,
      "name": artist,
      "type": "artist",
      "uri": format!("spotify:artist:{artist_id}")
    }],
    "available_markets": [],
    "disc_number": 1,
    "duration_ms": duration_ms,
    "explicit": false,
    "external_ids": {},
    "external_urls": { "spotify": format!("https://open.spotify.com/track/{track_id}") },
    "href": "",
    "id": track_id,
    "is_local": false,
    "is_playable": true,
    "name": name,
    "popularity": 78,
    "preview_url": null,
    "track_number": 1,
    "type": "track",
    "uri": format!("spotify:track:{track_id}")
  }))
  .expect("valid mock track json")
}

fn mock_playlist(id: &str, name: &str, total: u32) -> SimplifiedPlaylist {
  serde_json::from_value(json!({
    "collaborative": false,
    "external_urls": {},
    "href": "",
    "id": id,
    "images": [{ "height": 64, "width": 64, "url": format!("mock://playlist/{id}") }],
    "name": name,
    "owner": {
      "display_name": "Alex Mercer",
      "external_urls": {},
      "href": "",
      "id": "mock_user",
      "type": "user",
      "uri": "spotify:user:mock_user"
    },
    "public": true,
    "snapshot_id": "mock_snap",
    "tracks": { "href": "", "total": total },
    "type": "playlist",
    "uri": format!("spotify:playlist:{id}")
  }))
  .expect("valid mock playlist json")
}

fn showcase_tracks() -> Vec<FullTrack> {
  vec![
    mock_track(
      "2222222222222222222201",
      "3333333333333333333301",
      "4444444444444444444401",
      "Midnight City",
      "M83",
      "Hurry Up, We're Dreaming",
      243_000,
    ),
    mock_track(
      "2222222222222222222202",
      "3333333333333333333302",
      "4444444444444444444402",
      "Resonance",
      "HOME",
      "Odyssey",
      212_000,
    ),
    mock_track(
      "2222222222222222222203",
      "3333333333333333333303",
      "4444444444444444444403",
      "Nightcall",
      "Kavinsky",
      "OutRun",
      258_000,
    ),
    mock_track(
      "2222222222222222222204",
      "3333333333333333333304",
      "4444444444444444444404",
      "Intro",
      "The xx",
      "xx",
      127_000,
    ),
    mock_track(
      "2222222222222222222205",
      "3333333333333333333305",
      "4444444444444444444405",
      "Sunset Lover",
      "Petit Biscuit",
      "Presence",
      237_000,
    ),
    mock_track(
      "2222222222222222222206",
      "3333333333333333333306",
      "4444444444444444444406",
      "Weightless",
      "Marconi Union",
      "Weightless",
      480_000,
    ),
    mock_track(
      "2222222222222222222207",
      "3333333333333333333307",
      "4444444444444444444407",
      "Tech Noir",
      "GUNSHIP",
      "GUNSHIP",
      297_000,
    ),
    mock_track(
      "2222222222222222222208",
      "3333333333333333333308",
      "4444444444444444444408",
      "A Real Hero",
      "College, Electric Youth",
      "Drive OST",
      267_000,
    ),
    mock_track(
      "2222222222222222222209",
      "3333333333333333333309",
      "4444444444444444444409",
      "Genesis",
      "Grimes",
      "Visions",
      255_000,
    ),
    mock_track(
      "2222222222222222222210",
      "3333333333333333333310",
      "4444444444444444444410",
      "Veridis Quo",
      "Daft Punk",
      "Discovery",
      345_000,
    ),
  ]
}

pub fn tracks_for_playlist(playlist_id: &str) -> Option<Vec<FullTrack>> {
  let id = playlist_id
    .strip_prefix("spotify:playlist:")
    .unwrap_or(playlist_id);
  let mut all = showcase_tracks();
  match id {
    "1111111111111111111101" => Some(all),
    "1111111111111111111102" => {
      all.rotate_left(1);
      Some(all)
    }
    "1111111111111111111103" => {
      all.rotate_left(3);
      Some(all)
    }
    "1111111111111111111104" => {
      all.rotate_left(4);
      Some(all)
    }
    "1111111111111111111105" => {
      all.rotate_left(6);
      Some(all)
    }
    "1111111111111111111106" => {
      all.reverse();
      Some(all)
    }
    _ => None,
  }
}

pub fn populate_mock_app(app: &mut App) {
  app.mock_mode = true;
  let user: PrivateUser = serde_json::from_value(json!({
    "country": "US",
    "display_name": "Alex Mercer",
    "email": null,
    "external_urls": {},
    "followers": { "href": null, "total": 42 },
    "href": "",
    "id": "mock_user",
    "images": [],
    "product": "premium",
    "type": "user",
    "uri": "spotify:user:mock_user"
  }))
  .expect("valid mock user");
  app.user = Some(user);

  let playlists = vec![
    mock_playlist("1111111111111111111101", "Late Night Drive", 42),
    mock_playlist("1111111111111111111102", "Synthwave Essentials", 38),
    mock_playlist("1111111111111111111103", "Focus & Deep Work", 64),
    mock_playlist("1111111111111111111104", "Sunday Morning Coffee", 29),
    mock_playlist("1111111111111111111105", "Indie Roadtrip", 51),
    mock_playlist("1111111111111111111106", "Lo-Fi Beats", 80),
  ];
  for (idx, pl) in playlists.iter().enumerate() {
    if let Some(img) = pl.images.first() {
      let thumb_img = mock_thumb_image(idx + 3);
      app
        .thumb_loader
        .insert_mock(img.url.clone(), &thumb_img, app.cover_caps);
    }
  }
  app.playlists = Some(Page {
    href: String::new(),
    items: playlists,
    limit: 50,
    next: None,
    offset: 0,
    previous: None,
    total: 6,
  });
  app.selected_playlist_index = Some(0);
  app.active_playlist_index = Some(0);

  let tracks = showcase_tracks();
  let now_track = tracks[0].clone();
  for (idx, t) in tracks.iter().enumerate() {
    if let Some(id) = &t.id {
      app.liked_song_ids_set.insert(id.to_string());
    }
    if let Some(img) = t.album.images.first() {
      let thumb_img = mock_thumb_image(idx);
      app
        .thumb_loader
        .insert_mock(img.url.clone(), &thumb_img, app.cover_caps);
    }
  }
  let now = chrono::Utc::now();
  let saved_items: Vec<SavedTrack> = tracks
    .iter()
    .cloned()
    .map(|track| SavedTrack {
      added_at: now,
      track,
    })
    .collect();
  app.library.saved_tracks.add_pages(Page {
    href: String::new(),
    items: saved_items,
    limit: 50,
    next: None,
    offset: 0,
    previous: None,
    total: tracks.len() as u32,
  });
  let recent_items: Vec<PlayHistory> = tracks
    .iter()
    .rev()
    .take(6)
    .cloned()
    .map(|track| PlayHistory {
      track,
      played_at: now,
      context: None,
    })
    .collect();
  app.recently_played.result = Some(CursorBasedPage {
    href: String::new(),
    items: recent_items,
    limit: 50,
    next: None,
    cursors: None,
    total: Some(6),
  });
  app.track_table.tracks = tracks.clone();
  app.track_table.context = Some(TrackTableContext::MyPlaylists);
  app.track_table.selected_index = 0;

  app.queue_items = tracks[1..5]
    .iter()
    .cloned()
    .map(PlayableItem::Track)
    .collect();
  app.queue_next = Some("Resonance - HOME".to_string());

  app.lyrics = Some(vec![
    (10_000, "Waiting in a car".to_string()),
    (25_000, "Waiting for a ride in the dark".to_string()),
    (45_000, "The night city grows".to_string()),
    (70_000, "Look and see her eyes, they glow".to_string()),
    (95_000, "Waiting in a car".to_string()),
  ]);

  let device = Device {
    id: Some("mock_device".to_string()),
    is_active: true,
    is_private_session: false,
    is_restricted: false,
    name: "Studio Monitors".to_string(),
    _type: DeviceType::Computer,
    volume_percent: Some(68),
  };
  app.current_playback_context = Some(CurrentPlaybackContext {
    device,
    repeat_state: RepeatState::Context,
    shuffle_state: true,
    smart_shuffle: false,
    context: None,
    timestamp: chrono::Utc::now(),
    progress: Some(TimeDelta::milliseconds(84_000)),
    is_playing: true,
    item: Some(PlayableItem::Track(now_track)),
    currently_playing_type: CurrentlyPlayingType::Track,
    actions: Default::default(),
  });
  app.song_progress_ms = 84_000;
  app.playback_known = true;
  let cover = mock_cover_image();
  app.cover_dominant_rgb = Some(crate::cover_art::extract_dominant_rgb(&cover));
  app.cover_art = Some(("2222222222222222222201".to_string(), cover));
  app.user_config.behavior.experimental_playlist_covers = true;
  app.made_for_you_custom = vec![
    (
      "Daily Mix 1".to_string(),
      "1111111111111111111101".to_string(),
    ),
    (
      "Discover Weekly".to_string(),
      "1111111111111111111102".to_string(),
    ),
    (
      "Release Radar".to_string(),
      "1111111111111111111103".to_string(),
    ),
  ];
  for (idx, (_, pid)) in app.made_for_you_custom.iter().enumerate() {
    let url = format!("mock://playlist/{pid}");
    let thumb_img = mock_thumb_image(idx + 3);
    app
      .thumb_loader
      .insert_mock(url.clone(), &thumb_img, app.cover_caps);
    app.for_you_playlist_covers.insert(pid.clone(), url);
  }
  app.set_current_route_state(Some(ActiveBlock::TrackTable), Some(ActiveBlock::TrackTable));
  app.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn populate_mock_app_succeeds() {
    let mut app = App::default();
    populate_mock_app(&mut app);
    assert!(app.playlists.is_some());
    assert_eq!(app.track_table.tracks.len(), 10);
    assert!(app.cover_art.is_some());
  }
}
