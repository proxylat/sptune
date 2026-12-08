use super::common_key_events;
use crate::{
  app::{ActiveBlock, App},
  event::Key,
};

// When no block is actively selected, just handle regular event
pub fn handler(key: Key, app: &mut App) {
  match key {
    Key::Enter => {
      let current_hovered = app.get_current_route().hovered_block;
      app.set_current_route_state(Some(current_hovered), None);
    }
    k if common_key_events::down_event(k) => match app.get_current_route().hovered_block {
      ActiveBlock::Library => {
        app.set_current_route_state(None, Some(ActiveBlock::MyPlaylists));
      }
      ActiveBlock::ArtistBlock
      | ActiveBlock::AlbumList
      | ActiveBlock::AlbumTracks
      | ActiveBlock::Artists
      | ActiveBlock::Podcasts
      | ActiveBlock::EpisodeTable
      | ActiveBlock::MadeForYou
      | ActiveBlock::MyPlaylists
      | ActiveBlock::RecentlyPlayed
      | ActiveBlock::TrackTable => {
        app.set_current_route_state(None, Some(ActiveBlock::PlayBar));
      }
      // Nothing focused yet (startup): the first arrow enters the library
      // panel, so its selection stays highlighted until the user leaves.
      ActiveBlock::Empty => {
        app.sidebar_latched_block = Some(ActiveBlock::Library);
        app.set_current_route_state(Some(ActiveBlock::Library), Some(ActiveBlock::Library));
      }
      _ => {}
    },
    k if common_key_events::up_event(k) => match app.get_current_route().hovered_block {
      ActiveBlock::MyPlaylists => {
        app.set_current_route_state(None, Some(ActiveBlock::Library));
      }
      ActiveBlock::PlayBar => {
        app.set_current_route_state(None, Some(ActiveBlock::MyPlaylists));
      }
      ActiveBlock::Empty => {
        app.sidebar_latched_block = Some(ActiveBlock::Library);
        app.set_current_route_state(Some(ActiveBlock::Library), Some(ActiveBlock::Library));
      }
      _ => {}
    },
    k if common_key_events::left_event(k) => match app.get_current_route().hovered_block {
      ActiveBlock::ArtistBlock
      | ActiveBlock::AlbumList
      | ActiveBlock::AlbumTracks
      | ActiveBlock::Artists
      | ActiveBlock::Podcasts
      | ActiveBlock::EpisodeTable
      | ActiveBlock::MadeForYou
      | ActiveBlock::RecentlyPlayed
      | ActiveBlock::TrackTable => {
        app.set_current_route_state(None, Some(ActiveBlock::Library));
      }
      _ => {}
    },
    k if common_key_events::right_event(k) => common_key_events::handle_right_event(app),
    _ => (),
  };
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::app::RouteId;

  #[test]
  fn on_enter() {
    let mut app = App::default();

    app.set_current_route_state(Some(ActiveBlock::Empty), Some(ActiveBlock::Library));

    handler(Key::Enter, &mut app);
    let current_route = app.get_current_route();

    assert_eq!(current_route.active_block, ActiveBlock::Library);
    assert_eq!(current_route.hovered_block, ActiveBlock::Library);
  }

  #[test]
  fn on_down_press() {
    let mut app = App::default();

    app.set_current_route_state(Some(ActiveBlock::Empty), Some(ActiveBlock::Library));

    handler(Key::Down, &mut app);
    let current_route = app.get_current_route();

    assert_eq!(current_route.active_block, ActiveBlock::Empty);
    assert_eq!(current_route.hovered_block, ActiveBlock::MyPlaylists);

    // Pressing Down from MyPlaylists moves hover to PlayBar.
    handler(Key::Down, &mut app);
    assert_eq!(app.get_current_route().hovered_block, ActiveBlock::PlayBar);

    // Pressing Down from Empty enters Library.
    app.set_current_route_state(Some(ActiveBlock::Empty), Some(ActiveBlock::Empty));
    handler(Key::Down, &mut app);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Library);
    assert_eq!(app.get_current_route().hovered_block, ActiveBlock::Library);
  }

  #[test]
  fn on_up_press() {
    let mut app = App::default();

    app.set_current_route_state(Some(ActiveBlock::Empty), Some(ActiveBlock::MyPlaylists));

    handler(Key::Up, &mut app);
    let current_route = app.get_current_route();

    assert_eq!(current_route.active_block, ActiveBlock::Empty);
    assert_eq!(current_route.hovered_block, ActiveBlock::Library);
  }

  #[test]
  fn on_left_press() {
    let mut app = App::default();
    app.set_current_route_state(Some(ActiveBlock::Empty), Some(ActiveBlock::AlbumTracks));

    handler(Key::Char('h'), &mut app);
    let current_route = app.get_current_route();
    assert_eq!(current_route.active_block, ActiveBlock::Empty);
    assert_eq!(current_route.hovered_block, ActiveBlock::Library);

    app.set_current_route_state(None, Some(ActiveBlock::TrackTable));
    handler(Key::Char('h'), &mut app);
    let current_route = app.get_current_route();
    assert_eq!(current_route.hovered_block, ActiveBlock::Library);
  }

  #[test]
  fn on_right_press() {
    let mut app = App::default();

    app.set_current_route_state(Some(ActiveBlock::Empty), Some(ActiveBlock::Library));
    app.push_navigation_stack(RouteId::AlbumTracks, ActiveBlock::AlbumTracks);
    handler(Key::Char('l'), &mut app);
    let current_route = app.get_current_route();

    assert_eq!(current_route.active_block, ActiveBlock::AlbumTracks);
    assert_eq!(current_route.hovered_block, ActiveBlock::AlbumTracks);

    app.push_navigation_stack(RouteId::Search, ActiveBlock::Empty);
    app.set_current_route_state(None, Some(ActiveBlock::MyPlaylists));
    handler(Key::Char('l'), &mut app);
    let current_route = app.get_current_route();

    assert_eq!(current_route.active_block, ActiveBlock::SearchResultBlock);
    assert_eq!(current_route.hovered_block, ActiveBlock::SearchResultBlock);

    app.set_current_route_state(None, Some(ActiveBlock::Library));
    app.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);
    handler(Key::Char('l'), &mut app);
    let current_route = app.get_current_route();

    assert_eq!(current_route.active_block, ActiveBlock::TrackTable);
    assert_eq!(current_route.hovered_block, ActiveBlock::TrackTable);

    app.set_current_route_state(None, Some(ActiveBlock::Library));
    app.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);
    handler(Key::Char('l'), &mut app);
    let current_route = app.get_current_route();
    assert_eq!(current_route.active_block, ActiveBlock::TrackTable);
    assert_eq!(current_route.hovered_block, ActiveBlock::TrackTable);
  }
}
