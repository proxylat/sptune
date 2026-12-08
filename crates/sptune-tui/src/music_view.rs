use crate::app::App;
use ratatui::{
  layout::Rect,
  style::{Modifier, Style},
  text::{Line, Span},
  widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap},
  Frame,
};
use rspotify::model::PlayableItem;
use rspotify::prelude::Id;
use unicode_width::UnicodeWidthStr;

pub struct MusicViewRects {
  pub left: Rect,
  pub right: Rect,
  pub lyrics: Rect,
  pub visualizer: Rect,
  pub cover: Rect,
  pub details: Rect,
  pub cover_inner: Rect,
}

/// Compute all 4 Music View panel rectangles from `App`'s optional split
/// overrides (shared between rendering, Kitty cover placement, and mouse drag).
pub fn music_view_rects(app: &App, area: Rect) -> MusicViewRects {
  let left_pct = app.music_left_pct.unwrap_or(70).clamp(30, 85);
  let left_w = ((area.width as u32 * left_pct as u32) / 100) as u16;
  let left = Rect::new(area.x, area.y, left_w, area.height);
  let right = Rect::new(
    area.x.saturating_add(left_w),
    area.y,
    area.width.saturating_sub(left_w),
    area.height,
  );

  let lyrics_pct = app.music_lyrics_pct.unwrap_or(70).clamp(20, 85);
  let lyrics_h = ((left.height as u32 * lyrics_pct as u32) / 100) as u16;
  let lyrics = Rect::new(left.x, left.y, left.width, lyrics_h);
  let visualizer = Rect::new(
    left.x,
    left.y.saturating_add(lyrics_h),
    left.width,
    left.height.saturating_sub(lyrics_h),
  );

  let max_cover = right.height.saturating_sub(6).max(6);
  let default_cover = (right.width / 2).clamp(6, right.height.saturating_sub(8).max(6));
  let cover_h = app
    .music_cover_height
    .unwrap_or(default_cover)
    .clamp(6, max_cover)
    .min(right.height);
  let cover = Rect::new(right.x, right.y, right.width, cover_h);
  let details = Rect::new(
    right.x,
    right.y.saturating_add(cover_h),
    right.width,
    right.height.saturating_sub(cover_h),
  );
  let cover_inner = Rect::new(
    cover.x.saturating_add(1),
    cover.y.saturating_add(1),
    cover.width.saturating_sub(2),
    cover.height.saturating_sub(2),
  );

  MusicViewRects {
    left,
    right,
    lyrics,
    visualizer,
    cover,
    details,
    cover_inner,
  }
}

/// Exact inner rectangle of the Cover box in `draw_music_view`,
/// shared with post-draw Kitty graphics placement in `main.rs`.
pub fn cover_inner_rect_for(app: &App, area: Rect) -> Rect {
  music_view_rects(app, area).cover_inner
}

/// Proportional floor-fit of `(img_w, img_h)` pixels into `inner` cells,
/// centered inside `inner` so the terminal never overflows the panel border.
pub fn fit_cover_rect(inner: Rect, img_px: (u32, u32), font_px: (u16, u16)) -> Rect {
  if inner.width == 0 || inner.height == 0 || img_px.0 == 0 || img_px.1 == 0 {
    return Rect::new(inner.x, inner.y, 0, 0);
  }
  let fw = font_px.0.max(1) as f64;
  let fh = font_px.1.max(1) as f64;
  let max_w_px = inner.width as f64 * fw;
  let max_h_px = inner.height as f64 * fh;
  let scale = (max_w_px / img_px.0 as f64).min(max_h_px / img_px.1 as f64);
  let cols = ((img_px.0 as f64 * scale / fw + 1e-6).floor() as u16).clamp(1, inner.width);
  let rows = ((img_px.1 as f64 * scale / fh + 1e-6).floor() as u16).clamp(1, inner.height);
  Rect::new(
    inner.x + inner.width.saturating_sub(cols) / 2,
    inner.y + inner.height.saturating_sub(rows) / 2,
    cols,
    rows,
  )
}

pub fn draw_music_view(f: &mut Frame, app: &App) {
  let area = f.area();
  f.render_widget(Clear, area);
  f.render_widget(
    Block::default().style(Style::default().bg(app.user_config.theme.background)),
    area,
  );
  let rects = music_view_rects(app, area);

  draw_music_lyrics(f, app, rects.lyrics, rects.visualizer);
  draw_music_panel(f, app, &rects);
}

pub(super) fn draw_music_lyrics(f: &mut Frame, app: &App, lyrics_rect: Rect, viz_rect: Rect) {
  let lyrics = app.lyrics.as_deref().unwrap_or(&[]);
  let progress_ms = app.seek_ms.unwrap_or(app.song_progress_ms);
  let current = lyrics
    .iter()
    .rposition(|(ms, _)| *ms <= progress_ms)
    .unwrap_or(0);

  // Fill as much of the Lyrics block vertically as fits.
  let window = (lyrics_rect.height.saturating_sub(2) as usize).max(1);
  let (start, end) = if lyrics.is_empty() {
    (0, 0)
  } else {
    let raw_start = current.saturating_sub(window / 2);
    let max_start = lyrics.len().saturating_sub(window) as isize;
    let start = (raw_start as isize + app.lyrics_scroll_offset).clamp(0, max_start) as usize;
    (start, (start + window).min(lyrics.len()))
  };

  let mut lines: Vec<Line> = if lyrics.is_empty() {
    vec![Line::from(Span::styled(
      "No lyrics available for this track",
      Style::default().fg(app.user_config.theme.inactive),
    ))]
  } else {
    lyrics[start..end]
      .iter()
      .enumerate()
      .map(|(i, (_ms, words))| {
        if start + i == current {
          Line::from(vec![Span::styled(
            format!("▶ {}", words),
            Style::default()
              .fg(app.user_config.theme.selected)
              .add_modifier(Modifier::BOLD),
          )])
        } else {
          Line::from(vec![Span::styled(
            format!("  {}", words),
            Style::default()
              .fg(app.user_config.theme.active)
              .add_modifier(Modifier::BOLD),
          )])
        }
      })
      .collect()
  };
  if !lyrics.is_empty() {
    let inner_h = lyrics_rect.height.saturating_sub(2);
    let pad = inner_h.saturating_sub(lines.len() as u16) / 2;
    if pad > 0 {
      lines.splice(
        0..0,
        std::iter::repeat_with(|| Line::from("")).take(pad as usize),
      );
    }
    // The pad is computed from the full lyrics set, not the visible window,
    // so the text block never shifts as the current line moves.
    let inner_w = lyrics_rect.width.saturating_sub(2) as usize;
    let text_w = lyrics
      .iter()
      .map(|(_, words)| UnicodeWidthStr::width(words.as_str()) + 2)
      .max()
      .unwrap_or(0);
    let pad_l = inner_w.saturating_sub(text_w) / 2;
    if pad_l > 0 {
      let pad_str = " ".repeat(pad_l);
      for line in &mut lines {
        line.spans.insert(0, Span::raw(pad_str.clone()));
      }
    }
  }

  // The block spans the full panel width (its original space); the lyrics
  // text stays vertically centered and left-aligned inside it.
  let block = Block::default()
    .borders(Borders::ALL)
    .border_type(if app.user_config.terminal.unicode_borders {
      BorderType::Rounded
    } else {
      BorderType::Plain
    })
    .title("Lyrics by LRCLIB")
    .style(Style::default().fg(app.user_config.theme.inactive));

  let text = Paragraph::new(lines);
  f.render_widget(text.block(block), lyrics_rect);

  draw_music_visualizer(f, app, viz_rect);
}

fn viz_tier_style(row_frac: f32, app: &App) -> Style {
  let color = if row_frac >= 0.85 {
    ratatui::style::Color::Rgb(244, 63, 94)
  } else if row_frac >= 0.68 {
    ratatui::style::Color::Rgb(249, 115, 22)
  } else if row_frac >= 0.48 {
    ratatui::style::Color::Rgb(250, 204, 21)
  } else {
    app.user_config.theme.playbar_progress
  };
  Style::default().fg(color)
}

fn sample_interpolated(app: &App, pos: f32, cap: bool) -> f32 {
  let max_i = crate::visualizer::VIZ_BINS - 1;
  let f = pos.clamp(0.0, 1.0) * max_i as f32;
  let i1 = (f.floor() as usize).min(max_i);
  let i0 = i1.saturating_sub(1);
  let i2 = (i1 + 1).min(max_i);
  let i3 = (i1 + 2).min(max_i);
  let t = f - i1 as f32;
  let get = |idx: usize| {
    if cap {
      app.visualizer.cap(idx)
    } else {
      app.visualizer.smooth(idx)
    }
  };
  let (p0, p1, p2, p3) = (get(i0), get(i1), get(i2), get(i3));
  let t2 = t * t;
  let t3 = t2 * t;
  let v = 0.5
    * ((2.0 * p1)
      + (-p0 + p2) * t
      + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
      + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3);
  v.clamp(0.0, 1.0)
}

pub(super) fn draw_music_visualizer(f: &mut Frame, app: &App, area: Rect) {
  const SUB_BLOCKS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
  let title = format!("Visualizer [{}] (←/→ or v)", app.visualizer.mode.name());
  let block = Block::default()
    .borders(Borders::ALL)
    .border_type(if app.user_config.terminal.unicode_borders {
      BorderType::Rounded
    } else {
      BorderType::Plain
    })
    .title(title)
    .style(Style::default().fg(app.user_config.theme.inactive));
  let inner = block.inner(area);
  f.render_widget(block, area);
  if inner.width == 0 || inner.height == 0 || app.visualizer.mode == crate::visualizer::VizMode::Off
  {
    return;
  }
  let cap_style = Style::default()
    .fg(ratatui::style::Color::Rgb(255, 255, 255))
    .add_modifier(Modifier::BOLD);
  let buf = f.buffer_mut();
  let h = inner.height as f32;

  match app.visualizer.mode {
    crate::visualizer::VizMode::Off => {}
    crate::visualizer::VizMode::Spectrum => {
      // High-resolution 2x4 Braille spectrum curve across the full inner width.
      let w = inner.width as usize;
      let h_u = inner.height as usize;
      let px_w = w * 2;
      let px_h = h_u * 4;
      VIZ_SCRATCH.with(|cell| {
        let mut sc = cell.borrow_mut();
        sc.prepare_plain(w, h_u);
        for px in 0..px_w {
          let pos = if px_w > 1 {
            px as f32 / (px_w - 1) as f32
          } else {
            0.0
          };
          let v = sample_interpolated(app, pos, false);
          let top_py = ((1.0 - v) * (px_h.saturating_sub(1)) as f32).round() as usize;
          let cx = px / 2;
          let sx = px % 2;
          for py in top_py..px_h {
            let cy = py / 4;
            let sy = py % 4;
            sc.bits[cy * w + cx] |= BRAILLE_BITS[sy][sx];
          }
        }
        for cy in 0..h_u {
          let row_frac = 1.0 - (cy as f32 / h.max(1.0));
          let st = viz_tier_style(row_frac, app);
          for cx in 0..w {
            let bits = sc.bits[cy * w + cx];
            if bits != 0 {
              let ch = char::from_u32(0x2800 + bits as u32).unwrap_or('⣿');
              let mut s = [0u8; 4];
              if let Some(cell) = buf.cell_mut((inner.x + cx as u16, inner.y + cy as u16)) {
                cell.set_symbol(ch.encode_utf8(&mut s)).set_style(st);
              }
            }
          }
        }
      });
    }
    crate::visualizer::VizMode::Crest => {
      // Contour crest: high-res 2x4 Braille line.
      let w = inner.width as usize;
      let h_u = inner.height as usize;
      let px_w = w * 2;
      let px_h = h_u * 4;
      VIZ_SCRATCH.with(|cell| {
        let mut sc = cell.borrow_mut();
        sc.prepare_plain(w, h_u);
        let mut prev_py: Option<usize> = None;
        for px in 0..px_w {
          let pos = if px_w > 1 {
            px as f32 / (px_w - 1) as f32
          } else {
            0.0
          };
          let v = sample_interpolated(app, pos, false);
          let py = ((1.0 - v) * (px_h.saturating_sub(1)) as f32).round() as usize;
          let lo = prev_py.map(|p| p.min(py)).unwrap_or(py);
          let hi = prev_py
            .map(|p| p.max(py))
            .unwrap_or(py)
            .min(px_h.saturating_sub(1));
          let cx = px / 2;
          let sx = px % 2;
          for y in lo..=hi {
            sc.bits[(y / 4) * w + cx] |= BRAILLE_BITS[y % 4][sx];
          }
          prev_py = Some(py);
        }
        for cy in 0..h_u {
          let row_frac = 1.0 - (cy as f32 / h.max(1.0));
          let st = viz_tier_style(row_frac, app);
          for cx in 0..w {
            let bits = sc.bits[cy * w + cx];
            if bits != 0 {
              let ch = char::from_u32(0x2800 + bits as u32).unwrap_or('⣿');
              let mut s = [0u8; 4];
              if let Some(cell) = buf.cell_mut((inner.x + cx as u16, inner.y + cy as u16)) {
                cell.set_symbol(ch.encode_utf8(&mut s)).set_style(st);
              }
            }
          }
        }
      });
    }
    crate::visualizer::VizMode::Trace => {
      // Phase-locked, smoothed time-domain PCM Braille waveform.
      let w = inner.width as usize;
      let h_u = inner.height as usize;
      let px_w = w * 2;
      let px_h = h_u * 4;
      if px_w == 0 || px_h == 0 {
        return;
      }
      let wave = app.visualizer.wave_smooth();
      let to_y = |sample: f32| -> usize {
        ((0.5 - sample.clamp(-1.0, 1.0) * 0.45) * (px_h - 1) as f32).round() as usize
      };
      VIZ_SCRATCH.with(|cell| {
        let mut sc = cell.borrow_mut();
        sc.prepare_plain(w, h_u);
        let mut prev: Option<usize> = None;
        for px in 0..px_w {
          let idx = px * wave.len() / px_w;
          let y = to_y(wave[idx]);
          let lo = prev.unwrap_or(y).min(y);
          let hi = prev.unwrap_or(y).max(y);
          let cx = px / 2;
          let sx = px % 2;
          for py in lo..=hi {
            sc.bits[(py / 4) * w + cx] |= BRAILLE_BITS[py % 4][sx];
          }
          prev = Some(y);
        }
        for cy in 0..h_u {
          let dist = (((cy as f32 / h.max(1.0)) - 0.5).abs() * 2.0).min(1.0);
          let st = viz_tier_style(dist, app);
          for cx in 0..w {
            let bits = sc.bits[cy * w + cx];
            if bits != 0 {
              let ch = char::from_u32(0x2800 + bits as u32).unwrap_or('⣿');
              let mut s = [0u8; 4];
              if let Some(cell) = buf.cell_mut((inner.x + cx as u16, inner.y + cy as u16)) {
                cell.set_symbol(ch.encode_utf8(&mut s)).set_style(st);
              }
            }
          }
        }
      });
    }
    crate::visualizer::VizMode::Pulse => {
      // Center-out symmetrical energy bars: bass at the center, treble on the wings.
      let half_w = (inner.width / 2).max(1) as usize;
      let center_x = inner.x + inner.width / 2;
      for i in 0..half_w {
        let pos = if half_w > 1 {
          i as f32 / (half_w - 1) as f32
        } else {
          0.0
        };
        let v = sample_interpolated(app, pos, false);
        let filled = (v * h).round() as u16;
        for r in 0..filled.min(inner.height) {
          let y = inner.y + inner.height - 1 - r;
          let st = viz_tier_style(r as f32 / h.max(1.0), app);
          let xr = center_x + i as u16;
          if xr < inner.x + inner.width {
            if let Some(cell) = buf.cell_mut((xr, y)) {
              cell.set_symbol("▓").set_style(st);
            }
          }
          if let Some(xl) = center_x.checked_sub(i as u16 + 1) {
            if xl >= inner.x {
              if let Some(cell) = buf.cell_mut((xl, y)) {
                cell.set_symbol("▓").set_style(st);
              }
            }
          }
        }
      }
    }
    crate::visualizer::VizMode::Horizon => {
      // Layered density bands (░▒▓█) rising from the bottom horizon.
      const SHADES: [&str; 4] = ["░", "▒", "▓", "█"];
      for cx in 0..inner.width as usize {
        let pos = if inner.width > 1 {
          cx as f32 / (inner.width - 1) as f32
        } else {
          0.0
        };
        let v = sample_interpolated(app, pos, false);
        let filled = (v * h).round() as u16;
        for r in 0..filled.min(inner.height) {
          let y = inner.y + inner.height - 1 - r;
          let frac = r as f32 / h.max(1.0);
          let shade = SHADES[((frac * 3.99) as usize).min(3)];
          let st = viz_tier_style(frac, app);
          if let Some(cell) = buf.cell_mut((inner.x + cx as u16, y)) {
            cell.set_symbol(shade).set_style(st);
          }
        }
      }
    }
    crate::visualizer::VizMode::Vector => {
      draw_crt_vector(buf, inner, app);
    }
    crate::visualizer::VizMode::Mandala => {
      draw_crt_mandala(buf, inner, app);
    }
    crate::visualizer::VizMode::Phosphor => {
      draw_crt_phosphor(buf, inner, app);
    }
    crate::visualizer::VizMode::Snowflake => {
      draw_crt_snowflake(buf, inner, app);
    }
    crate::visualizer::VizMode::Cusp => {
      draw_crt_cusp(buf, inner, app);
    }
    crate::visualizer::VizMode::Lissajous => {
      draw_crt_lissajous(buf, inner, app);
    }
    crate::visualizer::VizMode::Vortex => {
      draw_crt_vortex(buf, inner, app);
    }
    crate::visualizer::VizMode::Torus => {
      draw_crt_torus(buf, inner, app);
    }
    crate::visualizer::VizMode::Prism => {
      draw_crt_prism(buf, inner, app);
    }
    crate::visualizer::VizMode::Fibonacci => {
      draw_crt_fibonacci(buf, inner, app);
    }
    crate::visualizer::VizMode::Mirror => {
      let step = if inner.width >= 64 { 2usize } else { 1usize };
      let bars = (inner.width as usize / step).max(1);
      let total_w = bars * step;
      let start_x = inner.x + inner.width.saturating_sub(total_w as u16) / 2;
      let mid_y = inner.y + inner.height / 2;
      let half_h = (inner.height / 2).max(1) as f32;
      for i in 0..bars {
        let pos = if bars > 1 {
          i as f32 / (bars - 1) as f32
        } else {
          0.0
        };
        let v = sample_interpolated(app, pos, false);
        let span = (v * half_h).round() as u16;
        let bx = start_x + (i * step) as u16;
        for r in 0..=span {
          let frac = (r as f32 / half_h).clamp(0.0, 1.0);
          let st = viz_tier_style(frac, app);
          if let Some(y_up) = mid_y.checked_sub(r) {
            if y_up >= inner.y {
              if let Some(cell) = buf.cell_mut((bx, y_up)) {
                cell.set_symbol("█").set_style(st);
              }
            }
          }
          let y_dn = mid_y + r;
          if y_dn < inner.y + inner.height {
            if let Some(cell) = buf.cell_mut((bx, y_dn)) {
              cell.set_symbol("█").set_style(st);
            }
          }
        }
      }
    }
    crate::visualizer::VizMode::Led => {
      let bins = crate::visualizer::VIZ_BINS;
      let bar_w = (inner.width as usize / bins).max(1);
      let total_w = (bar_w * bins).min(inner.width as usize);
      let start_x = inner.x + (inner.width.saturating_sub(total_w as u16)) / 2;
      for i in 0..bins {
        let bx = start_x + (i * bar_w) as u16;
        if bx >= inner.x + inner.width {
          break;
        }
        let (body, peak) = app.visualizer.led(i);
        let filled_rows = (body.clamp(0.0, 1.0) * h).round() as u16;
        for r in 0..filled_rows.min(inner.height) {
          let y = inner.y + inner.height - 1 - r;
          let st = viz_tier_style((r as f32 + 1.0) / h.max(1.0), app);
          for dx in 0..bar_w.saturating_sub(1).max(1) {
            if let Some(cell) = buf.cell_mut((bx + dx as u16, y)) {
              cell.set_symbol("▬").set_style(st);
            }
          }
        }
        let cap_row = ((peak.clamp(0.0, 1.0)) * h).floor() as u16;
        if cap_row > 0 && cap_row <= inner.height {
          let y = inner.y + inner.height - cap_row;
          for dx in 0..bar_w.saturating_sub(1).max(1) {
            if let Some(cell) = buf.cell_mut((bx + dx as u16, y)) {
              cell.set_symbol("▀").set_style(cap_style);
            }
          }
        }
      }
    }
    crate::visualizer::VizMode::Bars
    | crate::visualizer::VizMode::Peak
    | crate::visualizer::VizMode::Bricks
    | crate::visualizer::VizMode::Columns
    | crate::visualizer::VizMode::Ascii => {
      // Adaptive bar density: 2-col bar + 1-col gap on wide terminals (up to 48 bars).
      let (bar_w, gap) = if inner.width >= 96 {
        (2usize, 1usize)
      } else if inner.width >= 48 {
        (1usize, 1usize)
      } else {
        (1usize, 0usize)
      };
      let stride = bar_w + gap;
      let bars = ((inner.width as usize + gap) / stride).clamp(1, 48);
      let total_w = bars * stride - gap;
      let start_x = inner.x + inner.width.saturating_sub(total_w as u16) / 2;

      for i in 0..bars {
        let pos = if bars > 1 {
          i as f32 / (bars - 1) as f32
        } else {
          0.0
        };
        let bx = start_x + (i * stride) as u16;
        if bx >= inner.x + inner.width {
          break;
        }
        let val = sample_interpolated(app, pos, false);
        let exact_rows = val * h;
        let full_rows = (exact_rows.floor() as u16).min(inner.height);
        let rem_eighth = ((exact_rows - full_rows as f32) * 8.0).round() as usize;
        let body_sym = match app.visualizer.mode {
          crate::visualizer::VizMode::Bricks => "▄",
          crate::visualizer::VizMode::Ascii => "#",
          _ => "█",
        };
        for r in 0..full_rows {
          let y = inner.y + inner.height - 1 - r;
          let st = viz_tier_style((r as f32 + 1.0) / h.max(1.0), app);
          for dx in 0..bar_w {
            if let Some(cell) = buf.cell_mut((bx + dx as u16, y)) {
              cell.set_symbol(body_sym).set_style(st);
            }
          }
        }
        if full_rows < inner.height
          && rem_eighth > 0
          && matches!(
            app.visualizer.mode,
            crate::visualizer::VizMode::Bars
              | crate::visualizer::VizMode::Peak
              | crate::visualizer::VizMode::Columns
          )
        {
          let y = inner.y + inner.height - 1 - full_rows;
          let st = viz_tier_style((full_rows as f32 + 1.0) / h.max(1.0), app);
          let sym = SUB_BLOCKS[rem_eighth.min(8)];
          for dx in 0..bar_w {
            if let Some(cell) = buf.cell_mut((bx + dx as u16, y)) {
              cell.set_symbol(sym).set_style(st);
            }
          }
        }
        if app.visualizer.mode == crate::visualizer::VizMode::Peak {
          let cap_val = sample_interpolated(app, pos, true);
          let cap_row = (cap_val * h).floor() as u16;
          if cap_row > 0 && cap_row <= inner.height {
            let y = inner.y + inner.height - cap_row;
            for dx in 0..bar_w {
              if let Some(cell) = buf.cell_mut((bx + dx as u16, y)) {
                cell.set_symbol("▔").set_style(cap_style);
              }
            }
          }
        }
      }
    }
  }
}

pub(super) fn draw_music_panel(f: &mut Frame, app: &App, rects: &MusicViewRects) {
  let cover_inner = rects.cover_inner;
  let mut lines: Vec<Line> = Vec::new();
  if let Some(context) = &app.current_playback_context {
    match &context.item {
      Some(PlayableItem::Track(track)) => {
        let artists = track
          .artists
          .iter()
          .map(|a| a.name.as_str())
          .collect::<Vec<_>>()
          .join(", ");
        let album = track.album.name.as_str();
        let duration = track.duration.num_seconds() as u128;
        let progress_ms = app.seek_ms.unwrap_or(app.song_progress_ms);
        let title_str = if track.explicit {
          format!("🅴 {}", track.name)
        } else {
          track.name.clone()
        };
        lines.push(Line::from(Span::styled(
          title_str,
          Style::default().fg(app.user_config.theme.selected),
        )));
        lines.push(Line::from(Span::styled(
          artists,
          Style::default().fg(app.user_config.theme.inactive),
        )));
        lines.push(Line::from(Span::styled(
          format!("Album: {}", album),
          Style::default().fg(app.user_config.theme.inactive),
        )));
        if let Some(album_url) = track
          .album
          .external_urls
          .get("spotify")
          .cloned()
          .or_else(|| {
            track
              .album
              .id
              .as_ref()
              .map(|id| format!("https://open.spotify.com/album/{}", id.id()))
          })
        {
          lines.push(Line::from(Span::styled(
            album_url,
            Style::default().fg(app.user_config.theme.inactive),
          )));
        }
        if let Some(rel) = track.album.release_date.as_deref() {
          lines.push(Line::from(Span::styled(
            format!("Released: {}  Track #{}", rel, track.track_number),
            Style::default().fg(app.user_config.theme.inactive),
          )));
        }
        lines.push(Line::from(Span::styled(
          format!("Duration: {}:{:02}", duration / 60, duration % 60),
          Style::default().fg(app.user_config.theme.inactive),
        )));
        lines.push(Line::from(Span::styled(
          format!(
            "Progress: {}:{:02} / {}:{:02}",
            progress_ms / 60000,
            (progress_ms / 1000) % 60,
            duration / 60,
            duration % 60
          ),
          Style::default().fg(app.user_config.theme.inactive),
        )));
        lines.push(Line::from(Span::styled(
          format!(
            "Volume: {}%",
            context
              .device
              .volume_percent
              .map(|v| v.to_string())
              .unwrap_or_else(|| "?".to_string())
          ),
          Style::default().fg(app.user_config.theme.inactive),
        )));
        lines.push(Line::from(Span::styled(
          format!("Device: {}", context.device.name.as_str()),
          Style::default().fg(app.user_config.theme.inactive),
        )));
        lines.push(Line::from(""));
        if let Some(credits) = &app.track_credits {
          for credit in credits {
            lines.push(Line::from(Span::styled(
              credit.as_str(),
              Style::default().fg(app.user_config.theme.inactive),
            )));
          }
        }
        if let Some(tm) = &app.track_meta {
          let mut parts = Vec::new();
          if let Some(l) = tm.listeners {
            parts.push(format!(
              "Listeners: {}",
              crate::metadata::format_compact_count(l)
            ));
          }
          if let Some(p) = tm.playcount {
            parts.push(format!(
              "Plays: {}",
              crate::metadata::format_compact_count(p)
            ));
          }
          if !parts.is_empty() {
            lines.push(Line::from(Span::styled(
              parts.join("  |  "),
              Style::default().fg(app.user_config.theme.inactive),
            )));
          }
        }
        if let Some(q) = &app.queue_next {
          lines.push(Line::from(format!("Up next: {}", q)));
        }
        // Playlist membership
        if let Some(uri) = app.playing_track_uri() {
          let names = app.playlists_containing(&uri);
          if names.is_empty() {
            lines.push(Line::from(Span::styled(
              "Not in any playlist",
              Style::default().fg(app.user_config.theme.inactive),
            )));
          } else {
            let text = format!("In playlists: {}", names.join(", "));
            lines.push(Line::from(Span::styled(
              text,
              Style::default().fg(app.user_config.theme.inactive),
            )));
          }
        }
      }
      Some(PlayableItem::Episode(episode)) => {
        lines.push(Line::from(Span::styled(
          episode.name.as_str(),
          Style::default().fg(app.user_config.theme.selected),
        )));
        lines.push(Line::from(Span::styled(
          episode.show.name.as_str(),
          Style::default().fg(app.user_config.theme.active),
        )));
        let ep_url = episode
          .external_urls
          .get("spotify")
          .cloned()
          .unwrap_or_else(|| format!("https://open.spotify.com/episode/{}", episode.id.id()));
        lines.push(Line::from(Span::styled(
          ep_url,
          Style::default().fg(app.user_config.theme.inactive),
        )));
        if let Some(tm) = &app.track_meta {
          let mut parts = Vec::new();
          if let Some(l) = tm.listeners {
            parts.push(format!(
              "Listeners: {}",
              crate::metadata::format_compact_count(l)
            ));
          }
          if let Some(p) = tm.playcount {
            parts.push(format!(
              "Plays: {}",
              crate::metadata::format_compact_count(p)
            ));
          }
          if !parts.is_empty() {
            lines.push(Line::from(Span::styled(
              parts.join("  |  "),
              Style::default().fg(app.user_config.theme.inactive),
            )));
          }
        }
        if let Some(q) = &app.queue_next {
          lines.push(Line::from(""));
          lines.push(Line::from(format!("Up next: {}", q)));
        }
      }
      _ => {}
    }
  }
  if lines.is_empty() {
    lines.push(Line::from("Nothing playing"));
  }
  let cover_rect = rects.cover;
  let details_rect = rects.details;

  let cover_block = Block::default()
    .borders(Borders::ALL)
    .border_type(if app.user_config.terminal.unicode_borders {
      BorderType::Rounded
    } else {
      BorderType::Plain
    })
    .title("Cover")
    .style(Style::default().fg(app.user_config.theme.inactive));
  f.render_widget(cover_block, cover_rect);

  let current_id = crate::cover_art::now_playing(
    app
      .current_playback_context
      .as_ref()
      .and_then(|c| c.item.as_ref()),
  )
  .map(|(id, _)| id);

  if !app.cover_caps.kitty {
    if let (Some(want_id), Some((have_id, img))) = (current_id, &app.cover_art) {
      if &want_id == have_id && cover_inner.width > 0 && cover_inner.height > 0 {
        let img_area = fit_cover_rect(
          cover_inner,
          (img.width(), img.height()),
          app.cover_caps.font_size,
        );
        crate::cover_art::draw_halfblock(f, img_area, img);
      }
    }
  }

  let details_title = if app
    .music_copied_until
    .is_some_and(|t| t > std::time::Instant::now())
  {
    "Track Details — Copied link!"
  } else {
    "Track Details (click to copy link)"
  };
  let block = Block::default()
    .borders(Borders::ALL)
    .border_type(if app.user_config.terminal.unicode_borders {
      BorderType::Rounded
    } else {
      BorderType::Plain
    })
    .title(details_title)
    .style(Style::default().fg(app.user_config.theme.inactive));
  f.render_widget(
    Paragraph::new(lines).block(block).wrap(Wrap { trim: true }),
    details_rect,
  );
}

const BRAILLE_BITS: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];

struct VizScratch {
  w: usize,
  h: usize,
  last_mode: Option<crate::visualizer::VizMode>,
  bits: Vec<u8>,
  last_bits: Vec<u8>,
  phosphor: Vec<f32>,
  active: Vec<usize>,
  in_active: Vec<u8>,
}

impl VizScratch {
  fn ensure_size(&mut self, w: usize, h: usize) {
    let n = w * h;
    if self.w != w || self.h != h {
      self.w = w;
      self.h = h;
      self.bits.resize(n, 0);
      self.last_bits.resize(n, 0);
      self.phosphor.resize(n, 0.0);
      self.in_active.resize(n, 0);
      self.clear_crt_state();
    }
  }

  fn clear_crt_state(&mut self) {
    self.bits.fill(0);
    self.last_bits.fill(0);
    self.phosphor.fill(0.0);
    self.in_active.fill(0);
    self.active.clear();
  }

  /// Fast zero-alloc reset for non-CRT Braille modes.
  fn prepare_plain(&mut self, w: usize, h: usize) {
    self.ensure_size(w, h);
    self.bits.fill(0);
  }

  #[inline]
  fn plot_plain(&mut self, px: isize, py: isize) {
    let pw = (self.w * 2) as isize;
    let ph = (self.h * 4) as isize;
    if px < 0 || py < 0 || px >= pw || py >= ph {
      return;
    }
    let idx = ((py as usize) / 4) * self.w + ((px as usize) / 2);
    self.bits[idx] |= BRAILLE_BITS[(py as usize) % 4][(px as usize) % 2];
  }

  fn line_plain(&mut self, mut x0: isize, mut y0: isize, x1: isize, y1: isize) {
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let mut steps = 0;
    loop {
      self.plot_plain(x0, y0);
      if (x0 == x1 && y0 == y1) || steps > 192 {
        break;
      }
      steps += 1;
      let e2 = 2 * err;
      if e2 >= dy {
        err += dy;
        x0 += sx;
      }
      if e2 <= dx {
        err += dx;
        y0 += sy;
      }
    }
  }

  fn flush_plain(&self, buf: &mut ratatui::buffer::Buffer, inner: Rect, style: Style) {
    for cy in 0..self.h {
      let row_off = cy * self.w;
      for cx in 0..self.w {
        let bits = self.bits[row_off + cx];
        if bits != 0 {
          let ch = char::from_u32(0x2800 + bits as u32).unwrap_or('⣿');
          let mut s = [0u8; 4];
          if let Some(cell) = buf.cell_mut((inner.x + cx as u16, inner.y + cy as u16)) {
            cell.set_symbol(ch.encode_utf8(&mut s)).set_style(style);
          }
        }
      }
    }
  }

  /// Active-cell tracked phosphor decay for dedicated analog CRT oscilloscope modes.
  fn prepare_crt(&mut self, w: usize, h: usize, decay: f32, mode: crate::visualizer::VizMode) {
    self.ensure_size(w, h);
    if self.last_mode != Some(mode) {
      self.last_mode = Some(mode);
      self.clear_crt_state();
      return;
    }
    let mut keep = 0usize;
    for i in 0..self.active.len() {
      let idx = self.active[i];
      if self.bits[idx] != 0 {
        self.last_bits[idx] = self.bits[idx];
        self.bits[idx] = 0;
      }
      self.phosphor[idx] *= decay;
      if self.phosphor[idx] < 0.045 {
        self.phosphor[idx] = 0.0;
        self.last_bits[idx] = 0;
        self.in_active[idx] = 0;
      } else {
        self.active[keep] = idx;
        keep += 1;
      }
    }
    self.active.truncate(keep);
  }

  #[inline]
  fn touch_active(&mut self, idx: usize) {
    if self.in_active[idx] == 0 {
      self.in_active[idx] = 1;
      self.active.push(idx);
    }
  }

  #[inline]
  fn plot_crt(&mut self, px: isize, py: isize, energy: f32) {
    let pw = (self.w * 2) as isize;
    let ph = (self.h * 4) as isize;
    if px < 0 || py < 0 || px >= pw || py >= ph {
      return;
    }
    let idx = ((py as usize) / 4) * self.w + ((px as usize) / 2);
    let bit = BRAILLE_BITS[(py as usize) % 4][(px as usize) % 2];
    self.bits[idx] |= bit;
    self.last_bits[idx] |= bit;
    self.phosphor[idx] = (self.phosphor[idx] + energy).min(1.0);
    self.touch_active(idx);
  }

  /// Analog CRT electron-beam stroke: slower segments glow brighter (white-hot
  /// cusps & vertices), fast flyback jumps dim naturally.
  fn line_crt(&mut self, mut x0: isize, mut y0: isize, x1: isize, y1: isize, base_energy: f32) {
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let seg_len = dx.max(-dy) as f32;
    let energy = (base_energy / (1.0 + seg_len * 0.10)).max(0.14);
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let mut steps = 0;
    loop {
      self.plot_crt(x0, y0, energy);
      if (x0 == x1 && y0 == y1) || steps > 224 {
        break;
      }
      steps += 1;
      let e2 = 2 * err;
      if e2 >= dy {
        err += dy;
        x0 += sx;
      }
      if e2 <= dx {
        err += dx;
        y0 += sy;
      }
    }
  }
}

thread_local! {
  static VIZ_SCRATCH: std::cell::RefCell<VizScratch> = const {
    std::cell::RefCell::new(VizScratch {
      w: 0,
      h: 0,
      last_mode: None,
      bits: Vec::new(),
      last_bits: Vec::new(),
      phosphor: Vec::new(),
      active: Vec::new(),
      in_active: Vec::new(),
    })
  };
}

fn hsv_rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
  let h6 = (h.rem_euclid(1.0)) * 6.0;
  let f = h6 - h6.floor();
  let p = v * (1.0 - s);
  let q = v * (1.0 - s * f);
  let t = v * (1.0 - s * (1.0 - f));
  let (r, g, b) = match h6 as u32 % 6 {
    0 => (v, t, p),
    1 => (q, v, p),
    2 => (p, v, t),
    3 => (p, q, v),
    4 => (t, p, v),
    _ => (v, p, q),
  };
  ((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8)
}

fn build_crt_lut(base_rgb: (u8, u8, u8), truecolor: bool) -> [Style; 16] {
  use ratatui::style::Color;
  let mut lut = [Style::default(); 16];
  for (i, slot) in lut.iter_mut().enumerate() {
    let p = (i as f32 + 0.5) / 16.0;
    *slot = if !truecolor {
      if p > 0.82 {
        Style::default()
          .fg(Color::White)
          .add_modifier(Modifier::BOLD)
      } else if p > 0.35 {
        Style::default().fg(Color::Green)
      } else {
        Style::default().fg(Color::DarkGray)
      }
    } else if p > 0.80 {
      let blend = ((p - 0.80) / 0.20).clamp(0.0, 1.0);
      let r = (base_rgb.0 as f32 + (255.0 - base_rgb.0 as f32) * blend) as u8;
      let g = (base_rgb.1 as f32 + (255.0 - base_rgb.1 as f32) * blend) as u8;
      let b = (base_rgb.2 as f32 + (255.0 - base_rgb.2 as f32) * blend) as u8;
      Style::default()
        .fg(Color::Rgb(r, g, b))
        .add_modifier(Modifier::BOLD)
    } else {
      let scale = (0.16 + p * 0.98).clamp(0.16, 1.0);
      Style::default().fg(Color::Rgb(
        (base_rgb.0 as f32 * scale) as u8,
        (base_rgb.1 as f32 * scale) as u8,
        (base_rgb.2 as f32 * scale) as u8,
      ))
    };
  }
  lut
}

fn flush_crt(
  buf: &mut ratatui::buffer::Buffer,
  inner: Rect,
  sc: &VizScratch,
  base_rgb: (u8, u8, u8),
  crt_bg: (u8, u8, u8),
  truecolor: bool,
) {
  let lut = build_crt_lut(base_rgb, truecolor);
  for &idx in &sc.active {
    let p = sc.phosphor[idx];
    if p < 0.045 {
      continue;
    }
    let bits = if sc.bits[idx] != 0 {
      sc.bits[idx]
    } else {
      sc.last_bits[idx]
    };
    if bits == 0 {
      continue;
    }
    let cx = idx % sc.w;
    let cy = idx / sc.w;
    let Some(cell) = buf.cell_mut((inner.x + cx as u16, inner.y + cy as u16)) else {
      continue;
    };
    let ch = char::from_u32(0x2800 + bits as u32).unwrap_or('⣿');
    let mut s = [0u8; 4];
    let mut st = lut[((p * 15.99) as usize).min(15)];
    if truecolor {
      st = st.bg(ratatui::style::Color::Rgb(crt_bg.0, crt_bg.1, crt_bg.2));
    }
    cell.set_symbol(ch.encode_utf8(&mut s)).set_style(st);
  }
}

fn flush_crt_dual(
  buf: &mut ratatui::buffer::Buffer,
  inner: Rect,
  sc: &VizScratch,
  core_rgb: (u8, u8, u8),
  halo_rgb: (u8, u8, u8),
  crt_bg: (u8, u8, u8),
  truecolor: bool,
) {
  use ratatui::style::Color;
  let lut = build_crt_lut(halo_rgb, truecolor);
  for &idx in &sc.active {
    let p = sc.phosphor[idx];
    if p < 0.045 {
      continue;
    }
    let bits = if sc.bits[idx] != 0 {
      sc.bits[idx]
    } else {
      sc.last_bits[idx]
    };
    if bits == 0 {
      continue;
    }
    let cx = idx % sc.w;
    let cy = idx / sc.w;
    let Some(cell) = buf.cell_mut((inner.x + cx as u16, inner.y + cy as u16)) else {
      continue;
    };
    let ch = char::from_u32(0x2800 + bits as u32).unwrap_or('⣿');
    let mut s = [0u8; 4];
    let mut st = if !truecolor {
      lut[((p * 15.99) as usize).min(15)]
    } else if p > 0.72 {
      let blend = ((p - 0.72) / 0.28).clamp(0.0, 1.0);
      let r = (core_rgb.0 as f32 + (255.0 - core_rgb.0 as f32) * blend) as u8;
      let g = (core_rgb.1 as f32 + (255.0 - core_rgb.1 as f32) * blend) as u8;
      let b = (core_rgb.2 as f32 + (255.0 - core_rgb.2 as f32) * blend) as u8;
      Style::default()
        .fg(Color::Rgb(r, g, b))
        .add_modifier(Modifier::BOLD)
    } else {
      let scale = (0.18 + (p / 0.72) * 0.82).clamp(0.18, 1.0);
      Style::default().fg(Color::Rgb(
        (halo_rgb.0 as f32 * scale) as u8,
        (halo_rgb.1 as f32 * scale) as u8,
        (halo_rgb.2 as f32 * scale) as u8,
      ))
    };
    if truecolor {
      st = st.bg(Color::Rgb(crt_bg.0, crt_bg.1, crt_bg.2));
    }
    cell.set_symbol(ch.encode_utf8(&mut s)).set_style(st);
  }
}

fn draw_crt_graticule_at(
  buf: &mut ratatui::buffer::Buffer,
  inner: Rect,
  truecolor: bool,
  colors: [(u8, u8, u8); 3],
  with_arrows: bool,
  axis_y_pct: u16,
) -> u16 {
  let [crt_bg, grid_rgb, axis_rgb] = colors;
  let bg_style = if truecolor {
    Style::default().bg(ratatui::style::Color::Rgb(crt_bg.0, crt_bg.1, crt_bg.2))
  } else {
    Style::default()
  };
  let grid_style = if truecolor {
    bg_style.fg(ratatui::style::Color::Rgb(
      grid_rgb.0, grid_rgb.1, grid_rgb.2,
    ))
  } else {
    Style::default().fg(ratatui::style::Color::DarkGray)
  };
  let axis_style = if truecolor {
    bg_style.fg(ratatui::style::Color::Rgb(
      axis_rgb.0, axis_rgb.1, axis_rgb.2,
    ))
  } else {
    Style::default().fg(ratatui::style::Color::DarkGray)
  };
  let arrow_style = if truecolor {
    bg_style.fg(ratatui::style::Color::Rgb(245, 255, 248))
  } else {
    Style::default().fg(ratatui::style::Color::White)
  };
  let mid_x = inner.x + inner.width / 2;
  let mid_y = inner.y + ((inner.height * axis_y_pct) / 100).min(inner.height.saturating_sub(1));
  let gx_step = (inner.width / 6).max(6);
  let gy_step = (inner.height / 4).max(3);
  for y in inner.y..inner.y + inner.height {
    for x in inner.x..inner.x + inner.width {
      let Some(c) = buf.cell_mut((x, y)) else {
        continue;
      };
      let on_mx = x == mid_x;
      let on_my = y == mid_y;
      let on_gx = x.abs_diff(mid_x) % gx_step == 0;
      let on_gy = y.abs_diff(mid_y) % gy_step == 0;
      if on_mx && on_my {
        c.set_symbol("┼").set_style(axis_style);
      } else if on_mx {
        if with_arrows && y == inner.y {
          c.set_symbol("▲").set_style(arrow_style);
        } else {
          c.set_symbol("│").set_style(axis_style);
        }
      } else if on_my {
        if with_arrows && x + 1 == inner.x + inner.width {
          c.set_symbol("▶").set_style(arrow_style);
        } else {
          c.set_symbol("─").set_style(axis_style);
        }
      } else if on_gx && on_gy {
        c.set_symbol("┼").set_style(grid_style);
      } else if on_gx {
        c.set_symbol("┆").set_style(grid_style);
      } else if on_gy {
        c.set_symbol("┄").set_style(grid_style);
      } else if truecolor {
        c.set_style(bg_style);
      }
    }
  }
  mid_y
}

fn draw_crt_graticule(
  buf: &mut ratatui::buffer::Buffer,
  inner: Rect,
  truecolor: bool,
  crt_bg: (u8, u8, u8),
  grid_rgb: (u8, u8, u8),
  axis_rgb: (u8, u8, u8),
  with_arrows: bool,
) {
  draw_crt_graticule_at(
    buf,
    inner,
    truecolor,
    [crt_bg, grid_rgb, axis_rgb],
    with_arrows,
    50,
  );
}

fn beat_scale(bass: f32, flux: f32) -> f32 {
  let b = bass.clamp(0.0, 1.0);
  let f = flux.clamp(0.0, 1.0);
  (0.42 + 0.44 * b + 0.24 * f).clamp(0.38, 1.0)
}

/// Calm, slow-breathing organic XY vector curve on a dark background.
fn draw_crt_vector(buf: &mut ratatui::buffer::Buffer, inner: Rect, app: &App) {
  let w = inner.width as usize;
  let h = inner.height as usize;
  if w < 4 || h < 3 {
    return;
  }
  let truecolor = app.user_config.terminal.truecolor;
  let crt_bg = (3u8, 5u8, 4u8);
  if truecolor {
    let bg_style = Style::default().bg(ratatui::style::Color::Rgb(crt_bg.0, crt_bg.1, crt_bg.2));
    for y in inner.y..inner.y + inner.height {
      for x in inner.x..inner.x + inner.width {
        if let Some(c) = buf.cell_mut((x, y)) {
          c.set_style(bg_style);
        }
      }
    }
  }
  let wave = app.visualizer.wave_smooth();
  let n = wave.len();
  let (bass, mid, _) = crt_bass_mid_high(app);
  let t = (app.visualizer.time as f32) * 0.22;
  let (sin_r, cos_r) = t.sin_cos();
  let cx = (w * 2) as f32 * 0.5;
  let cy = (h * 4) as f32 * 0.5;
  let gain = (1.15 + 0.75 * bass).clamp(1.1, 2.0);
  let bs = beat_scale(bass, app.visualizer.flux);
  let rx = cx * (0.94 * bs);
  let ry = cy * (0.94 * bs);
  VIZ_SCRATCH.with(|cell| {
    let mut sc = cell.borrow_mut();
    sc.prepare_crt(w, h, 0.86, crate::visualizer::VizMode::Vector);
    let mut prev: Option<(isize, isize)> = None;
    const STEPS: usize = 96;
    for s in 0..=STEPS {
      let frac = s as f32 / STEPS as f32;
      let th = frac * std::f32::consts::TAU;
      let idx = (s * n / STEPS) % n;
      let w0 = (wave[idx] + wave[(idx + 2) % n] + wave[(idx + 4) % n] + wave[(idx + 6) % n]) * 0.25;
      let r = 0.58 + 0.22 * mid * (2.0 * th + t).sin() + 0.22 * (w0 * gain).tanh();
      let x0 = r * th.cos();
      let y0 = r * th.sin() * (0.72 + 0.16 * (t * 0.7).cos());
      let px = (cx + (x0 * cos_r - y0 * sin_r) * rx).round() as isize;
      let py = (cy + (x0 * sin_r + y0 * cos_r) * ry).round() as isize;
      if let Some((lx, ly)) = prev {
        sc.line_crt(lx, ly, px, py, 0.85);
      }
      prev = Some((px, py));
    }
    flush_crt(buf, inner, &sc, (110, 245, 165), crt_bg, truecolor);
  });
}

/// Fast single-pass 6-fold polar mandala + beat-reactive spark swarm.
fn draw_crt_mandala(buf: &mut ratatui::buffer::Buffer, inner: Rect, app: &App) {
  let w = inner.width as usize;
  let h = inner.height as usize;
  if w == 0 || h == 0 {
    return;
  }
  let bass = (app.visualizer.smooth(0) + app.visualizer.smooth(1) + app.visualizer.smooth(2)) / 3.0;
  let mid =
    (app.visualizer.smooth(8) + app.visualizer.smooth(10) + app.visualizer.smooth(12)) / 3.0;
  let high =
    (app.visualizer.smooth(18) + app.visualizer.smooth(20) + app.visualizer.smooth(22)) / 3.0;
  let rot = app.visualizer.phase;
  let cx = (w * 2) as f32 * 0.5;
  let cy = (h * 4) as f32 * 0.5;
  let bs = beat_scale(bass, app.visualizer.flux);
  let r_base = cx.min(cy) * bs;
  let wave = app.visualizer.wave_smooth();
  const STEPS: usize = 120;
  let rgb = app
    .cover_dominant_rgb
    .unwrap_or_else(|| hsv_rgb(app.visualizer.hue, 0.82, 1.0));
  let style = if app.user_config.terminal.truecolor {
    Style::default().fg(ratatui::style::Color::Rgb(rgb.0, rgb.1, rgb.2))
  } else {
    Style::default().fg(app.user_config.theme.active)
  };
  VIZ_SCRATCH.with(|cell| {
    let mut sc = cell.borrow_mut();
    sc.prepare_plain(w, h);
    let mut first: Option<(isize, isize)> = None;
    let mut prev: Option<(isize, isize)> = None;
    for s in 0..STEPS {
      let theta = (s as f32 / STEPS as f32) * std::f32::consts::TAU;
      let wv = wave[s * wave.len() / STEPS];
      let r = r_base
        * (0.55
          + 0.25 * mid * (6.0 * (theta - rot)).cos()
          + 0.15 * high * (12.0 * (theta + rot)).cos()
          + 0.10 * wv)
          .clamp(0.08, 1.0);
      let (st, ct) = theta.sin_cos();
      let px = (cx + r * ct).round() as isize;
      let py = (cy + r * st).round() as isize;
      if let Some((lx, ly)) = prev {
        sc.line_plain(lx, ly, px, py);
      } else {
        first = Some((px, py));
      }
      prev = Some((px, py));
    }
    if let (Some((lx, ly)), Some((fx, fy))) = (prev, first) {
      sc.line_plain(lx, ly, fx, fy);
    }
    for sp in &app.visualizer.sparks {
      if sp.life > 0.05 {
        let px = (cx + sp.x * r_base).round() as isize;
        let py = (cy + sp.y * r_base).round() as isize;
        sc.plot_plain(px, py);
        sc.plot_plain(px + 1, py);
      }
    }
    sc.flush_plain(buf, inner, style);
  });
}

/// Fast single-pass 4-quadrant math-plot envelope with hue cycling.
fn draw_crt_phosphor(buf: &mut ratatui::buffer::Buffer, inner: Rect, app: &App) {
  let w = inner.width as usize;
  let h = inner.height as usize;
  if w < 4 || h < 3 {
    return;
  }
  let rgb = hsv_rgb(app.visualizer.hue, 0.85, 1.0);
  let reticle_style = if app.user_config.terminal.truecolor {
    Style::default().fg(ratatui::style::Color::Rgb(rgb.0 / 4, rgb.1 / 4, rgb.2 / 4))
  } else {
    Style::default().fg(ratatui::style::Color::DarkGray)
  };
  let mid_x = inner.x + inner.width / 2;
  let mid_y = inner.y + inner.height / 2;
  for x in inner.x..inner.x + inner.width {
    if let Some(c) = buf.cell_mut((x, mid_y)) {
      c.set_symbol("─").set_style(reticle_style);
    }
  }
  for y in inner.y..inner.y + inner.height {
    if let Some(c) = buf.cell_mut((mid_x, y)) {
      c.set_symbol("│").set_style(reticle_style);
    }
  }
  if let Some(c) = buf.cell_mut((mid_x, mid_y)) {
    c.set_symbol("┼").set_style(reticle_style);
  }

  let px_w = w * 2;
  let px_h = h * 4;
  let mid_py = (px_h as f32) * 0.5;
  let wave = app.visualizer.wave_smooth();
  let style = if app.user_config.terminal.truecolor {
    Style::default().fg(ratatui::style::Color::Rgb(rgb.0, rgb.1, rgb.2))
  } else {
    Style::default().fg(app.user_config.theme.active)
  };
  VIZ_SCRATCH.with(|cell| {
    let mut sc = cell.borrow_mut();
    sc.prepare_plain(w, h);
    let mut prev_top: Option<(isize, isize)> = None;
    let mut prev_bot: Option<(isize, isize)> = None;
    for px in 0..px_w {
      let u = (px as f32 / (px_w - 1).max(1) as f32) * 2.0 - 1.0;
      let spec = sample_interpolated(app, u.abs(), false);
      let wv = wave[px * wave.len() / px_w];
      let env = ((0.18 + 0.82 * spec) / (u.abs() * 2.4 + 0.38) + 0.12 * wv).clamp(0.0, 0.96);
      let span = env * (mid_py - 1.0);
      let y_top = (mid_py - span).round() as isize;
      let y_bot = (mid_py + span).round() as isize;
      if let Some((lx, ly)) = prev_top {
        sc.line_plain(lx, ly, px as isize, y_top);
      }
      if let Some((lx, ly)) = prev_bot {
        sc.line_plain(lx, ly, px as isize, y_bot);
      }
      prev_top = Some((px as isize, y_top));
      prev_bot = Some((px as isize, y_bot));
    }
    sc.flush_plain(buf, inner, style);
  });
}

/// Analog CRT vector XY oscilloscope snowflake with faint graticule,
/// continuous sweeping laser trace, strong audio reactivity, and phosphor persistence.
fn draw_crt_snowflake(buf: &mut ratatui::buffer::Buffer, inner: Rect, app: &App) {
  let w = inner.width as usize;
  let h = inner.height as usize;
  if w < 6 || h < 4 {
    return;
  }
  let truecolor = app.user_config.terminal.truecolor;
  let crt_bg = (3u8, 8u8, 6u8);
  draw_crt_graticule(
    buf,
    inner,
    truecolor,
    crt_bg,
    (16, 42, 32),
    (22, 56, 42),
    false,
  );

  let bass = (app.visualizer.smooth(0)
    + app.visualizer.smooth(1)
    + app.visualizer.smooth(2)
    + app.visualizer.smooth(3))
    * 0.25;
  let mid = (app.visualizer.smooth(6)
    + app.visualizer.smooth(8)
    + app.visualizer.smooth(10)
    + app.visualizer.smooth(12))
    * 0.25;
  let high = (app.visualizer.smooth(16)
    + app.visualizer.smooth(18)
    + app.visualizer.smooth(20)
    + app.visualizer.smooth(22))
    * 0.25;
  // Full 0..TAU phase rotation is seamless under 6-fold symmetry (zero wrap glitch).
  let rot = app.visualizer.phase;
  let cx = (w * 2) as f32 * 0.5;
  let cy = (h * 4) as f32 * 0.5;
  let bs = beat_scale(bass, app.visualizer.flux);
  let rad = cx.min(cy) * (0.98 * bs);
  let wave = app.visualizer.wave_smooth();
  let pt = |angle: f32, r_norm: f32, shimmer: f32| -> (isize, isize) {
    let (s, c) = (angle + rot).sin_cos();
    let r = rad * (r_norm + shimmer);
    ((cx + c * r).round() as isize, (cy + s * r).round() as isize)
  };

  VIZ_SCRATCH.with(|cell| {
    let mut sc = cell.borrow_mut();
    sc.prepare_crt(w, h, 0.88, crate::visualizer::VizMode::Snowflake);

    // Ordered continuous vector path: inner hexagon + 6-arm Y-forked snowflake contour
    let mut segs: Vec<((isize, isize), (isize, isize))> = Vec::with_capacity(54);
    let r_hex = 0.28 + 0.10 * bass + 0.05 * mid;
    for k in 0..6 {
      let a0 = (k as f32) * (std::f32::consts::TAU / 6.0) - std::f32::consts::FRAC_PI_2;
      let a1 = ((k + 1) as f32) * (std::f32::consts::TAU / 6.0) - std::f32::consts::FRAC_PI_2;
      segs.push((pt(a0, r_hex, 0.0), pt(a1, r_hex, 0.0)));
    }

    let arm_len = 0.78 + 0.22 * mid;
    let notch_r = arm_len * 0.76;
    let neck_r = 0.48 + 0.10 * bass;
    let neck_half_ang = 0.16;
    let tip_half_ang = 0.22 + 0.08 * mid;
    let mut contour: Vec<(isize, isize)> = Vec::with_capacity(48);
    for k in 0..6 {
      let a = (k as f32) * (std::f32::consts::TAU / 6.0) - std::f32::consts::FRAC_PI_2;
      let valley_a = a - std::f32::consts::TAU / 12.0;
      let wv = wave[(k * 37) % wave.len()] * (0.03 + 0.09 * high);
      contour.push(pt(valley_a, 0.42 + 0.08 * bass, wv * 0.5));
      contour.push(pt(a - neck_half_ang, neck_r, 0.0));
      contour.push(pt(a - tip_half_ang, arm_len * 0.90, wv));
      contour.push(pt(a - tip_half_ang * 0.55, arm_len, wv));
      contour.push(pt(a, notch_r, 0.0));
      contour.push(pt(a + tip_half_ang * 0.55, arm_len, -wv));
      contour.push(pt(a + tip_half_ang, arm_len * 0.90, -wv));
      contour.push(pt(a + neck_half_ang, neck_r, 0.0));
    }
    for i in 0..contour.len() {
      segs.push((contour[i], contour[(i + 1) % contour.len()]));
    }

    // Continuous laser trace sweep along the vector path with phosphor afterglow
    let total = segs.len().max(1);
    let head = ((app.visualizer.phase / std::f32::consts::TAU) * 3.0).fract() * total as f32;
    let surge = (0.30 + 0.45 * bass + 0.25 * app.visualizer.flux).clamp(0.30, 1.0);
    for (idx, &((x0, y0), (x1, y1))) in segs.iter().enumerate() {
      let mut dist = head - idx as f32;
      if dist < 0.0 {
        dist += total as f32;
      }
      let norm = dist / total as f32;
      let energy = if norm < 0.14 {
        1.0
      } else {
        (surge * (1.0 - norm * 0.55)).max(0.38)
      };
      sc.line_crt(x0, y0, x1, y1, energy);
    }

    flush_crt(buf, inner, &sc, (84, 255, 206), crt_bg, truecolor);
  });
}

fn smoothstep_f32(e0: f32, e1: f32, x: f32) -> f32 {
  let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
  t * t * (3.0 - 2.0 * t)
}

/// Beat-synced CRT cusp oscilloscope: symmetric exponential cusp strictly above
/// the X-axis with beat-drop retraction, descending lightning-ray bolt,
/// intense-beat wing arch, 30% phosphor persistence, and cycling neon halo.
fn draw_crt_cusp(buf: &mut ratatui::buffer::Buffer, inner: Rect, app: &App) {
  let w = inner.width as usize;
  let h = inner.height as usize;
  if w < 6 || h < 4 {
    return;
  }
  let truecolor = app.user_config.terminal.truecolor;
  let crt_bg = (4u8, 6u8, 4u8);
  let halo_rgb = hsv_rgb(app.visualizer.cusp_hue_deg / 360.0, 0.88, 1.0);
  let grid_rgb = (18, 42, 24);
  let axis_rgb = (halo_rgb.0 / 2, halo_rgb.1 / 2, halo_rgb.2 / 2);
  let axis_row = draw_crt_graticule_at(
    buf,
    inner,
    truecolor,
    [crt_bg, grid_rgb, axis_rgb],
    true,
    58,
  );

  let energy = app.visualizer.cusp_bass_env.clamp(0.0, 1.0);
  let f = app.visualizer.cusp_beat_phase.clamp(0.0, 0.999);
  let (sweep_u, is_descending, ray_progress) = if f < 0.18 {
    let t = f / 0.18;
    (1.0 - (1.0 - (1.0 - t).powi(3)), false, 0.0)
  } else if f < 0.68 {
    let t = (f - 0.18) / 0.50;
    let ease = 1.0 - (1.0 - t).powf(2.2);
    (ease, true, ease)
  } else {
    (1.0, false, 0.0)
  };
  let horiz_presence = smoothstep_f32(0.45, 0.92, sweep_u);
  let beat_wave_pulse = ((((f - 0.45) / 0.55).clamp(0.0, 1.0)) * std::f32::consts::PI).sin();

  let px_w = w * 2;
  let px_h = h * 4;
  let cx = (px_w as f32) * 0.5;
  let axis_py = ((axis_row - inner.y) * 4 + 2) as f32;
  let baseline_y = axis_py - ((px_h as f32) * 0.10).max(6.0);
  let axis_half_x = (px_w as f32) * 0.42;
  let axis_top_y = (px_h as f32) * 0.12;
  let peak_h = (baseline_y - axis_top_y - 2.0).max(4.0);
  let intense = ((energy - 0.50) / 0.50).clamp(0.0, 1.0);
  let arch_height =
    peak_h * 0.36 * (intense * intense) * (0.55 + 0.45 * beat_wave_pulse) * horiz_presence;

  const N_PTS: usize = 100;
  let end_idx = (sweep_u * (N_PTS - 1) as f32).round() as usize;

  VIZ_SCRATCH.with(|cell| {
    let mut sc = cell.borrow_mut();
    sc.prepare_crt(w, h, 0.30, crate::visualizer::VizMode::Cusp);
    if end_idx >= 1 {
      let body_e = if is_descending { 0.62 } else { 0.88 };
      let ray_len = ((N_PTS as f32 * (0.24 - 0.08 * ray_progress)).round() as usize).max(4);
      let ray_start = end_idx.saturating_sub(ray_len);
      let t_sec = app.visualizer.time as f32;
      let mut prev_r: Option<(isize, isize)> = None;
      let mut prev_l: Option<(isize, isize)> = None;
      for k in 0..=end_idx {
        let u = k as f32 / (N_PTS - 1) as f32;
        let curve_y = (-9.0 * u).exp();
        let bell_arch = (-((u - 0.70) / 0.17).powi(2)).exp();
        let wing_wave = bell_arch * arch_height;
        let mut py_f = (baseline_y - curve_y * peak_h - wing_wave).min(axis_py - 5.0);
        let in_ray = is_descending && end_idx > 4 && k >= ray_start;
        if in_ray {
          let frac = (k - ray_start) as f32 / (end_idx - ray_start).max(1) as f32;
          let env = (frac * std::f32::consts::PI).sin();
          let jit = ((k as f32 * 1.9 + t_sec * 18.0).sin() + (k as f32 * 3.7 - t_sec * 24.0).cos())
            * 0.8
            * env;
          py_f = (py_f + jit).min(axis_py - 5.0);
        }
        let py = py_f.round() as isize;
        let dx = u * axis_half_x;
        let px_r = (cx + dx).round() as isize;
        let px_l = (cx - dx).round() as isize;
        let e = if in_ray || k + 2 >= end_idx {
          1.0
        } else {
          body_e
        };
        if let Some((lx, ly)) = prev_r {
          sc.line_crt(lx, ly, px_r, py, e);
        }
        if let Some((lx, ly)) = prev_l {
          sc.line_crt(lx, ly, px_l, py, e);
        }
        prev_r = Some((px_r, py));
        prev_l = Some((px_l, py));
      }
    } else {
      let apex_y = (baseline_y - peak_h).round() as isize;
      sc.plot_crt(cx.round() as isize, apex_y, 1.0);
    }
    flush_crt_dual(
      buf,
      inner,
      &sc,
      (225, 255, 235),
      halo_rgb,
      crt_bg,
      truecolor,
    );
  });
}

fn crt_bass_mid_high(app: &App) -> (f32, f32, f32) {
  let bass = (app.visualizer.smooth(0)
    + app.visualizer.smooth(1)
    + app.visualizer.smooth(2)
    + app.visualizer.smooth(3))
    * 0.25;
  let mid = (app.visualizer.smooth(6)
    + app.visualizer.smooth(8)
    + app.visualizer.smooth(10)
    + app.visualizer.smooth(12))
    * 0.25;
  let high = (app.visualizer.smooth(16)
    + app.visualizer.smooth(18)
    + app.visualizer.smooth(20)
    + app.visualizer.smooth(22))
    * 0.25;
  (bass, mid, high)
}

/// Multi-petal glowing cyan-white CRT harmonograph starburst.
fn draw_crt_lissajous(buf: &mut ratatui::buffer::Buffer, inner: Rect, app: &App) {
  let w = inner.width as usize;
  let h = inner.height as usize;
  if w < 6 || h < 4 {
    return;
  }
  let truecolor = app.user_config.terminal.truecolor;
  let crt_bg = (2u8, 6u8, 6u8);
  draw_crt_graticule(
    buf,
    inner,
    truecolor,
    crt_bg,
    (14, 38, 36),
    (22, 62, 58),
    false,
  );
  let (bass, mid, high) = crt_bass_mid_high(app);
  let wave = app.visualizer.wave_smooth();
  let bs = beat_scale(bass, app.visualizer.flux);
  let cx = (w * 2) as f32 * 0.5;
  let cy = (h * 4) as f32 * 0.5;
  let rx = cx * (0.94 * bs);
  let ry = cy * (0.94 * bs);
  let rot = app.visualizer.phase * 0.65 + 0.6;
  let (sr, cr) = rot.sin_cos();
  let petals = 5.0;

  VIZ_SCRATCH.with(|cell| {
    let mut sc = cell.borrow_mut();
    sc.prepare_crt(w, h, 0.85, crate::visualizer::VizMode::Lissajous);
    const STEPS: usize = 160;
    for layer in 0..4 {
      let delta = layer as f32 * (0.35 + 0.20 * mid) + app.visualizer.phase;
      let scale = 1.0 - layer as f32 * 0.10;
      let energy = if layer == 0 {
        (0.75 + 0.25 * bass).clamp(0.75, 1.0)
      } else {
        (0.45 + 0.20 * mid - layer as f32 * 0.06).clamp(0.25, 0.90)
      };
      let mut prev: Option<(isize, isize)> = None;
      for s in 0..=STEPS {
        let th = (s as f32 / STEPS as f32) * std::f32::consts::TAU;
        let wv = wave[(s * wave.len() / STEPS) % wave.len()];
        let r = (petals * th + delta).sin() + 0.14 * wv * (0.35 + high);
        let x0 = r * th.cos() * scale;
        let y0 = r * th.sin() * scale * 0.62;
        let px = (cx + (x0 * cr - y0 * sr) * rx).round() as isize;
        let py = (cy + (x0 * sr + y0 * cr) * ry).round() as isize;
        if let Some((lx, ly)) = prev {
          sc.line_crt(lx, ly, px, py, energy);
        }
        prev = Some((px, py));
      }
    }
    flush_crt(buf, inner, &sc, (90, 255, 225), crt_bg, truecolor);
  });
}

/// Nested tilted green-gold orbital rings around a glowing core.
fn draw_crt_vortex(buf: &mut ratatui::buffer::Buffer, inner: Rect, app: &App) {
  let w = inner.width as usize;
  let h = inner.height as usize;
  if w < 6 || h < 4 {
    return;
  }
  let truecolor = app.user_config.terminal.truecolor;
  let crt_bg = (3u8, 6u8, 2u8);
  draw_crt_graticule(
    buf,
    inner,
    truecolor,
    crt_bg,
    (18, 36, 14),
    (30, 58, 22),
    false,
  );
  let (bass, mid, _) = crt_bass_mid_high(app);
  let bs = beat_scale(bass, app.visualizer.flux);
  let cx = (w * 2) as f32 * 0.5;
  let cy = (h * 4) as f32 * 0.5;
  let rad = cx.min(cy) * (0.96 * bs);
  let rot = app.visualizer.phase;

  VIZ_SCRATCH.with(|cell| {
    let mut sc = cell.borrow_mut();
    sc.prepare_crt(w, h, 0.87, crate::visualizer::VizMode::Vortex);
    const RINGS: usize = 9;
    const STEPS: usize = 72;
    for r_i in 0..RINGS {
      let t = r_i as f32 / (RINGS - 1) as f32;
      let a = rad * (0.28 + 0.72 * t);
      let b = a * (0.52 + 0.25 * mid);
      let tilt = 0.55 + t * 0.45 + rot * 0.35;
      let (st, ct) = tilt.sin_cos();
      let off_x = (1.0 - t) * rad * 0.16 * (rot + t * 2.0).cos();
      let off_y = (1.0 - t) * rad * 0.16 * (rot + t * 2.0).sin();
      let energy = if r_i < 2 {
        0.96
      } else {
        0.48 + (1.0 - t) * 0.30
      };
      let mut prev: Option<(isize, isize)> = None;
      for s in 0..=STEPS {
        let th = (s as f32 / STEPS as f32) * std::f32::consts::TAU;
        let ex = a * th.cos();
        let ey = b * th.sin();
        let px = (cx + off_x + ex * ct - ey * st).round() as isize;
        let py = (cy + off_y + ex * st + ey * ct).round() as isize;
        if let Some((lx, ly)) = prev {
          sc.line_crt(lx, ly, px, py, energy);
        }
        prev = Some((px, py));
      }
    }
    flush_crt(buf, inner, &sc, (145, 235, 95), crt_bg, truecolor);
  });
}

/// Rotating warm amber-orange 3D parametric torus wireframe.
fn draw_crt_torus(buf: &mut ratatui::buffer::Buffer, inner: Rect, app: &App) {
  let w = inner.width as usize;
  let h = inner.height as usize;
  if w < 6 || h < 4 {
    return;
  }
  let truecolor = app.user_config.terminal.truecolor;
  let crt_bg = (6u8, 3u8, 1u8);
  draw_crt_graticule(
    buf,
    inner,
    truecolor,
    crt_bg,
    (38, 22, 10),
    (62, 34, 16),
    false,
  );
  let (bass, mid, _) = crt_bass_mid_high(app);
  let bs = beat_scale(bass, app.visualizer.flux);
  let cx = (w * 2) as f32 * 0.5;
  let cy = (h * 4) as f32 * 0.5;
  let scale = cx.min(cy) * (0.62 * bs);
  let r_maj = 1.15f32;
  let r_min = 0.52 + 0.22 * mid;
  let t = app.visualizer.time as f32;
  let (sa, ca) = (t * 0.7).sin_cos();
  let (sb, cb) = (0.65 + t * 0.45).sin_cos();

  VIZ_SCRATCH.with(|cell| {
    let mut sc = cell.borrow_mut();
    sc.prepare_crt(w, h, 0.86, crate::visualizer::VizMode::Torus);
    const LOOPS: usize = 12;
    const STEPS: usize = 48;
    for l in 0..LOOPS {
      let v = (l as f32 / LOOPS as f32) * std::f32::consts::TAU;
      let (sv, cv) = v.sin_cos();
      let mut prev: Option<(isize, isize)> = None;
      for s in 0..=STEPS {
        let u = (s as f32 / STEPS as f32) * std::f32::consts::TAU;
        let (su, cu) = u.sin_cos();
        let x3 = (r_maj + r_min * cv) * cu;
        let y3 = (r_maj + r_min * cv) * su;
        let z3 = r_min * sv;
        let y1 = y3 * ca - z3 * sa;
        let z1 = y3 * sa + z3 * ca;
        let x2 = x3 * cb + z1 * sb;
        let px = (cx + x2 * scale).round() as isize;
        let py = (cy + y1 * scale).round() as isize;
        let energy = if z1 > 0.0 { 0.88 } else { 0.40 };
        if let Some((lx, ly)) = prev {
          sc.line_crt(lx, ly, px, py, energy);
        }
        prev = Some((px, py));
      }
    }
    flush_crt(buf, inner, &sc, (255, 162, 66), crt_bg, truecolor);
  });
}

/// Emerald-mint 3D pinched hyperboloid / hourglass mesh.
fn draw_crt_prism(buf: &mut ratatui::buffer::Buffer, inner: Rect, app: &App) {
  let w = inner.width as usize;
  let h = inner.height as usize;
  if w < 6 || h < 4 {
    return;
  }
  let truecolor = app.user_config.terminal.truecolor;
  let crt_bg = (2u8, 7u8, 4u8);
  draw_crt_graticule(
    buf,
    inner,
    truecolor,
    crt_bg,
    (14, 38, 24),
    (24, 62, 38),
    false,
  );
  let (bass, mid, _) = crt_bass_mid_high(app);
  let bs = beat_scale(bass, app.visualizer.flux);
  let cx = (w * 2) as f32 * 0.5;
  let cy = (h * 4) as f32 * 0.5;
  let scale = cx.min(cy) * (0.94 * bs);
  let rot = app.visualizer.phase;
  let tilt = 0.52f32;
  let (st, ct) = tilt.sin_cos();
  let pinch = 0.28 + 0.22 * mid;

  VIZ_SCRATCH.with(|cell| {
    let mut sc = cell.borrow_mut();
    sc.prepare_crt(w, h, 0.86, crate::visualizer::VizMode::Prism);
    const STRANDS: usize = 16;
    const STEPS: usize = 36;
    for k in 0..STRANDS {
      let phi = (k as f32 / STRANDS as f32) * std::f32::consts::TAU + rot * 0.6;
      let mut prev: Option<(isize, isize)> = None;
      for s in 0..=STEPS {
        let v = (s as f32 / STEPS as f32) * 2.0 - 1.0;
        let r = (pinch + v * v * (1.0 - pinch)).sqrt();
        let ang = phi + v * 1.15;
        let x3 = r * ang.cos();
        let y3 = v * 0.88;
        let z3 = r * ang.sin();
        let px = (cx + (x3 * ct - y3 * st) * scale).round() as isize;
        let py = (cy + (x3 * st + y3 * ct) * scale * 0.85).round() as isize;
        let energy = if z3 > 0.0 { 0.86 } else { 0.44 };
        if let Some((lx, ly)) = prev {
          sc.line_crt(lx, ly, px, py, energy);
        }
        prev = Some((px, py));
      }
    }
    flush_crt(buf, inner, &sc, (88, 255, 178), crt_bg, truecolor);
  });
}

/// Tilted golden-amber 3D spiral disc with blazing center singularity.
fn draw_crt_fibonacci(buf: &mut ratatui::buffer::Buffer, inner: Rect, app: &App) {
  let w = inner.width as usize;
  let h = inner.height as usize;
  if w < 6 || h < 4 {
    return;
  }
  let truecolor = app.user_config.terminal.truecolor;
  let crt_bg = (6u8, 4u8, 1u8);
  draw_crt_graticule(
    buf,
    inner,
    truecolor,
    crt_bg,
    (38, 24, 10),
    (62, 38, 16),
    false,
  );
  let (bass, mid, high) = crt_bass_mid_high(app);
  let wave = app.visualizer.wave_smooth();
  let bs = beat_scale(bass, app.visualizer.flux);
  let cx = (w * 2) as f32 * 0.5;
  let cy = (h * 4) as f32 * 0.5;
  let rx = cx * (0.88 * bs);
  let ry = cy * (0.88 * bs);
  let tilt = -0.34f32;
  let (st, ct) = tilt.sin_cos();
  let flat = 0.36 + 0.18 * mid;
  let rot = app.visualizer.phase * 1.5;

  VIZ_SCRATCH.with(|cell| {
    let mut sc = cell.borrow_mut();
    sc.prepare_crt(w, h, 0.87, crate::visualizer::VizMode::Fibonacci);
    const ARMS: usize = 3;
    const STEPS: usize = 120;
    for arm in 0..ARMS {
      let arm_off = (arm as f32 / ARMS as f32) * std::f32::consts::TAU;
      let mut prev: Option<(isize, isize)> = None;
      for s in 0..=STEPS {
        let t = s as f32 / STEPS as f32;
        let wv = wave[(s * wave.len() / STEPS) % wave.len()];
        let theta = t * std::f32::consts::TAU * 4.5 + rot + arm_off;
        let r = (t + 0.08 * wv * (0.3 + high)).clamp(0.0, 1.1);
        let x0 = r * theta.cos();
        let y0 = r * theta.sin() * flat;
        let px = (cx + (x0 * ct - y0 * st) * rx).round() as isize;
        let py = (cy + (x0 * st + y0 * ct) * ry).round() as isize;
        let energy = if t < 0.18 {
          (0.85 + 0.15 * app.visualizer.flux).clamp(0.85, 1.0)
        } else {
          0.45 + (1.0 - t) * 0.40
        };
        if let Some((lx, ly)) = prev {
          sc.line_crt(lx, ly, px, py, energy);
        }
        prev = Some((px, py));
      }
    }
    flush_crt(buf, inner, &sc, (255, 178, 72), crt_bg, truecolor);
  });
}
