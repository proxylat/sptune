use super::layout;
use super::layout::get_color;
use super::widgets::{
  draw_scrollbar, draw_selectable_list, draw_selectable_list_offset, ellipsize, ListSelection,
};
use crate::app::{visible_library_options, ActiveBlock, App};
use ratatui::{
  layout::Rect,
  style::{Modifier, Style},
  text::Span,
  widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph},
  Frame,
};
use rspotify::prelude::Id;
use std::time::Instant;
use unicode_width::UnicodeWidthStr;

pub fn draw_library_block(f: &mut Frame, app: &App, layout_chunk: Rect) {
  let current_route = app.get_current_route();
  let highlight_state = (
    current_route.active_block == ActiveBlock::Library
      || app.sidebar_latched_block == Some(ActiveBlock::Library),
    current_route.hovered_block == ActiveBlock::Library,
  );
  let visible = visible_library_options(&app.hidden_library_sections);
  let (title, items): (String, Vec<String>) = if app.sidebar_minimized {
    // Minimized: single-letter glyphs so each row fits the narrow column.
    let glyphs = visible
      .iter()
      .map(|name| {
        name
          .chars()
          .next()
          .map(|c| c.to_string())
          .unwrap_or_default()
      })
      .collect();
    (crate::layout::SIDEBAR_TOGGLE_GLYPH.to_string(), glyphs)
  } else {
    (
      crate::app::library_block_title(app),
      visible.iter().map(|s| s.to_string()).collect(),
    )
  };
  draw_selectable_list(
    f,
    app,
    layout_chunk,
    &title,
    &items,
    highlight_state,
    ListSelection {
      selected: Some(
        app
          .library
          .selected_index
          .min(items.len().saturating_sub(1)),
      ),
      hovered: app.hovered_library_index,
    },
  );
}

// Rebuilding the playlist name list on every frame is O(n) over the whole
// library (thousands of String allocations per frame). The set only changes
// when a new page is assigned (new pointer), grown (new length), or the
// sidebar collapsed state flips, so key on all three and rebuild only then.
thread_local! {
  static PLAYLIST_ITEMS: std::cell::RefCell<(usize, usize, bool, u64, Vec<String>)> =
    const { std::cell::RefCell::new((0, 0, false, 0, Vec::new())) }; // (page_ptr, len, minimized, gen, items)
}

pub fn bust_playlist_items_cache() {
  crate::app::bust_playlist_items_cache();
  PLAYLIST_ITEMS.with(|c| *c.borrow_mut() = (0, 0, false, 0, Vec::new()));
}

pub fn draw_playlist_block(f: &mut Frame, app: &App, layout_chunk: Rect) {
  let current_route = app.get_current_route();

  let highlight_state = (
    current_route.active_block == ActiveBlock::MyPlaylists
      || app.sidebar_latched_block == Some(ActiveBlock::MyPlaylists),
    current_route.hovered_block == ActiveBlock::MyPlaylists,
  );

  let title = if app.sidebar_minimized {
    "P".to_string()
  } else {
    crate::app::playlists_block_title()
  };

  PLAYLIST_ITEMS.with(|cell| {
    let mut slot = cell.borrow_mut();
    let gen = crate::app::playlist_items_cache_gen();
    let key = app
      .playlists
      .as_ref()
      .map(|p| {
        (
          p as *const _ as usize,
          p.items.len(),
          app.sidebar_minimized,
          gen,
        )
      })
      .unwrap_or((0, 0, app.sidebar_minimized, gen));
    if slot.0 != key.0 || slot.1 != key.1 || slot.2 != key.2 || slot.3 != key.3 {
      slot.4 = match &app.playlists {
        Some(p) => p
          .items
          .iter()
          .enumerate()
          .map(|(i, item)| {
            if app.sidebar_minimized {
              format!("{}", i + 1)
            } else if app.is_playlist_pinned(item.id.id()) {
              format!("* {}", item.name)
            } else {
              item.name.clone()
            }
          })
          .collect(),
        None => vec![],
      };
      slot.0 = key.0;
      slot.1 = key.1;
      slot.2 = key.2;
      slot.3 = key.3;
    }
    let items: &Vec<String> = &slot.4;
    if app.user_config.behavior.experimental_playlist_covers && !app.sidebar_minimized {
      let block = Block::default()
        .borders(Borders::ALL)
        .border_type(if app.user_config.terminal.unicode_borders {
          BorderType::Rounded
        } else {
          BorderType::Plain
        })
        .title(Span::styled(
          title.as_str(),
          get_color(highlight_state, app.user_config.theme),
        ))
        .border_style(get_color(highlight_state, app.user_config.theme));
      let inner = block.inner(layout_chunk);
      f.render_widget(block, layout_chunk);
      draw_playlist_covers_list(
        f,
        app,
        inner,
        items,
        highlight_state,
        ListSelection {
          selected: app.selected_playlist_index,
          hovered: app.hovered_playlist_index,
        },
      );
      return;
    }
    draw_selectable_list_offset(
      f,
      app,
      layout_chunk,
      (&title, items),
      highlight_state,
      ListSelection {
        selected: app.selected_playlist_index,
        hovered: app.hovered_playlist_index,
      },
      Some(app.playlist_scroll_offset),
    );
  });
}

pub(super) fn draw_sidebar_section<S>(
  f: &mut Frame,
  app: &App,
  title: &str,
  items: &[S],
  highlight_state: (bool, bool),
  selection: ListSelection,
  rect: Rect,
) where
  S: AsRef<str>,
{
  if rect.height == 0 || rect.width == 0 {
    return;
  }
  let theme = app.user_config.theme;
  let title_style = get_color(highlight_state, theme).add_modifier(Modifier::BOLD);
  let is_lib_expanded = title.contains("Library") && !app.sidebar_minimized && rect.width >= 4;
  if is_lib_expanded {
    // Single-row header: Library≡ — ≡ immediately after Library (at title width).
    let toggle = crate::layout::SIDEBAR_TOGGLE_GLYPH;
    let title_w = UnicodeWidthStr::width(title) as u16;
    f.render_widget(
      Paragraph::new(Span::styled(title.to_string(), title_style)),
      Rect::new(rect.x, rect.y, title_w.min(rect.width.saturating_sub(1)), 1),
    );
    if title_w < rect.width {
      f.render_widget(
        Paragraph::new(Span::styled(toggle.to_string(), title_style)),
        Rect::new(rect.x + title_w, rect.y, 1, 1),
      );
    }
    if rect.height <= 1 {
      return;
    }
    let list_rect = Rect::new(
      rect.x,
      rect.y + 1,
      rect.width,
      rect.height.saturating_sub(1),
    );
    let viewport = list_rect.height as usize;
    let offset = match selection.selected {
      Some(s) => s.saturating_sub(viewport),
      None => 0,
    };
    let mut state = ListState::default();
    state.select(selection.selected.map(|s| s.saturating_sub(offset)));
    let lst_items: Vec<ListItem> = items
      .iter()
      .enumerate()
      .skip(offset)
      .take(viewport)
      .map(|(i, item)| {
        let is_load_more =
          i == items.len().saturating_sub(1) && item.as_ref().trim_start().starts_with("Load more");
        let mut inner_w = list_rect.width as usize;
        if title == "Playlists" {
          inner_w = (inner_w / 2).max(10);
        }
        let max_len = app.user_config.behavior.max_display_length as usize;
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
        let it = if is_load_more {
          ListItem::new(Span::styled(
            fit.clone(),
            Style::default()
              .fg(theme.load_more)
              .add_modifier(Modifier::BOLD | Modifier::ITALIC),
          ))
        } else if is_hovered {
          let w = UnicodeWidthStr::width(fit.as_ref());
          let pad = inner_w.saturating_sub(w);
          ListItem::new(Span::styled(
            format!("{}{}", fit, " ".repeat(pad)),
            Style::default().fg(theme.text).bg(theme.hovered),
          ))
        } else {
          ListItem::new(Span::raw(fit))
        };
        it
      })
      .collect();
    let focused = highlight_state.0 || highlight_state.1;
    let list = List::new(lst_items)
      .style(Style::default().fg(theme.text))
      .highlight_style(if focused {
        get_color(highlight_state, theme).add_modifier(Modifier::BOLD)
      } else {
        Style::default().fg(theme.text)
      });
    f.render_stateful_widget(list, list_rect, &mut state);
    draw_scrollbar(f, app, list_rect, items.len(), viewport, offset);
    return;
  }
  let title_area = Rect::new(rect.x, rect.y, rect.width, 1);
  f.render_widget(
    Paragraph::new(Span::styled(title.to_string(), title_style)),
    title_area,
  );
  let top_pad: u16 = if title.contains("Playlists") || title == "P" {
    2
  } else {
    1
  };
  if rect.height <= top_pad {
    return;
  }
  let list_rect = Rect::new(
    rect.x,
    rect.y + top_pad,
    rect.width,
    rect.height.saturating_sub(top_pad),
  );
  if title.contains("Playlists")
    && app.user_config.behavior.experimental_playlist_covers
    && !app.sidebar_minimized
    && list_rect.width >= 10
    && list_rect.height >= 2
  {
    draw_playlist_covers_list(f, app, list_rect, items, highlight_state, selection);
    return;
  }
  let viewport = list_rect.height as usize;
  let offset = if title.contains("Playlists") {
    app
      .playlist_scroll_offset
      .min(items.len().saturating_sub(viewport))
  } else {
    match selection.selected {
      Some(s) if s >= viewport => s - viewport + 1,
      _ => 0,
    }
  };
  let mut state = ListState::default();
  state.select(
    selection
      .selected
      .and_then(|s| (s >= offset && s < offset + viewport).then_some(s - offset)),
  );
  let lst_items: Vec<ListItem> = items
    .iter()
    .enumerate()
    .skip(offset)
    .take(viewport)
    .map(|(i, item)| {
      let is_load_more =
        i == items.len().saturating_sub(1) && item.as_ref().trim_start().starts_with("Load more");
      let mut inner_w = list_rect.width as usize;
      if title == "Playlists" {
        inner_w = (inner_w / 2).max(10);
      }
      let max_len = app.user_config.behavior.max_display_length as usize;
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
      let it = if is_load_more {
        ListItem::new(Span::styled(
          fit.clone(),
          Style::default()
            .fg(theme.load_more)
            .add_modifier(Modifier::BOLD | Modifier::ITALIC),
        ))
      } else if is_hovered {
        let w = UnicodeWidthStr::width(fit.as_ref());
        let pad = inner_w.saturating_sub(w);
        ListItem::new(Span::styled(
          format!("{}{}", fit, " ".repeat(pad)),
          Style::default().fg(theme.text).bg(theme.hovered),
        ))
      } else {
        ListItem::new(Span::raw(fit))
      };
      it
    })
    .collect();
  let focused = highlight_state.0 || highlight_state.1;
  let list = List::new(lst_items)
    .style(Style::default().fg(theme.text))
    .highlight_style(if focused {
      get_color(highlight_state, theme).add_modifier(Modifier::BOLD)
    } else {
      Style::default().fg(theme.text)
    });
  f.render_stateful_widget(list, list_rect, &mut state);
  draw_scrollbar(f, app, list_rect, items.len(), viewport, offset);
}

fn draw_playlist_covers_list<S: AsRef<str>>(
  f: &mut Frame,
  app: &App,
  list_rect: Rect,
  items: &[S],
  highlight_state: (bool, bool),
  selection: ListSelection,
) {
  if list_rect.width < 8 || list_rect.height < 2 {
    return;
  }
  let theme = app.user_config.theme;
  let focused = highlight_state.0 || highlight_state.1;
  let viewport = ((list_rect.height as usize + 1) / 3).max(1);
  let offset = app
    .playlist_scroll_offset
    .min(items.len().saturating_sub(viewport));
  let text_x = list_rect.x + 5;
  let text_w = list_rect.width.saturating_sub(6) as usize;
  let dim_style = Style::default()
    .fg(theme.inactive)
    .add_modifier(Modifier::DIM);
  let mut placements = app.thumb_loader.placements.borrow_mut();
  let buf = f.buffer_mut();
  for (row_i, (i, item)) in items
    .iter()
    .enumerate()
    .skip(offset)
    .take(viewport)
    .enumerate()
  {
    let item_y = list_rect.y + (row_i * 3) as u16;
    if item_y + 1 >= list_rect.y + list_rect.height {
      break;
    }
    let pl = app.playlists.as_ref().and_then(|p| p.items.get(i));
    let mut drew = false;
    if let Some(url) = pl.and_then(|p| crate::cover_art::pick_thumb_url(&p.images)) {
      if let Some(thumb) = app.thumb_loader.get(&url) {
        if app.cover_caps.kitty {
          placements.push(crate::cover_art::ThumbPlacement {
            url,
            x: list_rect.x,
            y: item_y,
            cols: 4,
            rows: 2,
          });
        } else {
          for (dy, row) in thumb.halfblocks_sm.iter().enumerate() {
            for (dx, &(top, bot)) in row.iter().enumerate() {
              let st = Style::default()
                .fg(ratatui::style::Color::Rgb(top[0], top[1], top[2]))
                .bg(ratatui::style::Color::Rgb(bot[0], bot[1], bot[2]));
              if let Some(cell) = buf.cell_mut((list_rect.x + dx as u16, item_y + dy as u16)) {
                cell.set_symbol("▀").set_style(st);
              }
            }
          }
        }
        drew = true;
      } else {
        app
          .thumb_loader
          .request(&url, app.cover_caps, app.ui_wake.clone());
      }
    }
    if !drew {
      for dy in 0..2u16 {
        buf.set_stringn(list_rect.x, item_y + dy, "░░░░", 4, dim_style);
      }
    }
    let is_selected = selection.selected == Some(i);
    let is_hovered =
      app.user_config.behavior.enable_animations && selection.hovered == Some(i) && !is_selected;
    let name_style = if is_selected && focused {
      get_color(highlight_state, theme).add_modifier(Modifier::BOLD)
    } else if is_hovered {
      Style::default().fg(theme.text).bg(theme.hovered)
    } else {
      Style::default().fg(theme.text)
    };
    let fit_name = ellipsize(item.as_ref(), text_w);
    buf.set_stringn(text_x, item_y, fit_name.as_ref(), text_w, name_style);
    if let Some(pl) = pl {
      let count_str = format!("{} songs", pl.items.total);
      let fit_count = ellipsize(&count_str, text_w);
      buf.set_stringn(text_x, item_y + 1, fit_count.as_ref(), text_w, dim_style);
    }
  }
  drop(placements);
  let pre_start = offset.saturating_add(viewport);
  let pre_end = pre_start.saturating_add(4).min(items.len());
  if let Some(pl_page) = app.playlists.as_ref() {
    for i in pre_start..pre_end {
      if let Some(url) = pl_page
        .items
        .get(i)
        .and_then(|p| crate::cover_art::pick_thumb_url(&p.images))
      {
        app
          .thumb_loader
          .prefetch(&url, app.cover_caps, app.ui_wake.clone());
      }
    }
  }
  draw_scrollbar(f, app, list_rect, items.len(), viewport, offset);
}

/// (artist, album) groups with their track rows and newest-track timestamp.
pub(super) type TimestampGroups = Vec<(String, Vec<(String, u32)>, Instant)>;

pub fn draw_user_block(f: &mut Frame, app: &App, layout_chunk: Rect) {
  match (app.show_library, app.show_playlists) {
    (true, true) => {
      // One outer block with a horizontal separator between library and playlists.
      let cur = app.get_current_route();
      let lib_active = cur.active_block == ActiveBlock::Library
        || app.sidebar_latched_block == Some(ActiveBlock::Library);
      let pl_active = cur.active_block == ActiveBlock::MyPlaylists
        || app.sidebar_latched_block == Some(ActiveBlock::MyPlaylists);
      let lib_hovered = cur.hovered_block == ActiveBlock::Library;
      let pl_hovered = cur.hovered_block == ActiveBlock::MyPlaylists;
      let outer_style = get_color(
        (lib_active || pl_active, lib_hovered || pl_hovered),
        app.user_config.theme,
      );
      let outer_block = Block::default()
        .borders(Borders::ALL)
        .border_type(if app.user_config.terminal.unicode_borders {
          BorderType::Rounded
        } else {
          BorderType::Plain
        })
        .border_style(outer_style);
      f.render_widget(outer_block, layout_chunk);
      let (lib_sec, sep, pl_sec) = layout::sidebar_combined_split(app, layout_chunk);
      // Horizontal line separator
      if sep.height > 0 && sep.width > 0 {
        let line = "─".repeat(sep.width as usize);
        f.buffer_mut().set_string(sep.x, sep.y, &line, outer_style);
      }
      // Library section
      let visible = visible_library_options(&app.hidden_library_sections);
      let (lib_title, lib_items): (String, Vec<String>) = if app.sidebar_minimized {
        let glyphs = visible
          .iter()
          .map(|n| n.chars().next().map(|c| c.to_string()).unwrap_or_default())
          .collect();
        (crate::layout::SIDEBAR_TOGGLE_GLYPH.to_string(), glyphs)
      } else {
        (
          crate::app::library_block_title(app),
          visible.iter().map(|s| s.to_string()).collect(),
        )
      };
      let lib_hl = (lib_active, lib_hovered);
      let lib_selected = if app.selection_engaged
        || app.sidebar_latched_block == Some(ActiveBlock::Library)
        || app.get_current_route().active_block == ActiveBlock::Library
      {
        Some(
          lib_items
            .len()
            .saturating_sub(1)
            .min(app.library.selected_index),
        )
      } else {
        None
      };
      draw_sidebar_section(
        f,
        app,
        &lib_title,
        &lib_items,
        lib_hl,
        ListSelection {
          selected: lib_selected,
          hovered: app.hovered_library_index,
        },
        lib_sec,
      );
      // Playlist section
      let pl_title = if app.sidebar_minimized {
        "P".to_string()
      } else {
        crate::app::playlists_block_title()
      };
      let pl_hl = (pl_active, pl_hovered);
      // Reuse cached playlist items
      PLAYLIST_ITEMS.with(|cell| {
        let mut slot = cell.borrow_mut();
        let gen = crate::app::playlist_items_cache_gen();
        let key = app
          .playlists
          .as_ref()
          .map(|p| {
            (
              p as *const _ as usize,
              p.items.len(),
              app.sidebar_minimized,
              gen,
            )
          })
          .unwrap_or((0, 0, app.sidebar_minimized, gen));
        if slot.0 != key.0 || slot.1 != key.1 || slot.2 != key.2 || slot.3 != key.3 {
          slot.4 = match &app.playlists {
            Some(p) => p
              .items
              .iter()
              .enumerate()
              .map(|(i, it)| {
                if app.sidebar_minimized {
                  format!("{}", i + 1)
                } else if app.is_playlist_pinned(it.id.id()) {
                  format!("* {}", it.name)
                } else {
                  it.name.clone()
                }
              })
              .collect(),
            None => vec![],
          };
          slot.0 = key.0;
          slot.1 = key.1;
          slot.2 = key.2;
          slot.3 = key.3;
        }
        let items: &Vec<String> = &slot.4;
        draw_sidebar_section(
          f,
          app,
          &pl_title,
          items,
          pl_hl,
          ListSelection {
            selected: app.selected_playlist_index,
            hovered: app.hovered_playlist_index,
          },
          pl_sec,
        );
      });
    }
    (true, false) => draw_library_block(f, app, layout_chunk),
    (false, true) => draw_playlist_block(f, app, layout_chunk),
    (false, false) => {}
  }
}
