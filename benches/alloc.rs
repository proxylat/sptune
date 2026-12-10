use ratatui::{backend::TestBackend, Terminal};
use rspotify::model::FullTrack;
use sptune::app::{ActiveBlock, App, RouteId, TrackTableContext};
use sptune::tui::draw_main_layout;
use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};

struct CountingAlloc;

static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);

// SAFETY: Delegates all allocation and deallocation directly to `std::alloc::System`
// while recording counts in lock-free atomics.
unsafe impl GlobalAlloc for CountingAlloc {
  unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
    ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
    ALLOC_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
    System.alloc(layout)
  }

  unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
    System.dealloc(ptr, layout);
  }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

fn measure<F: FnMut()>(name: &str, iters: usize, mut f: F) {
  // Warm up caches/buffers before counting steady-state allocations.
  f();
  ALLOC_COUNT.store(0, Ordering::SeqCst);
  ALLOC_BYTES.store(0, Ordering::SeqCst);
  for _ in 0..iters {
    f();
  }
  let count = ALLOC_COUNT.load(Ordering::SeqCst) / iters;
  let bytes = ALLOC_BYTES.load(Ordering::SeqCst) / iters;
  println!("[PERF_METRIC] {{\"suite\":\"alloc\",\"name\":\"{name}_count\",\"value\":{count}}}");
  println!("[PERF_METRIC] {{\"suite\":\"alloc\",\"name\":\"{name}_bytes\",\"value\":{bytes}}}");
}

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

fn main() {
  let mut app = App::default();
  app.track_table.tracks = (0..585).map(full_track).collect();
  app.track_table.context = Some(TrackTableContext::MyPlaylists);
  app.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);

  let mut term = Terminal::new(TestBackend::new(200, 50)).unwrap();

  measure("draw_track_table_585", 20, || {
    term.draw(|f| draw_main_layout(f, black_box(&app))).unwrap();
  });

  let mut idle_app = App::default();
  measure("update_on_tick_idle", 100, || {
    black_box(idle_app.update_on_tick());
  });
}
