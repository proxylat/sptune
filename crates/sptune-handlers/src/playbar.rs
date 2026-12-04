use super::original_track_id;
use crate::app::{ActiveBlock, App};
use super::{common_key_events,
};
use crate::backend::IoEvent;
use crate::event::Key;
use rspotify::model::{context::CurrentPlaybackContext, PlayableItem};

pub fn handler(key: Key, app: &mut App) {
  match key {
    k if common_key_events::up_event(k) => {
      app.set_current_route_state(Some(ActiveBlock::Empty), Some(ActiveBlock::MyPlaylists));
    }
    Key::Left => app.seek_backwards(),
    Key::Right => app.seek_forwards(),
    Key::Char('s') => {
      if let Some(CurrentPlaybackContext {
        item: Some(item), ..
      }) = app.current_playback_context.to_owned()
      {
        match item {
          PlayableItem::Track(track) => {
            // Relinking: save/remove by original id, not the relinked one.
            let id = original_track_id(&track);
            if !id.is_empty() {
              app.dispatch(IoEvent::ToggleSaveTrack(id));
            }
          }
          PlayableItem::Episode(episode) => {
            app.dispatch(IoEvent::ToggleSaveTrack(episode.id.to_string()));
          }
          _ => {}
        };
      };
    }
    _ => {}
  };
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn on_left_press() {
    let mut app = App::default();
    app.set_current_route_state(Some(ActiveBlock::PlayBar), Some(ActiveBlock::PlayBar));

    handler(Key::Up, &mut app);
    let current_route = app.get_current_route();
    assert_eq!(current_route.active_block, ActiveBlock::Empty);
    assert_eq!(current_route.hovered_block, ActiveBlock::MyPlaylists);
  }
}
