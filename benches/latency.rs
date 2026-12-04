use criterion::{criterion_group, criterion_main, Criterion};
use ratatui::{backend::TestBackend, Terminal};
use rspotify::model::FullTrack;
use sptune::app::{ActiveBlock, App, RouteId, TrackTableContext};
use sptune::tui::draw_main_layout;
use std::hint::black_box;
use std::time::Duration;

fn full_track(i: usize) -> FullTrack {
  let uri = format!("spotify:track:{i:06}");
  serde_json::from_value(serde_json::json!({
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
    "duration_ms": 180_000,
    "explicit": false,
    "external_ids": {},
    "external_urls": {},
    "href": null,
    "id": uri.rsplit(':').next().unwrap(),
    "is_local": false,
    "is_playable": true,
    "name": format!("Track {i}"),
    "popularity": 50,
    "preview_url": null,
    "track_number": 1,
    "type": "track",
    "uri": uri
  }))
  .unwrap()
}

fn quick() -> bool {
  std::env::var("SPTUNE_BENCH_QUICK").is_ok()
}

fn bench_latency(c: &mut Criterion) {
  let mut group = c.benchmark_group("latency");
  if quick() {
    group.measurement_time(Duration::from_secs(1));
    group.warm_up_time(Duration::from_millis(200));
  }

  // Time-to-first-draw: cold App::default() -> first rendered frame.
  group.bench_function("ttfd_cold", |b| {
    b.iter(|| {
      let app = App::default();
      let mut term = Terminal::new(TestBackend::new(200, 50)).unwrap();
      term.draw(|f| draw_main_layout(f, black_box(&app))).unwrap();
    });
  });

  // Time-to-first-draw: hydrated 585-track playlist -> first rendered frame.
  let tracks: Vec<FullTrack> = (0..585).map(full_track).collect();
  group.bench_function("ttfd_warm_585", |b| {
    b.iter(|| {
      let mut app = App::default();
      app.track_table.tracks = tracks.clone();
      app.track_table.context = Some(TrackTableContext::MyPlaylists);
      app.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);
      let mut term = Terminal::new(TestBackend::new(200, 50)).unwrap();
      term.draw(|f| draw_main_layout(f, black_box(&app))).unwrap();
    });
  });

  // Input-to-frame: optimistic seek preview + immediate redraw (reusing terminal).
  let mut app = App::default();
  app.track_table.tracks = tracks;
  app.track_table.context = Some(TrackTableContext::MyPlaylists);
  app.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);
  let mut term = Terminal::new(TestBackend::new(200, 50)).unwrap();

  group.bench_function("input_to_frame_seek", |b| {
    let mut pos = 10_000u32;
    b.iter(|| {
      pos = (pos + 5_000) % 180_000;
      app.preview_seek(black_box(pos));
      term.draw(|f| draw_main_layout(f, black_box(&app))).unwrap();
    });
  });

  group.bench_function("input_to_frame_scroll", |b| {
    let mut idx = 0usize;
    b.iter(|| {
      idx = (idx + 1) % 585;
      app.track_table.selected_index = black_box(idx);
      term.draw(|f| draw_main_layout(f, black_box(&app))).unwrap();
    });
  });

  group.finish();
}

criterion_group!(benches, bench_latency);
criterion_main!(benches);
