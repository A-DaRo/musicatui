use crate::core::app::{App, MultiSourceSearch, SearchResultBlock, SearchSite, SiteResults};
#[cfg(test)]
use crate::core::app::{ActiveBlock, InputContext};
#[cfg(test)]
use ratatui::text::Text;
use crate::core::format::millis_to_minutes;
use crate::core::plugin_api::TrackInfo;
#[cfg(test)]
use crate::tui::layout::COMPACT_TOP_ROW_THRESHOLD;
use crate::tui::theme::ThemeExt;
use ratatui::{
  layout::{Constraint, Layout, Rect},
  style::{Color, Modifier, Style},
  text::Span,
  widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph, Wrap},
  Frame,
};

use rspotify::model::PlayableItem;
use rspotify::prelude::Id;

use super::util::{
  draw_selectable_list, get_color, get_search_results_highlight_state, join_artist_names,
};

/// Draws the search input, Help button and Settings button into pre-split
/// areas (see `tui::layout::split_input_help_and_settings`). Splitting is
/// owned by `compute_main_layout` so mouse hit-testing always matches.
#[cfg(test)]
pub fn draw_input_and_help_box(
  f: &mut Frame<'_>,
  app: &App,
  input_area: Rect,
  help_area: Rect,
  settings_area: Rect,
) {
  let row_width = input_area
    .width
    .saturating_add(help_area.width)
    .saturating_add(settings_area.width);
  let compact_top_row = row_width < COMPACT_TOP_ROW_THRESHOLD;

  let current_route = app.get_current_route();

  let highlight_state = (
    current_route.active_block == ActiveBlock::Input,
    current_route.hovered_block == ActiveBlock::Input,
  );

  let show_loading =
    (app.is_loading || app.is_source_track_table_loading() || app.is_source_search_running())
      && app.user_config.behavior.show_loading_indicator;
  let border_type = if show_loading {
    BorderType::Double
  } else {
    BorderType::Rounded
  };

  let input_string: String = app.view.input.iter().collect();
  let lines = Text::from(input_string.clone());
  // Compute horizontal scroll so the cursor stays visible within the input box.
  // inner width = total width - 2 (for left and right borders)
  let inner_width = input_area.width.saturating_sub(2);
  let scroll_offset = if inner_width > 0 && app.view.input_cursor_position >= inner_width {
    app.view.input_cursor_position - inner_width + 1
  } else {
    0
  };
  app.view.input_scroll_offset.set(scroll_offset);

  let base_title = match app.view.input_context {
    InputContext::PlaylistTrackSearch => app.strings().screens.search_playlist,
    InputContext::SavedTrackSearch => app.strings().screens.search_liked,
    InputContext::GlobalSearch | InputContext::NewPlaylistName => app.strings().screens.search,
  };
  // A combined search shows how many results each music source has so far.
  let input_title = match app.multi_search() {
    Some(search) => format!("{base_title}  {}", multi_search_counts(search)),
    None => base_title.to_string(),
  };

  let input = Paragraph::new(lines).scroll((0, scroll_offset)).block(
    Block::default()
      .borders(Borders::ALL)
      .border_type(border_type)
      .title(Span::styled(
        input_title,
        get_color(highlight_state, app.user_config.theme),
      ))
      .style(app.user_config.theme.base_style())
      .border_style(get_color(highlight_state, app.user_config.theme)),
  );
  f.render_widget(input, input_area);

  let help_content = if show_loading {
    (app.user_config.theme.hint, "...")
  } else if compact_top_row {
    (app.user_config.theme.inactive, "?")
  } else {
    (
      app.user_config.theme.inactive,
      app.strings().screens.type_help,
    )
  };

  let block = Block::default()
    .title(Span::styled(
      app.strings().screens.help,
      Style::default().fg(help_content.0.into()),
    ))
    .borders(Borders::ALL)
    .border_type(BorderType::Rounded)
    .border_style(Style::default().fg(help_content.0.into()));

  let lines = Text::from(help_content.1);
  let help = Paragraph::new(lines).block(block).style(
    Style::default()
      .fg(help_content.0.into())
      .bg(app.user_config.theme.background.into()),
  );
  f.render_widget(help, help_area);

  let settings_keybind_string = app
    .effective_open_settings_key()
    .to_string()
    .trim_matches(|c| c == '<' || c == '>')
    .to_string();
  let settings_hint = if compact_top_row {
    settings_keybind_string
  } else {
    app.strings().screens.type_key(&settings_keybind_string)
  };
  let settings_color = app.user_config.theme.inactive;
  let settings_block = Block::default()
    .title(Span::styled(
      app.strings().screens.settings,
      Style::default().fg(settings_color.into()),
    ))
    .borders(Borders::ALL)
    .border_type(BorderType::Rounded)
    .border_style(Style::default().fg(settings_color.into()));

  let settings = Paragraph::new(settings_hint).block(settings_block).style(
    Style::default()
      .fg(settings_color.into())
      .bg(app.user_config.theme.background.into()),
  );
  f.render_widget(settings, settings_area);
}

/// Internet-radio search results: one full-area station list instead of the
/// five-block Spotify layout (a directory search returns only stations, so
/// Artists/Albums/Playlists/Podcasts would all be dead panels). Backed by the
/// same `SongSearch` block/index as the songs list so selection and Enter
/// share the existing machinery.
fn draw_radio_station_results(f: &mut Frame<'_>, app: &App, layout_chunk: Rect) {
  let stations: Vec<String> = match &app.search_results().tracks {
    Some(tracks) => tracks
      .items
      .iter()
      .map(|station| {
        let mut row = format!("\u{1F4FB} {}", station.name);
        // Genre tags land in `artists`, the country/codec/bitrate summary in
        // `album` (see infra::radio::station_to_track_info); both optional.
        if !station.artists.is_empty() {
          row += &format!(" - {}", station.artists.join(", "));
        }
        if !station.album.is_empty() {
          row += &format!("  ({})", station.album);
        }
        row
      })
      .collect(),
    None => vec![],
  };

  draw_selectable_list(
    f,
    app,
    layout_chunk,
    app.strings().screens.radio_stations,
    &stations,
    get_search_results_highlight_state(app, SearchResultBlock::SongSearch),
    app.view.search_selected_tracks_index,
    &app.view.search_tracks_scroll_offset,
  );
}

/// The terminal width from which the three source boxes sit side by side;
/// narrower terminals stack them, one above the next.
pub const MULTI_SEARCH_SIDE_BY_SIDE_MIN_WIDTH: u16 = 115;

/// How the three source boxes are arranged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MultiSearchLayout {
  SideBySide,
  Stacked,
}

/// The arrangement for an area `width` columns wide.
pub fn multi_search_layout(width: u16) -> MultiSearchLayout {
  if width >= MULTI_SEARCH_SIDE_BY_SIDE_MIN_WIDTH {
    MultiSearchLayout::SideBySide
  } else {
    MultiSearchLayout::Stacked
  }
}

/// The border and title colour of one source's box.
fn multi_search_accent(site: SearchSite) -> Color {
  match site {
    SearchSite::YouTubeMusic => crate::core::theme::source_accent::YOUTUBE_MUSIC.into(),
    SearchSite::SoundCloud => crate::core::theme::source_accent::SOUNDCLOUD.into(),
    SearchSite::Bandcamp => crate::core::theme::source_accent::BANDCAMP.into(),
  }
}

/// The counts line of the combined search: results per source, `YT:n  SC:n  BC:n`.
/// A source still searching shows `…`, one that failed shows `-`.
#[cfg(test)]
pub fn multi_search_counts(search: &MultiSourceSearch) -> String {
  let count = |site: SearchSite| match search.results(site) {
    SiteResults::Ready(tracks) => tracks.len().to_string(),
    SiteResults::Loading => "…".to_string(),
    SiteResults::Unavailable(_) => "-".to_string(),
  };
  format!(
    "YT:{}  SC:{}  BC:{}",
    count(SearchSite::YouTubeMusic),
    count(SearchSite::SoundCloud),
    count(SearchSite::Bandcamp)
  )
}

/// One track row of a box: title, artists and duration.
fn multi_search_row(track: &TrackInfo, marked: bool) -> String {
  let duration = millis_to_minutes(u128::from(track.duration_ms));
  let artists = track.artists.join(", ");
  let marker = if marked { "* " } else { "  " };
  if artists.is_empty() {
    format!("{marker}{}  {}", track.name, duration)
  } else {
    format!("{marker}{} - {}  {}", track.name, artists, duration)
  }
}

/// The combined search: one box per source, side by side or stacked.
fn draw_multi_search_results(f: &mut Frame<'_>, app: &App, layout_chunk: Rect) {
  let Some(search) = app.multi_search() else {
    return;
  };
  let boxes: [Rect; 3] = match multi_search_layout(layout_chunk.width) {
    MultiSearchLayout::SideBySide => {
      layout_chunk.layout(&Layout::horizontal([Constraint::Ratio(1, 3); 3]))
    }
    MultiSearchLayout::Stacked => {
      layout_chunk.layout(&Layout::vertical([Constraint::Ratio(1, 3); 3]))
    }
  };
  for site in SearchSite::ALL {
    let focused = app.view.multi_search_focus == site.index();
    draw_multi_search_box(f, app, search, site, boxes[site.index()], focused);
  }
}

/// One source's box: its tracks, or what its search reported while or instead of them.
fn draw_multi_search_box(
  f: &mut Frame<'_>,
  app: &App,
  search: &MultiSourceSearch,
  site: SearchSite,
  area: Rect,
  focused: bool,
) {
  let accent = multi_search_accent(site);
  let results = search.results(site);
  let strings = &app.strings().screens;
  let title = match results {
    SiteResults::Loading => format!(" {} - {} ", site.title(), strings.multi_search_searching),
    SiteResults::Ready(tracks) => format!(" {} ({}) ", site.title(), tracks.len()),
    SiteResults::Unavailable(_) => {
      format!(" {} - {} ", site.title(), strings.multi_search_unavailable)
    }
  };
  let mut title_style = Style::default().fg(accent);
  if focused {
    title_style = title_style.add_modifier(Modifier::BOLD);
  }
  let block = Block::default()
    .borders(Borders::ALL)
    .border_type(if focused {
      BorderType::Thick
    } else {
      BorderType::Rounded
    })
    .border_style(Style::default().fg(accent))
    .title(Span::styled(title, title_style))
    .style(app.user_config.theme.base_style());
  let muted = Style::default().fg(app.user_config.theme.inactive.into());
  match results {
    SiteResults::Loading => {
      f.render_widget(
        Paragraph::new(strings.multi_search_searching)
          .style(muted)
          .block(block),
        area,
      );
    }
    SiteResults::Unavailable(reason) => {
      f.render_widget(
        Paragraph::new(reason.as_str())
          .style(muted)
          .wrap(Wrap { trim: true })
          .block(block),
        area,
      );
    }
    SiteResults::Ready(tracks) if tracks.is_empty() => {
      f.render_widget(
        Paragraph::new(strings.multi_search_no_results)
          .style(muted)
          .block(block),
        area,
      );
    }
    SiteResults::Ready(tracks) => {
      let rows: Vec<ListItem> = tracks
        .iter()
        .map(|track| {
          let marked = app.multi_search_is_marked(track.uri.as_deref().unwrap_or_default());
          ListItem::new(multi_search_row(track, marked))
        })
        .collect();
      let highlight = if focused {
        Style::default().add_modifier(Modifier::REVERSED)
      } else {
        Style::default().add_modifier(Modifier::BOLD)
      };
      let list = List::new(rows)
        .block(block)
        .highlight_style(highlight)
        .highlight_symbol(if focused { "> " } else { "  " });
      let mut state =
        ListState::default().with_selected(app.view.multi_search_cursor[site.index()]);
      f.render_stateful_widget(list, area, &mut state);
    }
  }
}

pub fn draw_search_results(f: &mut Frame<'_>, app: &App, layout_chunk: Rect) {
  if app.multi_search().is_some() {
    draw_multi_search_results(f, app, layout_chunk);
    return;
  }
  if app.active_source == crate::core::source::Source::Radio {
    draw_radio_station_results(f, app, layout_chunk);
    return;
  }

  let [song_artist_area, albums_playlist_area, podcasts_area] =
    layout_chunk.layout(&Layout::vertical([
      Constraint::Percentage(35),
      Constraint::Percentage(35),
      Constraint::Percentage(25),
    ]));

  {
    let [songs_area, artists_area] = song_artist_area.layout(&Layout::horizontal([
      Constraint::Percentage(50),
      Constraint::Percentage(50),
    ]));

    let currently_playing_id = app
      .current_playback_context
      .clone()
      .and_then(|context| {
        context.item.and_then(|item| match item {
          PlayableItem::Track(track) => track.id.map(|id| id.id().to_string()),
          PlayableItem::Episode(episode) => Some(episode.id.id().to_string()),
          _ => None,
        })
      })
      .unwrap_or_default();

    let songs = match &app.search_results().tracks {
      Some(tracks) => tracks
        .items
        .iter()
        .map(|item| {
          let mut song_name = "".to_string();
          let id = item.id.clone().unwrap_or_default();
          if currently_playing_id == id {
            song_name += "▶ "
          }
          if app.liked_song_ids_set().contains(&id) {
            song_name += &app.user_config.padded_liked_icon();
          }

          song_name += item.display_name(app.strings());
          song_name += &format!(" - {}", item.artists.join(", "));
          song_name
        })
        .collect(),
      None => vec![],
    };

    draw_selectable_list(
      f,
      app,
      songs_area,
      app.strings().screens.songs,
      &songs,
      get_search_results_highlight_state(app, SearchResultBlock::SongSearch),
      app.view.search_selected_tracks_index,
      &app.view.search_tracks_scroll_offset,
    );

    let artists = match &app.search_results().artists {
      Some(artists) => artists
        .items
        .iter()
        .map(|item| {
          let mut artist = String::new();
          if let Some(ref id) = item.id {
            if app.followed_artist_ids_set().contains(id.as_str()) {
              artist.push_str(&app.user_config.padded_liked_icon());
            }
          }
          artist.push_str(&item.name);
          artist
        })
        .collect(),
      None => vec![],
    };

    draw_selectable_list(
      f,
      app,
      artists_area,
      app.strings().screens.artists,
      &artists,
      get_search_results_highlight_state(app, SearchResultBlock::ArtistSearch),
      app.view.search_selected_artists_index,
      &app.view.search_artists_scroll_offset,
    );
  }

  {
    let [albums_area, playlist_area] = albums_playlist_area.layout(&Layout::horizontal([
      Constraint::Percentage(50),
      Constraint::Percentage(50),
    ]));

    let albums = match &app.search_results().albums {
      Some(albums) => albums
        .items
        .iter()
        .map(|item| {
          let mut album_artist = String::new();
          if let Some(ref id) = item.id {
            if app.saved_album_ids_set().contains(id.as_str()) {
              album_artist.push_str(&app.user_config.padded_liked_icon());
            }
          }
          album_artist.push_str(&format!(
            "{} - {} ({})",
            item.name,
            join_artist_names(&item.artists),
            app.strings().screens.album_type(item.album_type.as_deref())
          ));
          album_artist
        })
        .collect(),
      None => vec![],
    };

    draw_selectable_list(
      f,
      app,
      albums_area,
      app.strings().screens.albums,
      &albums,
      get_search_results_highlight_state(app, SearchResultBlock::AlbumSearch),
      app.view.search_selected_album_index,
      &app.view.search_albums_scroll_offset,
    );

    let playlists = match &app.search_results().playlists {
      Some(playlists) => playlists
        .items
        .iter()
        .map(|item| item.name.to_owned())
        .collect::<Vec<String>>(),
      None => vec![],
    };

    if playlists.is_empty() {
      // The warning explains Spotify search results, so only a Spotify scope shows it.
      let warning_text = if app.active_source == crate::core::source::Source::Spotify {
        app.strings().screens.spotify_playlist_warning
      } else {
        ""
      };
      let warning_paragraph = Paragraph::new(warning_text)
        .wrap(Wrap { trim: true })
        .style(Style::default().fg(app.user_config.theme.hint.into()))
        .block(
          Block::default()
            .title(Span::styled(
              app.strings().screens.playlists,
              get_color(
                get_search_results_highlight_state(app, SearchResultBlock::PlaylistSearch),
                app.user_config.theme,
              ),
            ))
            .borders(Borders::ALL)
            .border_style(get_color(
              get_search_results_highlight_state(app, SearchResultBlock::PlaylistSearch),
              app.user_config.theme,
            )),
        );
      f.render_widget(warning_paragraph, playlist_area);
    } else {
      draw_selectable_list(
        f,
        app,
        playlist_area,
        app.strings().screens.playlists,
        &playlists,
        get_search_results_highlight_state(app, SearchResultBlock::PlaylistSearch),
        app.view.search_selected_playlists_index,
        &app.view.search_playlists_scroll_offset,
      );
    }
  }

  {
    draw_selectable_list(
      f,
      app,
      podcasts_area,
      app.strings().screens.podcasts,
      &match &app.search_results().shows {
        Some(podcasts) => podcasts
          .items
          .iter()
          .map(|item| {
            let mut show_name = String::new();
            if let Some(ref id) = item.id {
              if app.saved_show_ids_set().contains(id.as_str()) {
                show_name.push_str(&app.user_config.padded_liked_icon());
              }
            }
            show_name.push_str(&item.name);
            show_name
          })
          .collect(),
        None => vec![],
      },
      get_search_results_highlight_state(app, SearchResultBlock::ShowSearch),
      app.view.search_selected_shows_index,
      &app.view.search_shows_scroll_offset,
    );
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::pagination::Paged;
  use crate::core::plugin_api::TrackInfo;
  use crate::core::source::Source;
  use ratatui::{backend::TestBackend, Terminal};

  fn multi_track(name: &str) -> TrackInfo {
    TrackInfo {
      generated_name: None,
      uri: Some(format!("youtube:{name}")),
      name: name.to_string(),
      artists: vec!["Artist".to_string()],
      album: String::new(),
      duration_ms: 185_000,
      id: Some(name.to_string()),
      album_id: None,
      artist_refs: vec![],
      is_playable: true,
      is_local: false,
      track_number: 0,
      explicit: false,
      image_url: None,
      release_date: None,
    }
  }

  /// A combined search where YouTube Music found one track, SoundCloud failed
  /// and Bandcamp found nothing.
  fn multi_app() -> App {
    let mut app = App::default();
    app.start_multi_source_search("kygo".to_string());
    app.set_multi_source_results(
      1,
      SearchSite::YouTubeMusic,
      Ok(vec![multi_track("Firestone")]),
    );
    app.set_multi_source_results(1, SearchSite::SoundCloud, Err("yt-dlp failed".to_string()));
    app.set_multi_source_results(1, SearchSite::Bandcamp, Ok(vec![]));
    app
  }

  #[test]
  fn multi_search_counts_line_reads_each_source_or_its_state() {
    let mut search = MultiSourceSearch::new("kygo".to_string(), 1);
    search.set(
      SearchSite::YouTubeMusic,
      Ok(vec![multi_track("a"), multi_track("b")]),
    );
    search.set(SearchSite::SoundCloud, Err("failed".to_string()));
    assert_eq!(multi_search_counts(&search), "YT:2  SC:-  BC:…");
  }

  #[test]
  fn multi_search_sits_side_by_side_from_115_columns_and_stacks_below() {
    assert_eq!(multi_search_layout(114), MultiSearchLayout::Stacked);
    assert_eq!(multi_search_layout(115), MultiSearchLayout::SideBySide);
  }

  #[test]
  fn multi_search_draws_three_boxes_and_a_failed_source_does_not_hide_the_others() {
    let app = multi_app();

    let content = rendered(&app, Rect::new(0, 0, 130, 20));

    assert!(content.contains("YouTube Music (1)"), "{content}");
    assert!(content.contains("Firestone - Artist"), "{content}");
    assert!(content.contains("SoundCloud - unavailable"), "{content}");
    assert!(content.contains("yt-dlp failed"), "{content}");
    assert!(content.contains("Bandcamp (0)"), "{content}");
    assert!(content.contains("No results"), "{content}");
  }

  #[test]
  fn multi_search_stacks_its_boxes_in_a_narrow_terminal() {
    let app = multi_app();

    let content = rendered(&app, Rect::new(0, 0, 100, 40));

    for title in [
      "YouTube Music (1)",
      "SoundCloud - unavailable",
      "Bandcamp (0)",
    ] {
      assert!(content.contains(title), "{title} missing: {content}");
    }
  }

  /// The search screen drawn at `width` x 40: the input box on top, the results below.
  /// Returns one string per terminal row.
  fn screen_rows(app: &App, width: u16) -> Vec<String> {
    let height = 40;
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
      .draw(|f| {
        let input = Rect::new(0, 0, width - 20, 3);
        let help = Rect::new(width - 20, 0, 10, 3);
        let settings = Rect::new(width - 10, 0, 10, 3);
        draw_input_and_help_box(f, app, input, help, settings);
        draw_search_results(f, app, Rect::new(0, 3, width, height - 3));
      })
      .unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
      .map(|y| {
        (0..width)
          .filter_map(|x| buffer.cell((x, y)).map(|c| c.symbol().to_string()))
          .collect()
      })
      .collect()
  }

  fn row_with(rows: &[String], text: &str) -> Option<usize> {
    rows.iter().position(|row| row.contains(text))
  }

  #[test]
  fn multi_search_snapshot_at_140_columns_puts_the_three_sources_side_by_side() {
    let app = multi_app();
    let rows = screen_rows(&app, 140);
    let yt = row_with(&rows, "YouTube Music (1)").expect("YouTube Music title");
    let sc = row_with(&rows, "SoundCloud - unavailable").expect("SoundCloud title");
    let bc = row_with(&rows, "Bandcamp (0)").expect("Bandcamp title");
    assert_eq!(yt, sc, "the first two columns share a row");
    assert_eq!(sc, bc, "the third column shares it too");
    assert!(rows[0].contains("YT:1  SC:-  BC:0"), "{}", rows[0]);
    assert!(
      rows.iter().any(|row| row.contains("┏")),
      "focused column has a thick border"
    );
    assert!(
      rows.iter().any(|row| row.contains("╭")),
      "other columns have rounded borders"
    );
    assert!(
      rows.iter().any(|row| row.contains("Firestone")),
      "the YouTube result is listed"
    );
    assert!(
      rows.iter().any(|row| row.contains("yt-dlp failed")),
      "the failure is shown in its column"
    );
  }

  #[test]
  fn multi_search_snapshot_at_90_columns_stacks_the_three_sources() {
    let app = multi_app();
    let rows = screen_rows(&app, 90);
    let yt = row_with(&rows, "YouTube Music (1)").expect("YouTube Music title");
    let sc = row_with(&rows, "SoundCloud - unavailable").expect("SoundCloud title");
    let bc = row_with(&rows, "Bandcamp (0)").expect("Bandcamp title");
    assert!(yt < sc && sc < bc, "stacked top to bottom: {yt} {sc} {bc}");
    assert!(rows[0].contains("YT:1  SC:-  BC:0"), "{}", rows[0]);
    assert!(
      rows.iter().any(|row| row.contains("┏")),
      "focused column has a thick border"
    );
  }

  fn rendered(app: &App, area: Rect) -> String {
    let mut terminal = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    terminal
      .draw(|f| draw_search_results(f, app, area))
      .unwrap();
    let buffer = terminal.backend().buffer();
    (0..area.height)
      .flat_map(|y| (0..area.width).map(move |x| (x, y)))
      .filter_map(|(x, y)| buffer.cell((x, y)).map(|c| c.symbol().to_string()))
      .collect()
  }

  fn station(name: &str, tags: Vec<String>, summary: &str) -> TrackInfo {
    TrackInfo {
      generated_name: None,
      uri: Some(format!("radio:https://example.com/{name}")),
      name: name.to_string(),
      artists: tags,
      album: summary.to_string(),
      duration_ms: 0,
      id: None,
      album_id: None,
      artist_refs: vec![],
      is_playable: true,
      is_local: false,
      track_number: 0,
      explicit: false,
      image_url: None,
      release_date: None,
    }
  }

  /// Radio search results must render as one full-area Stations panel, not
  /// the five-block Spotify layout with stations shoved under "Songs".
  #[test]
  fn radio_results_render_single_station_panel() {
    let mut app = App::default();
    app.active_source = Source::Radio;
    app.set_search_results(crate::core::app::SearchResult {
      tracks: Some(Paged {
        items: vec![
          station(
            "Groove Salad",
            vec!["ambient".to_string(), "chillout".to_string()],
            "US \u{2022} MP3 \u{2022} 128 kbps",
          ),
          station("Bare FM", vec![], ""),
        ],
        total: 2,
        ..Default::default()
      }),
      ..Default::default()
    });

    let content = rendered(&app, Rect::new(0, 0, 90, 30));

    assert!(
      content.contains("Radio Stations"),
      "panel title should be Radio Stations: {content}"
    );
    assert!(
      content.contains("Groove Salad - ambient, chillout"),
      "station rows should show name and tags: {content}"
    );
    for spotify_panel in ["Songs", "Artists", "Albums", "Playlists", "Podcasts"] {
      assert!(
        !content.contains(spotify_panel),
        "{spotify_panel} panel must not render under Radio: {content}"
      );
    }
    assert!(
      !content.contains("Bare FM -"),
      "a station without tags must not render a dangling separator: {content}"
    );
  }

  /// The Spotify layout is untouched for the default source.
  #[test]
  fn spotify_results_still_render_five_blocks() {
    let app = App::default();
    let content = rendered(&app, Rect::new(0, 0, 90, 30));
    for spotify_panel in ["Songs", "Artists", "Albums", "Playlists", "Podcasts"] {
      assert!(
        content.contains(spotify_panel),
        "{spotify_panel} panel should render under Spotify: {content}"
      );
    }
  }

  #[test]
  fn search_album_types_translate_without_changing_album_titles() {
    use crate::core::i18n::Language;
    use crate::core::plugin_api::AlbumInfo;
    use unicode_width::UnicodeWidthStr;
    let mut app = App::default();
    app.set_search_results(crate::core::app::SearchResult {
      albums: Some(crate::core::pagination::Paged {
        items: vec![AlbumInfo {
          name: "single {title}".into(),
          album_type: Some("single".into()),
          ..Default::default()
        }],
        total: 1,
        ..Default::default()
      }),
      ..Default::default()
    });
    for language in [Language::En, Language::ZhHans, Language::ZhHant] {
      app.user_config.behavior.language = language;
      app.refresh_language();
      let mut terminal = Terminal::new(TestBackend::new(180, 40)).unwrap();
      terminal
        .draw(|frame| draw_search_results(frame, &app, frame.area()))
        .unwrap();
      let buffer = terminal.backend().buffer();
      let mut text = String::new();
      for y in 0..40 {
        let mut x = 0;
        while x < 180 {
          let symbol = buffer[(x, y)].symbol();
          text.push_str(symbol);
          x += symbol.width().max(1) as u16;
        }
      }
      assert!(text.contains("single {title}"), "{text}");
      assert!(
        text.contains(&format!("({})", app.strings().screens.album_type_single)),
        "{text}"
      );
    }
  }

  fn rendered_input(app: &App, area: Rect) -> String {
    let mut terminal = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    terminal
      .draw(|f| {
        draw_input_and_help_box(
          f,
          app,
          area,
          // The help and settings boxes only matter for the compact-row
          // decision; the title under test is on the input box itself.
          Rect::new(0, 0, 0, 0),
          Rect::new(0, 0, 0, 0),
        )
      })
      .unwrap();
    let buffer = terminal.backend().buffer();
    (0..area.height)
      .flat_map(|y| (0..area.width).map(move |x| (x, y)))
      .filter_map(|(x, y)| buffer.cell((x, y)).map(|c| c.symbol().to_string()))
      .collect()
  }

  /// A decoded-source list keeps the global spinner off, so its own pending
  /// flag must still draw the search box's double-line loading border.
  #[test]
  fn a_pending_source_playlist_draws_the_loading_border() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut app = App::new(tx, crate::core::user_config::UserConfig::new(), None);
    app.user_config.behavior.show_loading_indicator = true;
    let area = Rect::new(0, 0, 40, 3);
    assert!(!rendered_input(&app, area).contains('═'));

    app.open_source_playlist_tracks("subsonic:playlist:1".into());
    assert!(!app.is_loading);
    assert!(
      rendered_input(&app, area).contains('═'),
      "the open playlist should show the loading border"
    );
  }

  /// A YouTube search runs off the pump with the global spinner off, so its
  /// running task must still draw the loading border.
  #[cfg(feature = "youtube")]
  #[tokio::test]
  async fn a_running_youtube_search_draws_the_loading_border() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut app = App::new(tx, crate::core::user_config::UserConfig::new(), None);
    app.user_config.behavior.show_loading_indicator = true;
    let area = Rect::new(0, 0, 40, 3);
    assert!(!rendered_input(&app, area).contains('═'));

    let search = tokio::spawn(std::future::pending::<()>());
    app.replace_youtube_search(search.abort_handle());
    assert!(!app.is_loading);
    assert!(
      rendered_input(&app, area).contains('═'),
      "the running search should show the loading border"
    );
    search.abort();
  }

  /// The input box title names the search it feeds, so a saved-track search is
  /// not mistaken for a global one.
  #[test]
  fn saved_track_search_input_titles_the_box() {
    let mut app = App::default();
    app.view.input_context = InputContext::SavedTrackSearch;
    app.view.input = "cherry".chars().collect();

    let content = rendered_input(&app, Rect::new(0, 0, 40, 3));

    assert!(
      content.contains("Search Liked Songs"),
      "the input box should title the saved-track search: {content}"
    );
    assert!(
      !content.contains("Search Playlist"),
      "the saved-track search is not the playlist one: {content}"
    );
  }
}
