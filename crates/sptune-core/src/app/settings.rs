use super::*;

impl App {
  pub fn toggle_setting(&mut self, index: usize) {
    match index {
      0 => {
        self.user_config.theme.background = match self.user_config.theme.background {
          Color::Rgb(0, 0, 0) => Color::Reset,
          _ => Color::Rgb(0, 0, 0),
        };
      }
      1 => {
        self.show_library = !self.show_library;
        self.clamp_library_selection();
      }
      2 => {
        self.show_playlists = !self.show_playlists;
        if let Some(playlists) = &self.playlists {
          let max = playlists.items.len().saturating_sub(1);
          if let Some(index) = self.selected_playlist_index {
            self.selected_playlist_index = Some(index.min(max));
          }
        }
      }
      4 => {
        self.user_config.behavior.enable_mouse = !self.user_config.behavior.enable_mouse;
        self.user_config.terminal.enable_mouse = self.user_config.behavior.enable_mouse;
      }
      5 => {
        let presets = theme_presets();
        self.theme_preset_index = match self.theme_preset_index {
          Some(i) if i + 1 < presets.len() => Some(i + 1),
          Some(_) => None,
          None => Some(0),
        };
        self.user_config.theme = match self.theme_preset_index {
          Some(i) => presets[i].1,
          None => self.config_theme,
        };
        if !self.user_config.terminal.truecolor {
          self.user_config.theme = self.user_config.theme.downgraded();
        }
      }
      6 => {
        self.user_config.behavior.seek_by_typing = !self.user_config.behavior.seek_by_typing;
      }
      7 => {}
      8 => {
        self.dev_view = !self.dev_view;
      }
      9 => {
        self.user_config.behavior.show_album_column = !self.user_config.behavior.show_album_column;
      }
      10 => {
        self.user_config.behavior.show_artist_column =
          !self.user_config.behavior.show_artist_column;
      }
      11 => {
        self.user_config.behavior.show_length_column =
          !self.user_config.behavior.show_length_column;
      }
      12 => {
        self.user_config.behavior.show_date_added_column =
          !self.user_config.behavior.show_date_added_column;
      }
      13 => {
        self.user_config.behavior.enable_add_to_playlist =
          !self.user_config.behavior.enable_add_to_playlist;
      }
      14 => {
        self.user_config.behavior.enable_remove_from_playlist =
          !self.user_config.behavior.enable_remove_from_playlist;
      }
      15 => {
        self.user_config.behavior.max_display_length =
          match self.user_config.behavior.max_display_length {
            0 => 15,
            15 => 20,
            20 => 25,
            25 => 30,
            30 => 40,
            40 => 50,
            _ => 0,
          };
      }
      16 => {
        self.user_config.behavior.enable_animations = !self.user_config.behavior.enable_animations;
      }
      17 => {
        self.dispatch(IoEvent::CleanCache);
      }
      18 => {
        self.user_config.spotify.auto_launch = !self.user_config.spotify.auto_launch;
      }
      19 => {
        self.user_config.spotify.use_chromium_flags = !self.user_config.spotify.use_chromium_flags;
      }
      20 => {
        self.user_config.spotify.suspend_children = !self.user_config.spotify.suspend_children;
        self.processes_suspended = self.user_config.spotify.suspend_children;
        self.suspend_paused = false;
        self.dispatch(IoEvent::ToggleProcessSuspend);
      }
      21 => {
        self.user_config.spotify.trim_working_set = !self.user_config.spotify.trim_working_set;
      }
      22 => {
        self.user_config.spotify.memory_limit_mb = if self.user_config.spotify.memory_limit_mb == 0
        {
          150
        } else {
          0
        };
      }
      23 => {
        self.show_process_suspend = !self.show_process_suspend;
      }
      24 => {
        // Playback poll cadence while playing.
        self.user_config.behavior.playback_poll_secs =
          match self.user_config.behavior.playback_poll_secs {
            1 => 2,
            2 => 5,
            5 => 10,
            10 => 15,
            15 => 30,
            _ => 1,
          };
      }
      25 => {
        self.desktop_notifications = !self.desktop_notifications;
      }
      26 => {
        self.user_config.soloist.keep_running = !self.user_config.soloist.keep_running;
      }
      27 => {
        self.user_config.behavior.volume_increment =
          match self.user_config.behavior.volume_increment {
            1 => 2,
            2 => 5,
            5 => 10,
            _ => 1,
          };
      }
      28 => {
        self.user_config.soloist.enabled = !self.user_config.soloist.enabled;
        if !self.user_config.soloist.enabled && !self.user_config.soloist.keep_running {
          crate::platform::soloist::kill_spawned();
        }
      }
      29 => {
        self.user_config.behavior.experimental_playlist_covers =
          !self.user_config.behavior.experimental_playlist_covers;
      }
      30 => {
        self.user_config.behavior.pause_on_unfocus = !self.user_config.behavior.pause_on_unfocus;
        if !self.user_config.behavior.pause_on_unfocus {
          self.terminal_focused = true;
        }
      }
      31 => {
        self.user_config.behavior.enable_lyrics = !self.user_config.behavior.enable_lyrics;
        if !self.user_config.behavior.enable_lyrics {
          self.lyrics = None;
        }
      }
      32 => {
        self.user_config.behavior.enable_external_metadata =
          !self.user_config.behavior.enable_external_metadata;
        if !self.user_config.behavior.enable_external_metadata {
          self.track_meta = None;
        }
      }
      _ => {}
    }
  }
}
