use super::common_key_events;
use crate::{app::App, backend::IoEvent, event::Key};
use rspotify::model::PlayableItem;
use rspotify::prelude::Id;

pub fn handler(key: Key, app: &mut App) {
  let recent_count = app
    .recently_played
    .result
    .as_ref()
    .map(|r| r.items.len().min(5))
    .unwrap_or(0);
  let total_rows = recent_count + app.queue_items.len();
  match key {
    k if common_key_events::left_event(k) => common_key_events::handle_left_event(app),
    k if common_key_events::down_event(k) => {
      if total_rows > 0 {
        let next = (app.queue_selected_index + 1) % total_rows;
        app.queue_selected_index = next;
      }
    }
    k if common_key_events::up_event(k) => {
      if total_rows > 0 {
        let next = if app.queue_selected_index == 0 {
          total_rows - 1
        } else {
          app.queue_selected_index - 1
        };
        app.queue_selected_index = next;
      }
    }
    k if Some(k) == app.user_config.keys.refresh => {
      app.dispatch(IoEvent::GetQueue);
    }
    Key::Enter => {
      let sel = app.queue_selected_index;
      if sel < recent_count {
        if let Some(recent) = &app.recently_played.result {
          if let Some(hist) = recent.items.iter().take(5).rev().nth(sel) {
            let track = hist.track.clone();
            if let Some(uri) = track.id.as_ref().map(|id| id.uri()) {
              app.play_track_optimistic(track);
              app.dispatch(IoEvent::StartPlayback(None, Some(vec![uri]), Some(0)));
            }
          }
        }
      } else if let Some(item) = app.queue_items.get(sel - recent_count) {
        let uri = match item {
          PlayableItem::Track(t) => {
            let u = t.id.as_ref().map(|id| id.uri());
            app.play_track_optimistic(t.clone());
            u
          }
          PlayableItem::Episode(e) => Some(e.id.uri()),
          PlayableItem::Unknown(_) => None,
        };
        if let Some(uri) = uri {
          app.dispatch(IoEvent::StartPlayback(None, Some(vec![uri]), Some(0)));
        }
      }
    }
    _ => {}
  }
}
