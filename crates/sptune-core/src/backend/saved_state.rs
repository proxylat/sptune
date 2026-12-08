use super::*;

/// Last session's playback state + structured settings, persisted so a restart
/// picks up where the previous session left off.
#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedState {
  #[serde(skip_serializing_if = "Option::is_none")]
  pub volume: Option<u8>,
  /// Track URI + progress for Resume Last Listening (restores paused view,
  /// never auto-starts playback).
  #[serde(skip_serializing_if = "Option::is_none")]
  pub last_played_track: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub last_played_progress_ms: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub shuffle: Option<bool>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub repeat: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub track_sort: Option<(String, bool)>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub playlist_sorts: Option<std::collections::HashMap<String, (String, bool)>>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub made_for_you_custom: Option<Vec<(String, String)>>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub behavior: Option<crate::user_config::BehaviorConfig>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub spotify: Option<crate::user_config::SpotifyConfig>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub soloist: Option<crate::user_config::SoloistConfig>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub ui: Option<crate::app::UiState>,
}

impl SavedState {
  fn file_path() -> Option<PathBuf> {
    dirs::home_dir().map(|home| home.join(".config").join("sptune").join("state.json"))
  }

  /// Full snapshot for the single exit-time save: playback state (volume,
  /// shuffle, repeat, last track) plus every settings/UI field. Nothing is
  /// written to disk during the session — sptune saves once, on exit.
  pub fn snapshot_from_app(app: &App) -> SavedState {
    let mut volume = None;
    let mut shuffle = None;
    let mut repeat = None;
    let mut last_played_track = None;
    let mut last_played_progress_ms = None;
    if let Some(context) = &app.current_playback_context {
      volume = context.device.volume_percent.map(|v| v as u8);
      shuffle = Some(context.shuffle_state);
      repeat = Some(
        match context.repeat_state {
          RepeatState::Off => "off",
          RepeatState::Context => "context",
          RepeatState::Track => "track",
        }
        .to_string(),
      );
      last_played_track = match &context.item {
        Some(PlayableItem::Track(track)) => track.id.as_ref().map(|id| id.uri()),
        _ => None,
      };
      if last_played_track.is_some() {
        last_played_progress_ms = Some(app.song_progress_ms as u64);
      }
    }
    let track_sort = app
      .track_table_sort
      .map(|(column, desc)| (sort_column_name(column).to_string(), desc));
    SavedState {
      volume,
      last_played_track,
      last_played_progress_ms,
      shuffle,
      repeat,
      track_sort,
      playlist_sorts: (!app.playlist_sorts.is_empty()).then(|| {
        app
          .playlist_sorts
          .iter()
          .map(|(k, (col, desc))| (k.clone(), (sort_column_name(*col).to_string(), *desc)))
          .collect()
      }),
      made_for_you_custom: Some(app.made_for_you_custom.clone()),
      behavior: Some(app.user_config.behavior.clone()),
      spotify: Some(app.user_config.spotify.clone()),
      soloist: Some(app.user_config.soloist.clone()),
      ui: Some(crate::app::UiState::from_app(app)),
    }
  }

  pub fn load() -> Option<SavedState> {
    let path = SavedState::file_path()?;
    let contents = fs::read_to_string(path).ok()?;
    serde_json::from_str(&contents).ok()
  }

  pub fn save(&self) {
    let Some(path) = SavedState::file_path() else {
      return;
    };
    if let Some(dir) = path.parent() {
      let _ = fs::create_dir_all(dir);
    }
    let mut root = fs::read_to_string(&path)
      .ok()
      .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
      .unwrap_or_else(|| serde_json::json!({}));
    if let (Some(obj), Ok(serde_json::Value::Object(updates))) =
      (root.as_object_mut(), serde_json::to_value(self))
    {
      for (k, v) in updates {
        obj.insert(k, v);
      }
    }
    let _ = fs::write(path, root.to_string());
  }
}

fn sort_column_name(column: TrackSortColumn) -> &'static str {
  match column {
    TrackSortColumn::Title => "title",
    TrackSortColumn::Artist => "artist",
    TrackSortColumn::Album => "album",
    TrackSortColumn::Length => "length",
    TrackSortColumn::DateAdded => "date_added",
  }
}

pub fn sort_column_from_name(name: &str) -> Option<TrackSortColumn> {
  match name {
    "title" => Some(TrackSortColumn::Title),
    "artist" => Some(TrackSortColumn::Artist),
    "album" => Some(TrackSortColumn::Album),
    "length" => Some(TrackSortColumn::Length),
    "date_added" => Some(TrackSortColumn::DateAdded),
    _ => None,
  }
}
