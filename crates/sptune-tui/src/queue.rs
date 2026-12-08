use super::layout::{create_artist_string, song_table_columns, SongColumnFlags};
use super::tables::{draw_song_row_covers, song_row_cells, track_index_cell, CoverSlot};
use super::widgets::{
  draw_table_with_subtitles, ColumnId, TableHeader, TableHeaderItem, TableId, TableItem,
  TableSelection,
};
use crate::app::{ActiveBlock, App};
use ratatui::{layout::Rect, Frame};
use rspotify::model::PlayableItem;

pub(super) fn draw_queue_table(f: &mut Frame, app: &App, layout_chunk: Rect) {
  let b = &app.user_config.behavior;
  let covers = b.experimental_playlist_covers;
  let left_pad: u16 = if covers { 8 } else { 0 };
  let mut col_flags = SongColumnFlags::for_view(b, false, false, false);
  if covers {
    col_flags.show_artist = false;
  }
  let columns = song_table_columns(layout_chunk.width.saturating_sub(2 + left_pad), col_flags);
  let header = TableHeader {
    id: TableId::Song,
    items: columns
      .iter()
      .map(|(column, _, width)| TableHeaderItem {
        id: *column,
        text: match column {
          ColumnId::Title => "Title",
          ColumnId::Artist => "Artist",
          ColumnId::Album => "Album",
          ColumnId::Length => "Length",
          ColumnId::Liked => "#",
          _ => "",
        },
        width: *width,
      })
      .collect(),
  };

  let current_route = app.get_current_route();
  let highlight_state = (
    current_route.active_block == ActiveBlock::Queue,
    current_route.hovered_block == ActiveBlock::Queue,
  );

  let mut items: Vec<TableItem> = Vec::new();
  let mut sub_titles: Vec<String> = Vec::new();
  let mut cover_slots: Vec<CoverSlot> = Vec::new();
  // Prepend up to 5 dimmed recently-played tracks above Up Next.
  if let Some(recent) = &app.recently_played.result {
    for hist in recent.items.iter().take(5).rev() {
      let t = &hist.track;
      let track_id = t.id.as_ref().map(|id| id.to_string());
      let artist_str = create_artist_string(&t.artists);
      let mut cells = song_row_cells(
        &t.name,
        &artist_str,
        &t.album.name,
        "",
        t.duration.num_milliseconds() as u128,
        false,
        b,
      );
      cells[0] = " ·  ".to_string();
      items.push(TableItem {
        id: track_id.unwrap_or_default(),
        format: cells,
      });
      if covers {
        sub_titles.push(artist_str);
        cover_slots.push(CoverSlot::Track(crate::cover_art::pick_thumb_url(
          &t.album.images,
        )));
      }
    }
  }
  items.extend(
    app
      .queue_items
      .iter()
      .enumerate()
      .map(|(idx, item)| match item {
        PlayableItem::Track(t) => {
          let track_id = t.id.as_ref().map(|id| id.to_string());
          let title = if t.explicit {
            format!("🅴 {}", t.name)
          } else {
            t.name.clone()
          };
          let artist_str = create_artist_string(&t.artists);
          let mut cells = song_row_cells(
            &title,
            &artist_str,
            &t.album.name,
            "",
            t.duration.num_milliseconds() as u128,
            false,
            b,
          );
          cells[0] = track_index_cell(app, &track_id, idx + 1);
          if covers {
            sub_titles.push(artist_str);
            cover_slots.push(CoverSlot::Track(crate::cover_art::pick_thumb_url(
              &t.album.images,
            )));
          }
          TableItem {
            id: track_id.unwrap_or_default(),
            format: cells,
          }
        }
        PlayableItem::Episode(e) => {
          let mut cells = song_row_cells(
            &e.name,
            &e.show.name,
            "",
            "",
            e.duration.num_milliseconds() as u128,
            false,
            b,
          );
          cells[0] = format!("{:>2}  ", idx + 1);
          if covers {
            sub_titles.push(e.show.name.clone());
            cover_slots.push(CoverSlot::Track(crate::cover_art::pick_thumb_url(
              &e.images,
            )));
          }
          TableItem {
            id: e.id.to_string(),
            format: cells,
          }
        }
        PlayableItem::Unknown(_) => {
          if covers {
            sub_titles.push(String::new());
            cover_slots.push(CoverSlot::Track(None));
          }
          TableItem {
            id: String::new(),
            format: vec![format!("{:>2}  ", idx + 1), "Unknown".to_string()],
          }
        }
      }),
  );

  let queue_title = app
    .playlist_view
    .as_ref()
    .filter(|(name, _)| !name.is_empty())
    .map(|(name, _)| format!("UP NEXT · {name}"))
    .unwrap_or_else(|| "UP NEXT".to_string());

  let (header_off, offset, viewport, visible_rows) = draw_table_with_subtitles(
    f,
    app,
    layout_chunk,
    (&queue_title, &header),
    &items,
    TableSelection {
      selected: app.queue_selected_index,
      highlight: highlight_state,
      offset: None,
    },
    &sub_titles,
  );
  if covers {
    let end = offset.saturating_add(visible_rows).min(cover_slots.len());
    let slots = cover_slots.get(offset..end).unwrap_or(&[]);
    draw_song_row_covers(f, app, layout_chunk, header_off, viewport, slots);
  }
}
