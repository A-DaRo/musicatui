use crate::core::app::{ActiveBlock, App};
use crate::core::pane::Pane;
use crate::core::user_config::{normalize_tick_rate_milliseconds, VisualizerStyle};
use crate::tui::layout::{main_layout_margin, visible_pane_area};
use crate::tui::ui::{head_unit, retro};
use ratatui::{
  layout::{Constraint, Layout, Rect},
  style::{Color, Style},
  symbols::bar,
  text::{Line, Span},
  widgets::{Block, Borders, Paragraph},
  Frame,
};
use std::time::Instant;

/// The analysis screen's two rows: the info strip and the visualizer block.
fn analysis_areas(root: Rect, margin: u16) -> [Rect; 2] {
  root.layout(&Layout::vertical([Constraint::Length(3), Constraint::Min(10)]).margin(margin))
}

/// The visualizer's surrounding block, borders only. `draw` styles and titles
/// it; `visualizer_inner_width` needs it only to measure the border inset.
fn visualizer_block<'a>() -> Block<'a> {
  Block::default().borders(Borders::ALL)
}

/// Inner width of the visualizer block at the current terminal size. The
/// runner picks the analyzer's bar count before a frame exists, so it derives
/// the rect from `app.view.size` through here rather than re-deriving the margin
/// and border inset itself.
///
/// This and `visualizer_bar_count` are only called behind the audio-viz
/// feature gates; slim builds still compile (and test) them. `None` when the
/// visualizer shows neither full screen nor in a pane.
#[allow(dead_code)]
pub fn visualizer_inner_width(app: &App) -> Option<u16> {
  let (root, margin) = if app.get_current_route().active_block == ActiveBlock::Analysis {
    (
      Rect::new(0, 0, app.view.size.width, app.view.size.height),
      main_layout_margin(app),
    )
  } else {
    (visible_pane_area(app, Pane::Visualizer)?, 0)
  };
  let [_, visualizer_area] = analysis_areas(root, margin);
  Some(visualizer_block().inner(visualizer_area).width)
}

pub fn draw(f: &mut Frame<'_>, app: &App) {
  draw_in(f, app, f.area(), main_layout_margin(app));
}

pub fn draw_in(f: &mut Frame<'_>, app: &App, area: Rect, margin: u16) {
  let [info_area, visualizer_area] = analysis_areas(area, margin);

  let white = Style::default().fg(app.user_config.theme.text.into());
  let gray = Style::default().fg(app.user_config.theme.inactive.into());
  let tick_rate = app.user_config.behavior.animation_tick_rate_milliseconds;
  let tick_rate = normalize_tick_rate_milliseconds(tick_rate as i64);
  let visualizer_style = app.user_config.behavior.visualizer_style;
  let style_name = match visualizer_style {
    VisualizerStyle::Cava => "Cava",
    VisualizerStyle::BarGraph => app.strings().screens.bar_graph,
    VisualizerStyle::HeadUnit => app.strings().screens.head_unit,
    VisualizerStyle::AnalogVu => app.strings().screens.analog_vu,
    VisualizerStyle::Winamp => app.strings().screens.winamp,
    VisualizerStyle::PhosphorScope => app.strings().screens.phosphor_scope,
    VisualizerStyle::Outrun => app.strings().screens.outrun,
    VisualizerStyle::RackEq => app.strings().screens.rack_eq,
    VisualizerStyle::Cassette => app.strings().screens.cassette_deck,
  };
  let chart_name = app.strings().screens.spectrum;

  let info_block = Block::default()
    .title(Span::styled(
      app.strings().screens.visualization_title(style_name),
      Style::default().fg(app.user_config.theme.inactive.into()),
    ))
    .borders(Borders::ALL)
    .border_style(Style::default().fg(app.user_config.theme.inactive.into()));

  let bar_chart_title = &app.strings().screens.chart_title(
    chart_name,
    &(1000 / tick_rate).to_string(),
    &app.user_config.keys.back.to_string(),
  );

  let bar_chart_block = visualizer_block()
    .style(white)
    .title(Span::styled(bar_chart_title, gray))
    .border_style(gray);

  // Check if we have spectrum data from local audio capture
  if let Some(ref spectrum) = app.spectrum_data {
    // Info panel with status
    // Use ASCII-safe symbols instead of emojis for Windows compatibility
    let status_text = if app.audio_capture_active {
      app.strings().screens.capturing_audio
    } else {
      app.strings().screens.capture_paused
    };

    let peak = spectrum.bands.iter().copied().fold(0.0f32, f32::max);
    let peak_text = app.strings().screens.peak(&format!("{:.0}", peak * 100.0));

    let texts = vec![Line::from(vec![
      Span::styled(
        status_text,
        Style::default().fg(app.user_config.theme.text.into()),
      ),
      Span::raw("  "),
      Span::styled(
        peak_text,
        Style::default().fg(app.user_config.theme.inactive.into()),
      ),
      Span::raw("  |  "),
      Span::styled(
        app.strings().screens.visualizer_style_hint,
        Style::default().fg(app.user_config.theme.hint.into()),
      ),
    ])];

    let p = Paragraph::new(texts)
      .block(info_block)
      .style(Style::default().fg(app.user_config.theme.text.into()));
    f.render_widget(p, info_area);

    // Calculate inner area for visualizer (within the block borders)
    let inner_area = bar_chart_block.inner(visualizer_area);
    f.render_widget(bar_chart_block, visualizer_area);

    // Render the appropriate visualizer based on user setting
    match visualizer_style {
      VisualizerStyle::BarGraph => render_bar_graph(f, &spectrum.bands, inner_area),
      VisualizerStyle::Cava => render_cava(
        f,
        &spectrum.bands,
        inner_area,
        app.user_config.theme.analysis_bar.into(),
      ),
      VisualizerStyle::HeadUnit => head_unit::render(
        f.buffer_mut(),
        inner_area,
        &spectrum.bands,
        &app.user_config.theme,
        &head_unit_view(app),
        Instant::now(),
      ),
      style => {
        if let Some(retro_style) = retro_style(style) {
          let view = head_unit_view(app);
          let frame = retro::Frame {
            audio: retro::Audio {
              bands: &spectrum.bands,
              wave: &spectrum.wave,
            },
            view: &view,
            now: Instant::now(),
          };
          retro::render(retro_style, f.buffer_mut(), inner_area, &frame);
        }
      }
    }
  } else {
    // No audio capture available
    let no_capture_text = vec![
      Line::from(app.strings().screens.no_capture),
      Line::from(""),
      #[cfg(target_os = "linux")]
      Line::from(app.strings().screens.capture_hint_linux),
      #[cfg(target_os = "windows")]
      Line::from(app.strings().screens.capture_hint_windows),
      #[cfg(target_os = "macos")]
      Line::from(app.strings().screens.capture_hint_macos),
      #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
      Line::from(app.strings().screens.capture_hint_other),
    ];

    let p = Paragraph::new(no_capture_text)
      .block(info_block)
      .style(Style::default().fg(app.user_config.theme.text.into()));
    f.render_widget(p, info_area);

    // Empty bar chart
    let empty_p = Paragraph::new(app.strings().screens.audio_waiting)
      .block(bar_chart_block)
      .style(Style::default().fg(app.user_config.theme.text.into()));
    f.render_widget(empty_p, visualizer_area);
  }
}

/// The retro style a visualizer style draws, if it is one.
fn retro_style(style: VisualizerStyle) -> Option<retro::Retro> {
  match style {
    VisualizerStyle::AnalogVu => Some(retro::Retro::AnalogVu),
    VisualizerStyle::Winamp => Some(retro::Retro::Winamp),
    VisualizerStyle::PhosphorScope => Some(retro::Retro::PhosphorScope),
    VisualizerStyle::Outrun => Some(retro::Retro::Outrun),
    VisualizerStyle::RackEq => Some(retro::Retro::RackEq),
    VisualizerStyle::Cassette => Some(retro::Retro::Cassette),
    VisualizerStyle::Cava | VisualizerStyle::BarGraph | VisualizerStyle::HeadUnit => None,
  }
}

/// The Head Unit readout, from the source-agnostic playback snapshot so it
/// reads the same for every source.
fn head_unit_view(app: &App) -> head_unit::HeadUnitView {
  match crate::infra::media_metadata::current_playback_snapshot(app) {
    Some(snapshot) => head_unit::HeadUnitView {
      title: Some(snapshot.metadata.title),
      progress_ms: Some(snapshot.progress_ms),
      duration_ms: Some(snapshot.metadata.duration_ms).filter(|&d| d > 0),
      is_playing: snapshot.is_playing,
      shuffle: snapshot.shuffle,
      repeat: snapshot
        .repeat
        .is_some_and(|r| r != crate::infra::queue::RepeatMode::Off),
      live: snapshot.is_live,
    },
    None => head_unit::HeadUnitView::default(),
  }
}

/// Render a full-height Braille bar graph with a vertical turbo gradient.
fn render_bar_graph(f: &mut Frame<'_>, bands: &[f32], area: Rect) {
  use colorgrad::Gradient;

  if bands.is_empty() || area.width == 0 || area.height == 0 {
    return;
  }

  const DOTS_PER_ROW: usize = 4;
  const LEFT_DOTS: [u32; 5] = [0x00, 0x40, 0x44, 0x46, 0x47];
  const RIGHT_DOTS: [u32; 5] = [0x00, 0x80, 0xA0, 0xB0, 0xB8];

  let target_width = (area.width as usize) * 2;
  let data = interpolate_bands(bands, target_width);
  let gradient = colorgrad::preset::turbo();
  let total_dots = area.height as usize * DOTS_PER_ROW;
  let buf = f.buffer_mut();

  for (col_idx, chunk) in data.chunks(2).take(area.width as usize).enumerate() {
    let left_dots = (chunk[0].clamp(0.0, 1.0) * total_dots as f64).round() as usize;
    let right_val = chunk.get(1).copied().unwrap_or(0.0);
    let right_dots = (right_val.clamp(0.0, 1.0) * total_dots as f64).round() as usize;
    let column_height = left_dots.max(right_dots).div_ceil(DOTS_PER_ROW);
    let x = area.x + col_idx as u16;

    for row_idx in 0..column_height.min(area.height as usize) {
      let dots_below = row_idx * DOTS_PER_ROW;
      let left = left_dots.saturating_sub(dots_below).min(DOTS_PER_ROW);
      let right = right_dots.saturating_sub(dots_below).min(DOTS_PER_ROW);
      let ch = char::from_u32(0x2800 | LEFT_DOTS[left] | RIGHT_DOTS[right]).unwrap_or(' ');
      let rgba = gradient.at(row_idx as f32 / area.height as f32).to_rgba8();
      let y = area.y + area.height - 1 - row_idx as u16;
      buf[(x, y)]
        .set_char(ch)
        .set_fg(Color::Rgb(rgba[0], rgba[1], rgba[2]));
    }
  }
}

/// Linearly interpolate band values onto `target_width` points. Bands normally
/// already arrive at Braille resolution (2 per cell, requested by the runner),
/// in which case this is an exact copy. They fall short when the analyzer caps
/// the count at what the sample rate supports (513 at 44.1/48 kHz, i.e.
/// terminals wider than ~257 columns) or when a style switch or resize lags a
/// frame; stretching keeps the right side from going blank, since the widget
/// draws left-aligned.
fn interpolate_bands(bands: &[f32], target_width: usize) -> Vec<f64> {
  if bands.is_empty() {
    return vec![0.0; target_width];
  }
  if bands.len() == 1 {
    return vec![f64::from(bands[0]); target_width];
  }

  let mut result = Vec::with_capacity(target_width);
  let scale = (bands.len() - 1) as f64 / (target_width - 1).max(1) as f64;

  for i in 0..target_width {
    let pos = i as f64 * scale;
    let idx = pos.floor() as usize;
    let frac = pos - idx as f64;

    let value = if idx + 1 < bands.len() {
      f64::from(bands[idx]) * (1.0 - frac) + f64::from(bands[idx + 1]) * frac
    } else {
      f64::from(bands[idx.min(bands.len() - 1)])
    };

    result.push(value);
  }

  result
}

/// Bar glyphs from empty to full block, indexed by filled eighths (0-8):
/// ratatui's own nine-level bar set, with a blank for the empty cell.
const EIGHTH_GLYPHS: [&str; 9] = [
  bar::NINE_LEVELS.empty,
  bar::NINE_LEVELS.one_eighth,
  bar::NINE_LEVELS.one_quarter,
  bar::NINE_LEVELS.three_eighths,
  bar::NINE_LEVELS.half,
  bar::NINE_LEVELS.five_eighths,
  bar::NINE_LEVELS.three_quarters,
  bar::NINE_LEVELS.seven_eighths,
  bar::NINE_LEVELS.full,
];

/// Total filled eighths for a bar value in a column `rows` cells tall, with
/// cava's idle floor of one eighth (the signature resting line). u32 math:
/// rows * 8 would overflow u16 on pathological (>8191-row) terminal heights.
fn bar_eighths(value: f32, rows: u16) -> u32 {
  let max_eighths = u32::from(rows) * 8;
  let total = (value.clamp(0.0, 1.0) * max_eighths as f32) as u32;
  total.clamp(1, max_eighths)
}

/// Eighths filled (0-8) in the cell `row` rows above the column's bottom.
fn cell_eighths(total_eighths: u32, row: u16) -> u32 {
  total_eighths.saturating_sub(u32::from(row) * 8).min(8)
}

/// Cap on the cava style's bar count: the classic cava look at a normal font.
/// Past this the renderer widens bars to fill the terminal, so dense fonts get
/// chunky columns instead of one pencil bar per 3 columns.
#[allow(dead_code)]
const MAX_CAVA_BARS: usize = 40;

/// cava's own bar geometry, 2 columns of bar plus a 1-column gap. It is the
/// floor for `cava_bar_layout`, and the divisor `visualizer_bar_count` uses to
/// pick a count that fits.
const CAVA_BAR_FOOTPRINT: u16 = 3;

/// Bars the analyzer should produce for the visualizer block's `inner_width`.
/// Each style has its own geometry; the analyzer clamps counts its sample rate
/// cannot support, and renderers draw from `bands.len()`, so a stale count
/// during a resize race only mis-sizes one frame.
#[allow(dead_code)]
pub fn visualizer_bar_count(style: VisualizerStyle, inner_width: u16) -> usize {
  let inner_width = usize::from(inner_width);
  match style {
    // Braille has 2x horizontal resolution: one real bar per half-cell.
    VisualizerStyle::BarGraph => (inner_width * 2).max(2),
    // Below ~120 columns this degrades to exactly cava's auto rule.
    VisualizerStyle::Cava => {
      ((inner_width + 1) / usize::from(CAVA_BAR_FOOTPRINT)).clamp(2, MAX_CAVA_BARS)
    }
    // One bar per band and channel: the renderer folds the mirrored halves.
    VisualizerStyle::HeadUnit => head_unit::band_count() * 2,
    style => retro_style(style).map_or(2, retro::Retro::bar_count),
  }
}

/// Bar width and spacing for the cava style. The bar count is capped at
/// `MAX_CAVA_BARS`, so bars widen with the terminal to fill the area at
/// roughly cava's 2:1 bar-to-gap ratio, with `CAVA_BAR_FOOTPRINT` as the floor.
fn cava_bar_layout(inner_width: u16, bars: u16) -> (u16, u16) {
  if bars == 0 {
    return (CAVA_BAR_FOOTPRINT - 1, 1);
  }
  // u32 internals, footprint capped at the width: keeps the math (and the
  // renderer's bar_width + spacing sums) off u16 overflow at any input.
  let floor = u32::from(CAVA_BAR_FOOTPRINT);
  let footprint = ((u32::from(inner_width) + 1) / u32::from(bars))
    .clamp(floor, u32::from(inner_width).max(floor));
  let spacing = ((footprint + 1) / floor).max(1);
  ((footprint - spacing) as u16, spacing as u16)
}

/// Render cava-style visualization: one independent bar per band drawn in
/// eighth blocks, widened to fill the width (see `cava_bar_layout`), centered.
fn render_cava(f: &mut Frame<'_>, bands: &[f32], area: Rect, color: Color) {
  if bands.is_empty() || area.width == 0 || area.height == 0 {
    return;
  }

  let (bar_width, spacing) = cava_bar_layout(area.width, bands.len() as u16);
  let step = bar_width + spacing;
  let drawn_width = (bands.len() as u16) * step - spacing;
  let x_offset = area.width.saturating_sub(drawn_width) / 2;
  let style = Style::default().fg(color);
  let buf = f.buffer_mut();

  for (i, &value) in bands.iter().enumerate() {
    let x0 = area.x + x_offset + (i as u16) * step;
    // Clip bars that no longer fit (the bar count lags one frame on resize).
    if x0 + bar_width > area.x + area.width {
      break;
    }

    let total_eighths = bar_eighths(value, area.height);
    for row in 0..area.height {
      let filled = cell_eighths(total_eighths, row);
      if filled == 0 {
        break;
      }
      let glyph = EIGHTH_GLYPHS[filled as usize];
      let y = area.y + area.height - 1 - row;
      for dx in 0..bar_width {
        buf[(x0 + dx, y)].set_symbol(glyph).set_style(style);
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn bar_eighths_has_cavas_idle_floor() {
    assert_eq!(bar_eighths(0.0, 10), 1);
  }

  #[test]
  fn bar_eighths_fills_the_column_at_full_scale() {
    assert_eq!(bar_eighths(1.0, 10), 80);
  }

  #[test]
  fn bar_eighths_clamps_overshoot() {
    assert_eq!(bar_eighths(1.7, 10), 80);
  }

  #[test]
  fn cava_bar_layout_widens_bars_to_fill_dense_terminals() {
    // 216 columns, 40 bars: 5 columns per bar -> 3-wide bars, 2-wide gaps.
    assert_eq!(cava_bar_layout(216, 40), (3, 2));
    // 400 columns: 10 per bar -> 7-wide bars, 3-wide gaps (~2:1 holds).
    assert_eq!(cava_bar_layout(400, 40), (7, 3));
  }

  #[test]
  fn cava_bar_layout_floors_at_cavas_own_geometry() {
    // Exactly enough room for 40 bars at cava's default 2+1 geometry.
    assert_eq!(cava_bar_layout(119, 40), (2, 1));
    // Narrow terminals (fewer bars requested) keep the 2+1 default.
    assert_eq!(cava_bar_layout(80, 27), (2, 1));
    // Too narrow to fit: geometry floors at 2+1 and the renderer clips.
    assert_eq!(cava_bar_layout(5, 40), (2, 1));
  }

  #[test]
  fn cell_glyphs_build_bottom_up() {
    // 11 eighths in a 3-row column: full block, then three eighths, then air.
    let glyphs: Vec<&str> = (0..3)
      .map(|row| EIGHTH_GLYPHS[cell_eighths(11, row) as usize])
      .collect();
    assert_eq!(glyphs, vec!["█", "▃", " "]);
  }

  #[test]
  fn visualizer_bar_count_follows_each_styles_geometry() {
    // BarGraph gets two Braille bars per cell.
    assert_eq!(visualizer_bar_count(VisualizerStyle::BarGraph, 100), 200);

    // Cava: one bar per 3 columns (bar width 2 + spacing 1).
    assert_eq!(visualizer_bar_count(VisualizerStyle::Cava, 80), 27);
  }

  #[test]
  fn visualizer_bar_count_clamps_degenerate_widths() {
    // Zero-width terminals still request a drawable minimum.
    assert_eq!(visualizer_bar_count(VisualizerStyle::Cava, 0), 2);
    assert_eq!(visualizer_bar_count(VisualizerStyle::BarGraph, 0), 2);

    // The bar cap holds on wide terminals and dense fonts.
    assert_eq!(visualizer_bar_count(VisualizerStyle::Cava, 4000), 40);
    assert_eq!(visualizer_bar_count(VisualizerStyle::Cava, 216), 40);
  }

  #[test]
  fn requested_bar_count_and_drawn_geometry_agree() {
    // The two halves of the cava contract: the count the runner asks for must
    // fit the width the renderer lays it out in, at every width.
    for inner_width in [20u16, 40, 80, 119, 120, 216, 400] {
      let bars = visualizer_bar_count(VisualizerStyle::Cava, inner_width) as u16;
      let (bar_width, spacing) = cava_bar_layout(inner_width, bars);
      let drawn = bars * (bar_width + spacing) - spacing;
      assert!(
        drawn <= inner_width,
        "{bars} bars drawn as {drawn} columns overflow width {inner_width}"
      );
    }
  }

  #[test]
  fn spectrum_title_names_the_configured_back_key() {
    use crate::tui::event::Key;
    use ratatui::{backend::TestBackend, Terminal};

    let mut app = App::default();
    app.user_config.keys.back = Key::Char('x');

    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    terminal.draw(|f| draw(f, &app)).unwrap();
    let buffer = terminal.backend().buffer();
    let content: String = (0..30)
      .flat_map(|y| (0..120).map(move |x| (x, y)))
      .filter_map(|(x, y)| buffer.cell((x, y)).map(|c| c.symbol().to_string()))
      .collect();

    assert!(
      content.contains("Press x to exit"),
      "spectrum title should name the rebound back key: {content}"
    );
    assert!(
      !content.contains("Press q to exit"),
      "spectrum title must not still show the default key: {content}"
    );
  }
}
