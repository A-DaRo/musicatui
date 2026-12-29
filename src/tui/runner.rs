use crate::core::app::{self, ActiveBlock, App, InputContext, RouteId};
use crate::core::driver::{Driver, TickEnv};
use crate::core::pane::Pane;
use crate::core::user_config::UserConfig;
use crate::runtime::attach;
use crate::tui::event::{self, Key};
use crate::tui::handlers;
use crate::tui::ui;
use anyhow::Result;
use crossterm::{
  event::{
    DisableMouseCapture, EnableMouseCapture, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
  },
  execute,
  terminal::{supports_keyboard_enhancement, SetTitle},
};
use log::info;
use ratatui::DefaultTerminal;
use std::{
  io::stdout,
  sync::Arc,
  time::{Duration, Instant},
};
use tokio::sync::Mutex;

/// Whether the terminal renders real pixels. False until the renderer is
/// initialized, and always false in a decode-only build (`art-decode` without
/// `cover-art`), where art is fetched solely for the adaptive theme.
#[cfg(feature = "art-decode")]
fn cover_art_full_image_support() -> bool {
  #[cfg(feature = "cover-art")]
  {
    crate::tui::cover_art::full_image_support()
  }
  #[cfg(not(feature = "cover-art"))]
  {
    false
  }
}

/// The runner normally handles the configurable back key before `handle_app`.
/// Help's inline filter must get first chance while it is being edited (so `q`
/// can be query text), when opening the filter, and when Esc should clear a
/// confirmed filter rather than close Help.
/// Ctrl+h opens the page of every command from any screen, a text field included. It does not
/// open over the exit prompt or a modal that takes every key, and it closes the page when open.
fn opens_keys_page_on_ctrl_h(app: &App, active_block: ActiveBlock) -> bool {
  active_block != ActiveBlock::ExitPrompt
    && !app.view.help_everything
    && app.save_overlay().is_none()
    && app.link_overlay().is_none()
    && app.plugin_popup.is_none()
}

fn help_menu_captures_key_before_back(app: &App, key: Key) -> bool {
  app.get_current_route().active_block == ActiveBlock::HelpMenu
    && (app.view.help_everything
      || app.view.help_filter_editing
      || key == app.user_config.keys.search
      || (key == Key::Esc && !app.view.help_filter.is_empty()))
}

/// An open plugin popup gets every key, the back key included.
fn modal_captures_key_before_back(app: &App) -> bool {
  app.plugin_popup.is_some()
}

/// The import prompt takes text: while it is up, a typed `q` is the letter, not "back".
fn import_prompt_captures_key_before_back(app: &App) -> bool {
  app.get_current_route().active_block == ActiveBlock::Input
    && app.view.input_context == InputContext::ImportPlaylist
}

/// Blocks that must see the configurable back key *before* the runner acts on it
/// themselves. Ordering is the whole point, so this is one predicate rather than
/// two conditions spelled out at the call site: a screen that is missing here has
/// its route popped instead of receiving the key, however well its own handler
/// copes with it.
fn key_reaches_handlers_before_back(app: &App, key: Key) -> bool {
  if app.view.palette_open {
    return true;
  }
  if player_find_captures_key_before_back(app) {
    return true;
  }
  if app.link_overlay().is_some() {
    return true;
  }
  if import_prompt_captures_key_before_back(app) {
    return true;
  }
  if modal_captures_key_before_back(app) {
    return true;
  }
  if handlers::playlist_picker_captures_key(app, key) {
    return true;
  }
  // Esc leaves the Player's copies row before it can leave the view.
  if key == Key::Esc && app.player_copy_focus().is_some() {
    return true;
  }
  help_menu_captures_key_before_back(app, key)
}

/// The find chooser takes every key, Esc included, until it closes.
fn player_find_captures_key_before_back(app: &App) -> bool {
  app.player_find().is_some()
}

/// Returns the cursor position when the focused search box is drawable.
fn frame_cursor_position(app: &App, active_block: ActiveBlock) -> Option<(u16, u16)> {
  if active_block != ActiveBlock::Input {
    return None;
  }

  // The two text fields drawn inside the content area place their own cursor: the combined
  // search's query banner and the one-line new playlist prompt on Home.
  let route = app.get_current_route().id.clone();
  if route == RouteId::Search || route == RouteId::Home {
    let content = crate::tui::layout::compute_main_layout(app)?.content;
    let position = match route {
      RouteId::Search => ui::search::banner_cursor(app, content),
      _ => ui::home::prompt_cursor(app, content),
    };
    if position.is_some() {
      return position;
    }
  }

  let input = crate::tui::layout::compute_main_layout(app)?.input?;
  if input.width < 3 || input.height < 3 {
    return None;
  }

  Some((
    input.x + 1 + app.view.input_cursor_position - app.view.input_scroll_offset.get(),
    input.y + 1,
  ))
}

/// Whether this frame moves and needs the animation tick rate.
fn animation_active(app: &App) -> bool {
  let current_route = app.get_current_route();
  // A pane animates only while it moves: the visualizer while a track
  // plays or its bars fall, the lyrics while they follow playback, ease,
  // or are browsed by hand.
  let pane_shows = |pane| crate::tui::layout::visible_pane_area(app, pane).is_some();
  let lyrics_pane_moves = app.playing_as_of_last_tick()
    || app.view.lyrics_view.is_easing()
    || app.view.lyrics_view.manual_index.is_some();
  current_route.active_block == ActiveBlock::Analysis
    || (app.visualizer_moves() && pane_shows(Pane::Visualizer))
    || ((current_route.id == RouteId::LyricsView
      || (lyrics_pane_moves && pane_shows(Pane::Lyrics)))
      && app.lyrics_status() == crate::core::app::LyricsStatus::Found)
    || app.theme_fade_active()
    || crate::tui::ui::playback_marks::marks_are_moving(app)
}

/// Draw one frame of the screen that `active_block` names.
fn draw_frame(f: &mut ratatui::Frame<'_>, app: &mut App, active_block: ActiveBlock) {
  use ratatui::{prelude::Style, widgets::Block};
  // The layout reads `app.view.size`, so it must be the size of this frame.
  sync_viewport(app, f.area());
  if active_block == ActiveBlock::HelpMenu {
    ui::ensure_help_menu_model(app);
  }
  f.render_widget(
    Block::default().style(Style::default().bg(app.user_config.theme.background.into())),
    f.area(),
  );

  match active_block {
    ActiveBlock::HelpMenu => ui::draw_help_menu(f, app),
    ActiveBlock::Queue => ui::draw_queue(f, app),
    ActiveBlock::Error => ui::draw_error_screen(f, app),
    ActiveBlock::SourcePicker => ui::draw_source_picker(f, app),
    ActiveBlock::Analysis => ui::audio_analysis::draw(f, app),
    ActiveBlock::LyricsView => ui::draw_lyrics_view(f, app),
    ActiveBlock::MiniPlayer => ui::draw_miniplayer(f, app),
    #[cfg(feature = "cover-art")]
    ActiveBlock::CoverArtView => ui::draw_cover_art_view(f, app),
    ActiveBlock::ExitPrompt => ui::draw_exit_prompt(f, app),
    ActiveBlock::Settings => ui::settings::draw_settings(f, app),
    ActiveBlock::PluginScreen => ui::draw_plugin_screen(f, app),
    _ => ui::draw_main_layout(f, app),
  }

  // Plugin popup overlays every screen.
  ui::draw_plugin_popup(f, app);

  // Command palette (`:`) overlay.
  if app.view.palette_open {
    draw_command_palette(f, app);
  }

  // Cursor management lives inside the frame: ratatui shows and moves the
  // terminal cursor when a widget requests a position and hides it when
  // none does. The old post-draw hide/show pair ran on every animation
  // frame (16 ms on Home), and the alternating toggle reset the
  // terminal's blink phase each frame, so the cursor strobed.
  if let Some(position) = frame_cursor_position(app, active_block) {
    f.set_cursor_position(position);
  }
}

fn draw_command_palette(f: &mut ratatui::Frame<'_>, app: &App) {
  use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph},
  };
  let area = f.area();
  let width = area.width.clamp(20, 60);
  let height = area.height.clamp(6, 14);
  let x = area.x + (area.width.saturating_sub(width)) / 2;
  let y = area.y + (area.height.saturating_sub(height)) / 2;
  let popup = Rect::new(x, y, width, height);
  f.render_widget(Clear, popup);

  let entries = handlers::palette_entries();
  let ranked = crate::core::palette::rank_entries(&entries, &app.view.palette_query);
  let mut lines = vec![Line::from(vec![
    Span::styled(": ", Style::default().fg(app.user_config.theme.hint.into())),
    Span::raw(app.view.palette_query.clone()),
  ])];
  let max_rows = height.saturating_sub(3) as usize;
  for (idx, entry) in ranked.iter().take(max_rows).enumerate() {
    let selected = idx == app.view.palette_cursor;
    let style = if selected {
      Style::default()
        .fg(app.user_config.theme.active.into())
        .add_modifier(Modifier::BOLD)
    } else {
      Style::default().fg(app.user_config.theme.text.into())
    };
    let text = if entry.key_hint.is_empty() {
      format!("{} {}", if selected { ">" } else { " " }, entry.label)
    } else {
      format!(
        "{} {} [{}]",
        if selected { ">" } else { " " },
        entry.label,
        entry.key_hint
      )
    };
    lines.push(Line::styled(text, style));
  }
  let block = Block::default()
    .title(" Command Palette ")
    .borders(Borders::ALL)
    .border_style(Style::default().fg(app.user_config.theme.active.into()))
    .style(Style::default().bg(app.user_config.theme.background.into()));
  f.render_widget(Paragraph::new(lines).block(block), popup);
}

/// Store the size of the frame to draw and update what depends on it.
fn sync_viewport(app: &mut App, area: ratatui::layout::Rect) {
  let size = crate::core::geometry::Viewport {
    width: area.width,
    height: area.height,
  };
  if app.view.size == size {
    return;
  }
  app.view.help_menu_offset = 0;
  app.view.help_menu_page = 0;
  app.view.size = size;

  app.view.help_menu_max_lines = (size.height as u32).saturating_sub(8);
}

/// One keypress, from the runner's event loop. Returns `true` when the user asked
/// to quit and the loop must break.
///
/// Extracted from the loop so the ordering of these branches is testable: the bug
/// this guards against is not "does the DJ handler cope with `q`" but "does `q`
/// ever get as far as the DJ handler". `Key::Ctrl('c')` stays at the call site,
/// because it is an unconditional quit that predates any of this.
pub(crate) fn dispatch_key(key: Key, app: &mut App) -> bool {
  let key = match key.plain_arrow() {
    Some(plain) if !handlers::pane_arrows_apply(app) => plain,
    _ => key,
  };
  let current_active_block = app.get_current_route().active_block;

  if key == Key::Ctrl('h') && opens_keys_page_on_ctrl_h(app, current_active_block) {
    handlers::open_keys_page(app);
  } else if current_active_block == ActiveBlock::ExitPrompt {
    match key {
      Key::Enter | Key::Char('y') | Key::Char('Y') => {
        let stops = app.view.exit_prompt_stops;
        app.view.exit_prompt_stops = false;
        // `Q` stops and quits; a plain exit prompt detaches while something plays.
        if !stops && attach::detach_instead_of_quit(keeps_playing(app)) {
          app.pop_navigation_stack();
          app.set_status_message("Detached: playback continues", 4);
          attach::detach_client();
          return false;
        }
        app.close_io_channel();
        return true;
      }
      Key::Esc | Key::Char('n') | Key::Char('N') => {
        app.view.exit_prompt_stops = false;
        app.pop_navigation_stack();
      }
      _ if key != Key::Unknown && key == app.user_config.keys.back => {
        app.view.exit_prompt_stops = false;
        app.pop_navigation_stack();
      }
      _ => {}
    }
  } else if current_active_block == ActiveBlock::Input {
    handlers::input_handler(key, app);
  } else if key_reaches_handlers_before_back(app, key) {
    handlers::handle_app(key, app);
  } else if key != Key::Unknown && key == app.user_config.keys.quit_or_detach {
    // `q` acts at once: detach while something plays or is queued, quit when idle.
    if attach::detach_instead_of_quit(keeps_playing(app)) {
      app.set_status_message("Detached: playback continues", 4);
      attach::detach_client();
      return false;
    }
    app.close_io_channel();
    return true;
  } else if key != Key::Unknown && key == app.user_config.keys.quit_and_stop {
    // `Q` stops and quits immediately when idle, and asks only while something plays.
    if keeps_playing(app) {
      app.view.exit_prompt_stops = true;
      app.push_navigation_stack(RouteId::ExitPrompt, ActiveBlock::ExitPrompt);
    } else {
      app.close_io_channel();
      return true;
    }
  } else if key != Key::Unknown && key == app.user_config.keys.back {
    if !handlers::leave_focused_pane(app) {
      if current_active_block == ActiveBlock::Settings {
        handlers::handle_app(key, app);
      } else if let ActiveBlock::Dialog(dialog_context) = current_active_block {
        handlers::dismiss_dialog(app, dialog_context);
      } else if app.get_current_route().active_block != ActiveBlock::Input {
        app.go_back();
      }
    }
  } else {
    handlers::handle_app(key, app);
  }
  false
}

/// The tick of a UI that no one sees: the driver still runs, about once a second.
const DETACHED_TICK_MILLISECONDS: u64 = 1000;
/// The tick of an idle attached UI (no animation, nothing playing, no status message).
const IDLE_TICK_MILLISECONDS: u64 = 1000;

/// How long a detached UI with nothing to play waits before it exits.
const DETACHED_IDLE_EXIT: Duration = Duration::from_secs(30);

/// Whether something plays, is paused or is queued: what keeps a detached UI running.
pub(crate) fn keeps_playing(app: &App) -> bool {
  app.active_decoded_source() || app.play_queue_has_next()
}

/// Whether a detached UI has had nothing to play for [`DETACHED_IDLE_EXIT`].
async fn detached_idle_too_long(app: &Arc<Mutex<App>>, idle_since: &mut Option<Instant>) -> bool {
  if keeps_playing(&*app.lock().await) {
    *idle_since = None;
    return false;
  }
  idle_since.get_or_insert_with(Instant::now).elapsed() >= DETACHED_IDLE_EXIT
}

/// The terminal state `start_ui` leaves for the exit path; fields drop in the order the old locals did.
pub struct TerminalSession {
  _events: event::Events,
  _terminal: DefaultTerminal,
  keyboard_enhancement_enabled: bool,
}

impl TerminalSession {
  /// Undoes the terminal setup of `start_ui`.
  pub fn restore(&self, driver: &mut Driver) {
    if let Some(title) = driver.window_title_reset() {
      let _ = execute!(stdout(), SetTitle(title));
    }
    let _ = execute!(stdout(), DisableMouseCapture);
    if self.keyboard_enhancement_enabled {
      let _ = execute!(stdout(), PopKeyboardEnhancementFlags);
    }
    ratatui::restore();
  }
}

/// Runs the terminal loop; the returned session keeps the terminal alive until the exit path restores it.
pub async fn start_ui(
  user_config: UserConfig,
  app: &Arc<Mutex<App>>,
  driver: &mut Driver,
) -> Result<TerminalSession> {
  let mut terminal = ratatui::init();
  // Probe the terminal's image protocol only now that the terminal is set up;
  // `App` construction must not touch stdout.
  #[cfg(feature = "cover-art")]
  crate::tui::cover_art::init_renderer();
  execute!(stdout(), EnableMouseCapture)?;
  let keyboard_enhancement_supported = supports_keyboard_enhancement().unwrap_or(false);
  let keyboard_enhancement_enabled = keyboard_enhancement_supported
    && execute!(
      stdout(),
      PushKeyboardEnhancementFlags(
        KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
          | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS
          | KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES
      )
    )
    .is_ok();
  if keyboard_enhancement_enabled {
    info!("enabled keyboard enhancement flags");
  }
  attach::set_keyboard_enhancement(keyboard_enhancement_enabled);
  {
    let mut app = app.lock().await;
    // The startup screen lists the playlists file and the autoplay mixes at launch.
    app.load_home_on_launch();
    app.view.terminal_input_caps.keyboard_enhancement_supported = keyboard_enhancement_supported;
    app.view.terminal_input_caps.keyboard_enhancement_enabled = keyboard_enhancement_enabled;
    app.view.terminal_input_caps.ctrl_punct_reliable = app::CapabilityState::Unknown;
    app.keep_pane_focus_in_layout();
    app.open_now_playing_panel_on_startup();
  }
  let mut route_depth = app.lock().await.navigation_depth();

  let mut events = event::Events::new(user_config.behavior.tick_rate_milliseconds);
  // A termination signal quits through the same exit path as the quit key: the session is saved,
  // playback is stopped and the instance lock is released. Installed before the first frame.
  #[cfg(unix)]
  match event::ShutdownSignals::install() {
    Ok(mut signals) => {
      let signal_tx = events.sender();
      tokio::spawn(async move {
        let name = signals.recv().await;
        let _ = signal_tx.send(event::Event::Signal(name));
      });
    }
    Err(error) => log::warn!("[ui] cannot listen for termination signals: {error}"),
  }
  let inspector = crate::tui::dev_inspect::Inspector::from_env(events.sender());
  let mut pending_snapshot = None;

  let mut is_first_render = true;
  let mut needs_redraw = true;
  let mut last_redraw = Instant::now();
  let mut last_status_shown = false;
  let mut last_loading = false;
  let mut last_route = None;
  // While the server runs with no client: since when nothing has played.
  let mut idle_since: Option<Instant> = None;

  loop {
    // A client attached after the first sees a blank screen: draw all of it once.
    if attach::take_redraw() {
      // `resize` clears the screen and the back buffer without asking the terminal where its
      // cursor is (`clear` asks, and a terminal that does not answer would end the UI).
      let size = terminal.size()?;
      terminal.resize(ratatui::layout::Rect::new(0, 0, size.width, size.height))?;
      needs_redraw = true;
    }
    let attached = attach::attached();
    let title_update = if !attached {
      // No one sees the screen: skip the frame and tick slowly, the driver keeps playing.
      events.set_tick_rate(DETACHED_TICK_MILLISECONDS);
      None
    } else {
      let mut app = app.lock().await;

      handlers::show_main_for_new_screen(&mut app, route_depth);
      route_depth = app.navigation_depth();

      let route_id = app.get_current_route().id.clone();
      let active_block = app.get_current_route().active_block;
      let status_shown = app.status_message().is_some();
      let loading = app.is_loading;
      let animating = animation_active(&app);
      let playing = app.active_decoded_source();
      let route_key = (route_id.clone(), active_block);
      let state_changed = status_shown != last_status_shown
        || loading != last_loading
        || last_route.as_ref() != Some(&route_key);
      let should_draw = needs_redraw
        || animating
        || playing
        || status_shown
        || state_changed
        || last_redraw.elapsed() >= Duration::from_secs(1);

      if should_draw {
        // Drop protocol caches for art the store no longer holds; rebuilds are
        // lazy, so this is a no-op whenever the art is unchanged.
        #[cfg(feature = "cover-art")]
        crate::tui::cover_art::sync(&app.cover_art);

        // The cursor must be invisible while the frame diff is written. Ratatui
        // applies the diff first and shows or hides the cursor afterwards, so a
        // cursor left visible by the previous frame travels over every freshly
        // written cell run and shows up as a strobing block inside the animated
        // banner. Hide it here; the draw closure below re-shows it at the input
        // position after the write.
        terminal.hide_cursor()?;

        let frame = terminal.draw(|f| draw_frame(f, &mut app, active_block))?;
        if let (Some(inspector), Some(snapshot)) = (&inspector, pending_snapshot.take()) {
          let route = format!("{:?}/{:?}", route_id, active_block);
          inspector.write_frame(&snapshot, &route, frame.buffer);
        }
        needs_redraw = false;
        last_redraw = Instant::now();
        last_status_shown = status_shown;
        last_loading = loading;
        last_route = Some(route_key);
      }

      let current_tick_rate = if animating {
        app.user_config.behavior.animation_tick_rate_milliseconds
      } else if playing || status_shown || loading {
        app.user_config.behavior.tick_rate_milliseconds
      } else {
        IDLE_TICK_MILLISECONDS
      };
      events.set_tick_rate(current_tick_rate);

      driver.next_window_title(&app)
    };
    if let Some(title) = title_update {
      execute!(stdout(), SetTitle(title.as_str()))?;
    }

    match events.next()? {
      event::Event::Input(key) => {
        needs_redraw = true;
        let mut app = app.lock().await;
        if key == Key::Ctrl('c') {
          app.close_io_channel();
          break;
        }

        // `break` before the scripting hook below, not after: a quit must not run
        // one more round of pending plugin commands on its way out.
        if dispatch_key(key, &mut app) {
          break;
        }
        driver.run_pending_script_commands(&mut app);
      }
      event::Event::Snapshot(snapshot) => {
        pending_snapshot = Some(snapshot);
        needs_redraw = true;
      }
      event::Event::TerminalLost => {
        log::warn!("[ui] the terminal is gone; quitting in order");
        break;
      }
      event::Event::Signal(name) => {
        log::info!("[ui] {name} received; quitting in order");
        break;
      }
      event::Event::Mouse(mouse) => {
        needs_redraw = true;
        let mut app = app.lock().await;
        if !app.user_config.behavior.disable_mouse_inputs {
          handlers::mouse_handler(mouse, &mut app);
        }
      }
      event::Event::Tick(elapsed) => {
        if attached {
          // The idle time counts from the moment the last client left, not from startup.
          idle_since = None;
        } else if detached_idle_too_long(app, &mut idle_since).await {
          log::info!("[ui] nothing plays and no client is attached; exiting");
          app.lock().await.close_io_channel();
          break;
        }
        // The frontend owns the macOS main thread, so its run loop is pumped
        // here rather than by the driver.

        let mut app = app.lock().await;
        // The frame counter the equalizer and the spinner cycle on.
        app.view.animation_tick = app.view.animation_tick.wrapping_add(1);
        // The visualizer bar count is frontend geometry (terminal width and
        // layout margin), so it is resolved here and injected.
        #[cfg(any(feature = "audio-viz", feature = "audio-viz-cpal"))]
        let viz_bars = ui::audio_analysis::visualizer_inner_width(&app).map(|width| {
          ui::audio_analysis::visualizer_bar_count(app.user_config.behavior.visualizer_style, width)
        });
        driver.tick(
          &mut app,
          elapsed,
          TickEnv {
            now: Instant::now(),
            #[cfg(any(feature = "audio-viz", feature = "audio-viz-cpal"))]
            viz: viz_bars.map(crate::core::driver::VizNeed::Bars),
            #[cfg(feature = "art-decode")]
            cover_art_full_image_support: cover_art_full_image_support(),
          },
        );
      }
    }

    if is_first_render {
      let mut app = app.lock().await;
      driver.dispatch_startup(&mut app);
      is_first_render = false;
    }
  }

  Ok(TerminalSession {
    _events: events,
    _terminal: terminal,
    keyboard_enhancement_enabled,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::action::Action;
  use crate::core::app::DialogContext;
  use crate::core::geometry::Viewport;
  use crate::core::plugin_api::PluginPopup;
  use std::sync::mpsc::channel;

  fn search_app(width: u16, height: u16) -> App {
    let mut app = app();
    app.view.size = Viewport { width, height };
    app.view.input_cursor_position = 7;
    app.view.input_scroll_offset.set(2);
    app
  }

  #[test]
  fn alt_arrow_is_a_plain_arrow_where_no_pane_uses_it() {
    let mut app = app();
    app.view.input = "abc".chars().collect();
    app.view.input_idx = 3;
    app.view.input_cursor_position = 3;
    app.set_current_route_state(Some(ActiveBlock::Input), None);

    dispatch_key(Key::AltArrow(crate::core::input::Arrow::Left), &mut app);

    assert_eq!(app.view.input_idx, 2);
  }

  #[test]
  fn a_paused_lyrics_pane_ticks_fast_only_while_it_is_browsed() {
    let mut app = crate::tui::layout::app_with_panes(160, 50);
    app.change_pane_layout(|tree| tree.close(Pane::Visualizer));
    app.push_navigation_stack(RouteId::Search, ActiveBlock::SearchResultBlock);
    app.set_lyrics(
      app::LyricsStatus::Found,
      Some(vec![(0, "one".to_string()), (5_000, "two".to_string())]),
      false,
    );
    app.view.lyrics_view.snap_to(0.0);

    assert!(!animation_active(&app));

    app.view.lyrics_view.manual_index = Some(1);

    assert!(animation_active(&app));
  }

  #[test]
  fn back_key_in_a_focused_pane_returns_the_focus_without_a_pop() {
    let mut app = crate::tui::layout::app_with_panes(160, 50);
    app.view.focused_pane = Pane::Visualizer;
    let route = app.get_current_route().id.clone();

    dispatch_key(app.user_config.keys.back, &mut app);

    assert_eq!(app.view.focused_pane, Pane::Main);
    assert_eq!(app.get_current_route().id, route);
  }

  // Both help tests assert through `key_reaches_handlers_before_back`, the function
  // the runner actually consults, rather than through
  // `help_menu_captures_key_before_back` directly. On the Help route the two agree,
  // but only the outer one fails when Help stops being wired into the gate at all,
  // which is the way this protection would realistically be lost.
  #[test]
  fn the_search_cursor_stays_hidden_when_the_sidebar_is_hidden() {
    let mut app = search_app(160, 50);
    app.user_config.behavior.sidebar_position = "hidden".to_string();
    app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));

    assert_eq!(frame_cursor_position(&app, ActiveBlock::Input), None);
  }

  #[test]
  fn non_input_frames_leave_the_cursor_hidden() {
    let mut app = app();
    app.view.input_cursor_position = 7;

    for block in [
      ActiveBlock::Home,
      ActiveBlock::TrackTable,
      ActiveBlock::Library,
    ] {
      assert_eq!(frame_cursor_position(&app, block), None);
    }
  }

  #[test]
  fn back_key_closes_a_confirmation_dialog_and_clears_its_state() {
    let mut app = app();
    app.push_navigation_stack(
      RouteId::Dialog,
      ActiveBlock::Dialog(DialogContext::RemoveTrackFromPlaylistConfirm),
    );
    app.view.dialog = Some("Song".to_string());
    app.view.confirm = true;

    assert!(!dispatch_key(app.user_config.keys.back, &mut app));

    assert!(app.view.dialog.is_none());
    assert!(!app.view.confirm);
    assert_ne!(app.get_current_route().id, RouteId::Dialog);
  }

  #[test]
  fn playlist_picker_search_captures_back_key_while_editing() {
    let mut app = app();
    app.push_navigation_stack(
      RouteId::Dialog,
      ActiveBlock::Dialog(crate::core::app::DialogContext::AddTrackToPlaylistPicker),
    );
    app.view.playlist_picker_filter_editing = true;

    assert!(!dispatch_key(Key::Char('q'), &mut app));

    assert_eq!(app.view.playlist_picker_filter, "q");
    assert_eq!(app.get_current_route().id, RouteId::Dialog);
  }

  #[test]
  fn help_filter_captures_back_key_while_editing() {
    let mut app = app();
    app.push_navigation_stack(RouteId::HelpMenu, ActiveBlock::HelpMenu);
    app.view.help_filter_editing = true;

    assert!(key_reaches_handlers_before_back(
      &app,
      app.user_config.keys.back
    ));
  }

  #[test]
  fn confirmed_help_filter_captures_escape_but_not_normal_back_key() {
    let mut app = app();
    app.user_config.keys.back = Key::Char('b');
    app.push_navigation_stack(RouteId::HelpMenu, ActiveBlock::HelpMenu);
    app.view.help_filter = "volume".to_string();

    assert!(key_reaches_handlers_before_back(&app, Key::Esc));
    assert!(!key_reaches_handlers_before_back(
      &app,
      app.user_config.keys.back
    ));
  }

  /// The other half of the same rule: exempting the DJ must not exempt everything
  /// else. `q` on an ordinary screen still goes back.
  #[test]
  fn the_back_key_still_pops_the_route_outside_the_dj() {
    let mut app = app();
    app.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);

    assert!(!dispatch_key(app.user_config.keys.back, &mut app));

    assert_ne!(app.get_current_route().id, RouteId::TrackTable);
  }

  #[test]
  fn the_back_key_closes_a_plugin_popup_without_leaving_the_screen() {
    let mut app = app();
    app.apply(Action::ShowPopup(PluginPopup {
      title: "t".into(),
      lines: vec![],
    }));

    assert!(!dispatch_key(app.user_config.keys.back, &mut app));

    assert!(app.plugin_popup.is_none());
    assert_eq!(app.get_current_route().id, RouteId::Home);

    app.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);
    app.apply(Action::ShowPopup(PluginPopup {
      title: "t".into(),
      lines: vec![],
    }));

    assert!(!dispatch_key(app.user_config.keys.back, &mut app));

    assert!(app.plugin_popup.is_none());
    assert_eq!(app.get_current_route().id, RouteId::TrackTable);
  }

  /// `y` at the exit prompt is the one keypress that ends the process, and the
  /// runner's loop reads that from this return value now that the chain is a
  /// function.
  #[test]
  fn confirming_the_exit_prompt_asks_the_loop_to_break() {
    let mut app = app();
    app.push_navigation_stack(RouteId::ExitPrompt, ActiveBlock::ExitPrompt);

    assert!(dispatch_key(Key::Char('y'), &mut app));
  }

  #[test]
  fn digits_switch_views_without_stacking_and_back_returns_home() {
    use crate::core::app::View;
    let mut app = app();
    app.switch_view(View::Home);
    for (digit, view) in [
      ('3', View::Queue),
      ('4', View::Player),
      ('5', View::Playlists),
    ] {
      dispatch_key(Key::Char(digit), &mut app);
      assert_eq!(app.current_view(), view);
      assert_eq!(app.navigation_depth(), 2);
    }
    // `back` is Esc now; `q` quits/detaches immediately outside typing surfaces.
    dispatch_key(Key::Esc, &mut app);
    assert_eq!(app.current_view(), View::Home);
    assert_ne!(app.get_current_route().id, RouteId::ExitPrompt);
    assert!(dispatch_key(Key::Char('q'), &mut app));
  }

  #[test]
  fn the_search_view_is_left_with_esc_twice_or_a_digit() {
    use crate::core::app::View;
    let mut app = app();
    app.switch_view(View::Home);
    dispatch_key(Key::Char('2'), &mut app);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Input);
    dispatch_key(Key::Char('1'), &mut app);
    assert_eq!(
      app.current_view(),
      View::Search,
      "a digit in the banner is typed"
    );
    dispatch_key(Key::Esc, &mut app);
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::SearchResultBlock
    );
    dispatch_key(Key::Char('1'), &mut app);
    assert_eq!(app.current_view(), View::Home);
    dispatch_key(Key::Char('/'), &mut app);
    dispatch_key(Key::Esc, &mut app);
    dispatch_key(Key::Esc, &mut app);
    assert_eq!(app.current_view(), View::Home);
    assert_eq!(app.navigation_depth(), 1);
  }

  #[test]
  fn ctrl_h_opens_the_keys_page_from_the_search_banner_and_closes_back_to_it() {
    use crate::core::app::RouteId;
    let mut app = app();
    app.push_navigation_stack(RouteId::Search, ActiveBlock::SearchResultBlock);
    app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
    app.view.input = "kygo".chars().collect();
    app.view.input_idx = 4;
    app.view.input_cursor_position = 4;

    dispatch_key(Key::Ctrl('h'), &mut app);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::HelpMenu);
    assert!(app.view.help_everything, "the keys page is open");

    dispatch_key(Key::Ctrl('h'), &mut app);
    assert!(!app.view.help_everything, "a second Ctrl+h closes it");
    assert_eq!(app.get_current_route().id, RouteId::Search);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Input);
  }

  #[test]
  fn backspace_in_the_search_banner_still_deletes_a_character() {
    use crate::core::app::RouteId;
    let mut app = app();
    app.push_navigation_stack(RouteId::Search, ActiveBlock::SearchResultBlock);
    app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
    app.view.input = "kygo".chars().collect();
    app.view.input_idx = 4;
    app.view.input_cursor_position = 4;

    dispatch_key(Key::Backspace, &mut app);
    assert_eq!(app.view.input.iter().collect::<String>(), "kyg");
    assert!(!app.view.help_everything);
  }

  #[test]
  fn q_types_into_the_keys_page_filter_instead_of_closing_it() {
    use crate::core::app::RouteId;
    let mut app = app();
    app.push_navigation_stack(RouteId::Search, ActiveBlock::SearchResultBlock);
    dispatch_key(Key::Ctrl('h'), &mut app);
    dispatch_key(Key::Char('p'), &mut app);
    dispatch_key(Key::Char('q'), &mut app);
    assert!(
      app.view.help_everything,
      "q is text once the filter has a letter"
    );
    assert_eq!(app.view.help_filter, "pq");
    dispatch_key(Key::Backspace, &mut app);
    dispatch_key(Key::Backspace, &mut app);
    dispatch_key(Key::Esc, &mut app);
    assert!(
      !app.view.help_everything,
      "with an empty filter Esc closes the page"
    );
  }

  fn app() -> App {
    let (tx, _rx) = channel();
    App::new(tx, crate::core::user_config::UserConfig::new())
  }

  #[test]
  fn a_frame_narrower_than_the_last_known_size_draws_without_a_panic() {
    let mut app = app();
    app.view.size = Viewport {
      width: 110,
      height: 51,
    };
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(105, 51)).unwrap();

    terminal
      .draw(|f| draw_frame(f, &mut app, ActiveBlock::Home))
      .unwrap();
  }

  #[test]
  fn a_visualizer_pane_ticks_fast_while_its_bars_fall() {
    let mut app = crate::tui::layout::app_with_panes(160, 50);
    app.push_navigation_stack(RouteId::Search, ActiveBlock::SearchResultBlock);

    assert!(!animation_active(&app));

    app.spectrum_data = Some(crate::infra::audio::SpectrumData {
      bands: vec![0.0, 0.4],
      ..Default::default()
    });
    assert!(animation_active(&app));
  }
}
