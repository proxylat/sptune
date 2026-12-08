use super::layout;
use super::layout::get_color;
use crate::app::App;
use ratatui::{
  layout::Rect,
  style::{Modifier, Style},
  text::Span,
  widgets::{Block, BorderType, Borders, List, ListItem, ListState},
  Frame,
};
use rspotify::model::PlayableItem;
use unicode_width::UnicodeWidthStr;

pub enum TableId {
  Album,
  AlbumList,
  Artist,
  Podcast,
  Song,
  RecentlyPlayed,
  PodcastEpisodes,
}

#[derive(PartialEq, Clone, Copy)]
/// Selected + hovered row of a list view. Bundles two `Option<usize>`
/// params so list-drawing helpers stay under clippy's argument limit.
pub struct ListSelection {
  pub selected: Option<usize>,
  pub hovered: Option<usize>,
}

/// Selected row, highlight state and scroll offset of a table view.
pub struct TableSelection {
  pub selected: usize,
  pub highlight: (bool, bool),
  pub offset: Option<usize>,
}

#[derive(Default, PartialEq, Clone, Copy)]
pub enum ColumnId {
  #[default]
  None,
  Title,
  Liked,
  Album,
  Artist,
  Length,
  DateAdded,
}

pub struct TableHeader<'a> {
  pub(super) id: TableId,
  pub(super) items: Vec<TableHeaderItem<'a>>,
}

impl TableHeader<'_> {
  pub fn get_index(&self, id: ColumnId) -> Option<usize> {
    self.items.iter().position(|item| item.id == id)
  }
}

#[derive(Default)]
pub struct TableHeaderItem<'a> {
  pub(super) id: ColumnId,
  pub(super) text: &'a str,
  pub(super) width: u16,
}

pub struct TableItem {
  pub(super) id: String,
  pub(super) format: Vec<String>,
}

pub(super) fn load_more_label(base: &str, remaining: Option<usize>) -> String {
  match remaining.filter(|n| *n > 0) {
    Some(n) => format!("{base} ({n} more)"),
    None => base.to_string(),
  }
}

/// Truncate `input` to fit within `max_width` display columns, appending `'…'`
/// when truncated. Returns a borrowed slice when it already fits.
pub(super) fn ellipsize<'a>(input: &'a str, max_width: usize) -> std::borrow::Cow<'a, str> {
  use std::borrow::Cow;
  use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
  if UnicodeWidthStr::width(input) <= max_width {
    return Cow::Borrowed(input);
  }
  if max_width == 0 {
    return Cow::Borrowed("");
  }
  if max_width == 1 {
    return Cow::Borrowed("…");
  }
  let budget = max_width - 1;
  let mut w = 0usize;
  let mut out = String::with_capacity(input.len().min(max_width + 3));
  for c in input.chars() {
    let cw = UnicodeWidthChar::width(c).unwrap_or(0);
    if w + cw > budget {
      break;
    }
    w += cw;
    out.push(c);
  }
  out.push('…');
  Cow::Owned(out)
}

// `count` overflows `viewport`. `offset` is the number of scrolled items
// (view offset, or selected_index - viewport for selection lists). Shared by
// the gear menu, sidebar lists and the track table; the mouse drag arm uses
// the same geometry (see handlers/mouse.rs arm_scrollbar).
pub(super) fn draw_scrollbar(
  f: &mut Frame,
  app: &App,
  rect: Rect,
  count: usize,
  viewport: usize,
  offset: usize,
) {
  if count <= viewport {
    return;
  }
  let track_h = rect.height.saturating_sub(2) as usize;
  let (thumb_top, thumb_len) = layout::scrollbar_geometry(track_h, count, viewport, offset);
  let scrollbar_rect = Rect::new(
    rect.x + rect.width.saturating_sub(2),
    rect.y + 1,
    1,
    track_h as u16,
  );
  let thumb_style = Style::default().fg(app.user_config.theme.playbar_progress);
  let track_style = Style::default().fg(app.user_config.theme.inactive);
  for i in 0..track_h {
    let (symbol, style) = if i >= thumb_top && i < thumb_top + thumb_len {
      ("█", thumb_style)
    } else {
      ("│", track_style)
    };
    f.buffer_mut()
      .set_string(scrollbar_rect.x, scrollbar_rect.y + i as u16, symbol, style);
  }
}

pub(super) fn draw_selectable_list<S>(
  f: &mut Frame,
  app: &App,
  layout_chunk: Rect,
  title: &str,
  items: &[S],
  highlight_state: (bool, bool),
  selection: ListSelection,
) where
  S: std::convert::AsRef<str>,
{
  draw_selectable_list_offset(
    f,
    app,
    layout_chunk,
    (title, items),
    highlight_state,
    selection,
    None,
  );
}

pub(super) fn draw_selectable_list_offset<S>(
  f: &mut Frame,
  app: &App,
  layout_chunk: Rect,
  list_data: (&str, &[S]),
  highlight_state: (bool, bool),
  selection: ListSelection,
  view_offset: Option<usize>,
) where
  S: std::convert::AsRef<str>,
{
  let (title, items) = list_data;
  // Keep the selection visible: render a window that ends at the selection,
  // or use explicit `view_offset` when view-mode scrolling is active.
  let viewport = layout_chunk.height.saturating_sub(2) as usize;
  let offset = match view_offset {
    Some(o) => o.min(items.len().saturating_sub(viewport)),
    None => match selection.selected {
      Some(selected) => selected.saturating_sub(viewport),
      None => 0,
    },
  };
  let mut state = ListState::default();
  state.select(
    selection
      .selected
      .and_then(|s| (s >= offset && s < offset + viewport).then_some(s - offset)),
  );

  // Only build the visible window of rows (selection-anchored via `offset`),
  // not the whole list every frame — playlist/song lists can be very long and
  // ratatui only ever draws the viewport anyway. Cap to `viewport` rows.
  let lst_items: Vec<ListItem> = items
    .iter()
    .enumerate()
    .skip(offset)
    .take(viewport)
    .map(|(i, item)| {
      let is_load_more =
        i == items.len().saturating_sub(1) && item.as_ref().trim_start().starts_with("Load more");
      // Graceful truncation: keep the head + "..." so long labels never get cut
      // mid-word by the list's hard edge. Inner width = bordered chunk minus 1.
      let max_len = app.user_config.behavior.max_display_length as usize;
      let mut inner_w = layout_chunk.width.saturating_sub(1) as usize;
      if title == "Playlists" {
        inner_w = (inner_w / 2).max(10);
      }
      let fit = ellipsize(
        item.as_ref(),
        if max_len > 0 {
          inner_w.min(max_len)
        } else {
          inner_w
        },
      );
      let is_hovered = app.user_config.behavior.enable_animations
        && selection.hovered == Some(i)
        && selection.selected != Some(i);
      let item = if is_load_more {
        ListItem::new(Span::styled(
          fit.clone(),
          Style::default()
            .fg(app.user_config.theme.load_more)
            .add_modifier(Modifier::BOLD | Modifier::ITALIC),
        ))
      } else if is_hovered {
        let w = UnicodeWidthStr::width(fit.as_ref());
        let pad = inner_w.saturating_sub(w);
        let t = app.user_config.theme;
        ListItem::new(Span::styled(
          format!("{}{}", fit, " ".repeat(pad)),
          Style::default().fg(t.text).bg(t.hovered),
        ))
      } else {
        ListItem::new(Span::raw(fit))
      };
      item
    })
    .collect();

  // Only the focused panel highlights its selected row; an unfocused panel
  // shows its rows in the neutral text color (ratatui otherwise always
  // applies the highlight style to the selected row).
  let focused = highlight_state.0 || highlight_state.1;
  let list = List::new(lst_items)
    .block(
      Block::default()
        .title(Span::styled(
          title,
          get_color(highlight_state, app.user_config.theme),
        ))
        .borders(Borders::ALL)
        .border_type(if app.user_config.terminal.unicode_borders {
          BorderType::Rounded
        } else {
          BorderType::Plain
        })
        .border_style(get_color(highlight_state, app.user_config.theme)),
    )
    .style(Style::default().fg(app.user_config.theme.text))
    .highlight_style(if focused {
      get_color(highlight_state, app.user_config.theme).add_modifier(Modifier::BOLD)
    } else {
      Style::default().fg(app.user_config.theme.text)
    });
  f.render_stateful_widget(list, layout_chunk, &mut state);

  // website-style scrollbar just inside the right border, only when the list overflows
  draw_scrollbar(f, app, layout_chunk, items.len(), viewport, offset);
}

pub(super) fn draw_table(
  f: &mut Frame,
  app: &App,
  layout_chunk: Rect,
  table_layout: (&str, &TableHeader), // (title, header colums)
  items: &[TableItem], // The nested vector must have the same length as the `header_columns`
  selection: TableSelection,
) {
  draw_table_with_subtitles(f, app, layout_chunk, table_layout, items, selection, &[]);
}

pub(super) fn draw_table_with_subtitles(
  f: &mut Frame,
  app: &App,
  layout_chunk: Rect,
  table_layout: (&str, &TableHeader),
  items: &[TableItem],
  selection: TableSelection,
  sub_titles: &[String],
) -> (u16, usize, usize, usize) {
  let cover_mode = matches!(table_layout.1.id, TableId::Song)
    && app.user_config.behavior.experimental_playlist_covers;
  let (header_off, _, viewport) =
    crate::layout::table_row_metrics(layout_chunk.height.saturating_sub(2), cover_mode);
  let offset = match selection.offset {
    Some(scrolled) => scrolled.min(items.len().saturating_sub(viewport)),
    None => selection
      .selected
      .checked_sub(viewport)
      .map(|o| o + 1)
      .unwrap_or(0)
      .min(items.len().saturating_sub(viewport)),
  };
  let end = offset.saturating_add(viewport).min(items.len());
  let visible = items.get(offset..end).unwrap_or(&[]);
  let visible_subs = sub_titles.get(offset..end).unwrap_or(&[]);
  draw_table_window_with_subtitles(
    f,
    app,
    layout_chunk,
    table_layout,
    (visible, visible_subs),
    (items.len(), offset),
    selection,
  );
  (header_off, offset, viewport, end.saturating_sub(offset))
}

pub(super) fn draw_table_window_with_subtitles(
  f: &mut Frame,
  app: &App,
  layout_chunk: Rect,
  table_layout: (&str, &TableHeader),
  rows: (&[TableItem], &[String]),
  window: (usize, usize),
  selection: TableSelection,
) {
  let (visible_items, sub_titles) = rows;
  let (total_items, offset) = window;
  let selected_style =
    get_color(selection.highlight, app.user_config.theme).add_modifier(Modifier::BOLD);

  let playing_id: Option<String> = app
    .current_playback_context
    .as_ref()
    .and_then(|ctx| ctx.item.as_ref())
    .and_then(|item| match item {
      PlayableItem::Track(track) => track.id.as_ref().map(|id| id.to_string()),
      PlayableItem::Episode(episode) => Some(episode.id.to_string()),
      _ => None,
    });

  let track_playing_offset_index = playing_id
    .as_deref()
    .and_then(|pid| visible_items.iter().position(|item| item.id == pid));

  let (title, header) = table_layout;
  let cover_mode =
    matches!(header.id, TableId::Song) && app.user_config.behavior.experimental_playlist_covers;
  let left_pad: u16 = if cover_mode { 8 } else { 0 };
  let title_gap = " ".repeat(crate::layout::NUMBER_TO_TITLE_GAP as usize);
  let dim = Style::default()
    .fg(app.user_config.theme.inactive)
    .add_modifier(Modifier::DIM);

  let block = Block::default()
    .borders(Borders::ALL)
    .border_type(if app.user_config.terminal.unicode_borders {
      BorderType::Rounded
    } else {
      BorderType::Plain
    })
    .style(Style::default().fg(app.user_config.theme.text))
    .title(Span::styled(
      title,
      get_color(selection.highlight, app.user_config.theme),
    ))
    .border_style(get_color(selection.highlight, app.user_config.theme));
  let inner = block.inner(layout_chunk);
  f.render_widget(block, layout_chunk);

  let (header_off, row_step, viewport) = crate::layout::table_row_metrics(inner.height, cover_mode);

  if inner.width == 0 || inner.height == 0 {
    draw_scrollbar(f, app, layout_chunk, total_items, viewport, offset);
    return;
  }

  let buf = f.buffer_mut();
  let right_edge = inner.x + inner.width;
  let header_y = inner.y + header_off;
  let body_y = header_y + 1;
  let header_style = Style::default()
    .fg(app.user_config.theme.header)
    .add_modifier(Modifier::BOLD);
  let text_style = Style::default().fg(app.user_config.theme.text);
  let hover_bg = Style::default().bg(app.user_config.theme.hovered);
  let max_len = app.user_config.behavior.max_display_length as usize;

  // Header row (header_y)
  let mut col_x = inner.x + left_pad;
  for h in &header.items {
    if col_x >= right_edge {
      break;
    }
    let avail = (right_edge - col_x).min(h.width) as usize;
    if matches!(h.id, ColumnId::Liked | ColumnId::None) {
      let w = UnicodeWidthStr::width(h.text);
      let pad = (h.width as usize).saturating_sub(w);
      let start_x = col_x.saturating_add(pad as u16);
      if start_x < right_edge {
        buf.set_stringn(
          start_x,
          header_y,
          h.text,
          (right_edge - start_x) as usize,
          header_style,
        );
      }
    } else if matches!(h.id, ColumnId::Length) {
      let w = UnicodeWidthStr::width(h.text);
      let pad = avail.saturating_sub(w + 2);
      let start_x = col_x.saturating_add(pad as u16);
      if start_x < right_edge {
        buf.set_stringn(
          start_x,
          header_y,
          h.text,
          (right_edge - start_x) as usize,
          header_style,
        );
      }
    } else if matches!(h.id, ColumnId::Title) {
      let gap = title_gap.len().min(avail);
      if gap > 0 {
        buf.set_stringn(col_x, header_y, &title_gap, gap, header_style);
      }
      if avail > gap {
        buf.set_stringn(
          col_x + gap as u16,
          header_y,
          h.text,
          avail - gap,
          header_style,
        );
      }
    } else {
      buf.set_stringn(col_x, header_y, h.text, avail, header_style);
    }
    col_x = col_x.saturating_add(h.width);
  }

  // Visible body rows (body_y ..)
  let body_rows = inner.y.saturating_add(inner.height).saturating_sub(body_y);
  let body_height = viewport.min(visible_items.len());
  for (i, item) in visible_items.iter().take(body_height).enumerate() {
    let row_top = if cover_mode {
      crate::layout::cover_row_y(body_y, body_rows, viewport, i)
    } else {
      body_y + (i as u16) * row_step
    };
    let row_y = if cover_mode { row_top + 1 } else { row_top };
    if row_y >= inner.y + inner.height {
      break;
    }
    let mut style = text_style;
    let mut playing_title_override: Option<String> = None;

    match header.id {
      TableId::Song | TableId::RecentlyPlayed | TableId::Album | TableId::PodcastEpisodes => {
        if let Some(title_idx) = header.get_index(ColumnId::Title) {
          if track_playing_offset_index == Some(i) {
            playing_title_override = Some(format!("▶ {}", item.format[title_idx]));
            style = Style::default()
              .fg(app.user_config.theme.active)
              .add_modifier(Modifier::BOLD);
          }
        }
      }
      _ => {}
    }

    if offset + i == total_items.saturating_sub(1) && item.id.is_empty() {
      style = Style::default()
        .fg(app.user_config.theme.load_more)
        .add_modifier(Modifier::BOLD | Modifier::ITALIC);
    }

    let is_hovered = app.user_config.behavior.enable_animations
      && app.hovered_list_index == Some(offset + i)
      && !(app.selection_engaged && selection.selected == offset + i);

    if app.selection_engaged && Some(i) == selection.selected.checked_sub(offset) {
      style = selected_style;
    }

    if style != text_style {
      buf.set_style(
        Rect::new(
          inner.x + left_pad,
          row_y,
          inner.width.saturating_sub(left_pad),
          1,
        ),
        style,
      );
    }

    let title_col_idx = header.get_index(ColumnId::Title);
    let mut title_draw_x: Option<(u16, usize)> = None;
    let mut col_x = inner.x + left_pad;
    for (idx, raw_text) in item.format.iter().enumerate() {
      if col_x >= right_edge {
        break;
      }
      let Some(h) = header.items.get(idx) else {
        break;
      };
      let col_w = h.width as usize;
      let avail = (right_edge - col_x).min(h.width) as usize;
      if Some(idx) == title_col_idx {
        let gap = title_gap.len().min(avail);
        title_draw_x = Some((col_x + gap as u16, avail.saturating_sub(gap)));
      }
      let col_id = h.id;
      let text = if Some(idx) == title_col_idx {
        playing_title_override.as_deref().unwrap_or(raw_text)
      } else {
        raw_text.as_str()
      };
      let col_width = col_w.saturating_sub(1);
      let effective_width =
        if max_len > 0 && matches!(col_id, ColumnId::Title | ColumnId::Artist | ColumnId::Album) {
          col_width.min(max_len)
        } else {
          col_width
        };
      let padded: std::borrow::Cow<'_, str> = if matches!(col_id, ColumnId::Title) {
        std::borrow::Cow::Owned(format!("{}{}", title_gap, text))
      } else {
        std::borrow::Cow::Borrowed(text)
      };
      let fit = if matches!(col_id, ColumnId::Liked) || col_w <= 4 {
        padded
      } else {
        match ellipsize(&padded, effective_width) {
          std::borrow::Cow::Borrowed(_) => padded,
          std::borrow::Cow::Owned(s) => std::borrow::Cow::Owned(s),
        }
      };
      let is_secondary = matches!(
        col_id,
        ColumnId::Artist | ColumnId::Album | ColumnId::DateAdded | ColumnId::Length
      );
      let base_style = if is_secondary {
        style.patch(dim)
      } else {
        style
      };
      if is_hovered && !matches!(col_id, ColumnId::None) {
        if matches!(col_id, ColumnId::Liked) {
          let trimmed = fit.trim_start();
          let leading = fit.len().saturating_sub(trimmed.len());
          let h_rect = Rect::new(
            col_x.saturating_add(leading as u16),
            row_y,
            (avail.saturating_sub(leading)) as u16,
            1,
          );
          buf.set_style(h_rect, base_style.patch(hover_bg));
          buf.set_stringn(col_x, row_y, fit.as_ref(), avail, base_style);
        } else {
          buf.set_style(
            Rect::new(col_x, row_y, avail as u16, 1),
            base_style.patch(hover_bg),
          );
          buf.set_stringn(
            col_x,
            row_y,
            fit.as_ref(),
            avail,
            base_style.patch(hover_bg),
          );
        }
      } else if matches!(col_id, ColumnId::Length) {
        let w = UnicodeWidthStr::width(fit.as_ref());
        let pad = avail.saturating_sub(w + 2);
        let draw_style = if is_hovered {
          buf.set_style(
            Rect::new(col_x, row_y, avail as u16, 1),
            base_style.patch(hover_bg),
          );
          base_style.patch(hover_bg)
        } else {
          base_style
        };
        let start_x = col_x.saturating_add(pad as u16);
        if start_x < right_edge {
          buf.set_stringn(
            start_x,
            row_y,
            fit.as_ref(),
            (right_edge - start_x) as usize,
            draw_style,
          );
        }
      } else {
        buf.set_stringn(col_x, row_y, fit.as_ref(), avail, base_style);
      }
      col_x = col_x.saturating_add(h.width);
    }
    if cover_mode {
      if let (Some(sub), Some((tx, t_avail))) = (sub_titles.get(i), title_draw_x) {
        if !sub.is_empty() && row_y + 1 < inner.y + inner.height && t_avail > 1 {
          let fit_sub = ellipsize(sub, t_avail.saturating_sub(1));
          let sub_style = if is_hovered { dim.patch(hover_bg) } else { dim };
          buf.set_stringn(tx, row_y + 1, fit_sub.as_ref(), t_avail, sub_style);
        }
      }
    }
  }

  // website-style scrollbar just inside the right border, only when the list overflows
  draw_scrollbar(f, app, layout_chunk, total_items, viewport, offset);
}
