use crate::core::app::{
  ActiveBlock, App, ClickTarget, MultiSearchRow, MultiSourceSearch, SearchCollection,
  SearchResultBlock, SearchSite, SiteResults,
};
use crate::core::format::millis_to_minutes;
use crate::core::plugin_api::TrackInfo;
use crate::tui::theme::ThemeExt;
use crate::tui::ui::click_regions;
use crate::tui::ui::playback_marks::{PlaybackMarks, SPINNER_FRAMES};
use ratatui::{
  layout::{Constraint, Layout, Rect},
  style::{Color, Modifier, Style},
  text::{Line, Span},
  widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph, Wrap},
  Frame,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use rspotify::model::PlayableItem;
use rspotify::prelude::Id;

use super::util::{
  draw_selectable_list, get_color, get_search_results_highlight_state, hint_span, join_artist_names,
};

/// The query banner's height: a bordered row with the query in it.
pub const SEARCH_BANNER_HEIGHT: u16 = 3;

/// What the banner writes before the query.
const SEARCH_PREFIX: &str = "Search: ";

/// The banner and the body under it, from the content area of the Search view.
pub fn split_banner(area: Rect) -> (Rect, Rect) {
  let [banner, body] = area.layout(&Layout::vertical([
    Constraint::Length(SEARCH_BANNER_HEIGHT),
    Constraint::Min(0),
  ]));
  (banner, body)
}

/// Whether the query banner has the keys: the Search view with its text box focused.
fn banner_focused(app: &App) -> bool {
  app.get_current_route().active_block == ActiveBlock::Input
}

/// The terminal cell of the banner's text cursor, when the banner has focus and fits the area.
pub fn banner_cursor(app: &App, content: Rect) -> Option<(u16, u16)> {
  if !banner_focused(app) {
    return None;
  }
  let (banner, _) = split_banner(content);
  if banner.width < 4 || banner.height < SEARCH_BANNER_HEIGHT {
    return None;
  }
  let inner_y = banner.y + 1;
  let inner_left = banner.x + 1;
  let inner_right = banner.right().saturating_sub(1);
  let prefix = SEARCH_PREFIX.width() as u16;
  let column = prefix + app.view.input_cursor_position - app.view.input_scroll_offset.get();
  Some((
    (inner_left + column).min(inner_right.saturating_sub(1)),
    inner_y,
  ))
}

/// The scroll offset that keeps the cursor inside a query field `avail` cells wide.
fn scroll_for(cursor: u16, offset: u16, avail: u16) -> u16 {
  if avail == 0 || cursor < offset {
    cursor
  } else if cursor >= offset.saturating_add(avail) {
    cursor + 1 - avail
  } else {
    offset
  }
}

/// The part of the query that fits `width` cells after skipping the first `skip` cells.
fn visible_query(chars: &[char], skip: u16, width: u16) -> String {
  let mut column = 0u16;
  let mut used = 0u16;
  let mut visible = String::new();
  for &c in chars {
    let cells = UnicodeWidthChar::width(c).unwrap_or(0) as u16;
    if column < skip {
      column += cells;
      continue;
    }
    if used + cells > width {
      break;
    }
    visible.push(c);
    used += cells;
  }
  visible
}

/// The spinner glyph for the animation tick.
fn spinner_glyph(app: &App) -> &'static str {
  SPINNER_FRAMES[(app.view.animation_tick % SPINNER_FRAMES.len() as u64) as usize]
}

/// The result counts of the combined search, one per source: `YT 15  SC 18  BC 9`. A source
/// still loading shows the spinner, one that failed shows `-`. Empty before the first query.
fn count_spans(app: &App) -> Vec<Span<'static>> {
  let Some(search) = app.multi_search() else {
    return Vec::new();
  };
  let mut spans = Vec::new();
  for site in SearchSite::ALL {
    if !spans.is_empty() {
      spans.push(Span::raw("  "));
    }
    let label = match site {
      SearchSite::YouTubeMusic => "YT",
      SearchSite::SoundCloud => "SC",
      SearchSite::Bandcamp => "BC",
    };
    let count = match search.results(site) {
      SiteResults::Loading => spinner_glyph(app).to_string(),
      SiteResults::Ready(tracks) => (tracks.len() + search.collections(site).len()).to_string(),
      SiteResults::Unavailable(_) => "-".to_string(),
    };
    spans.push(Span::styled(
      format!("{label} {count}"),
      Style::default().fg(multi_search_accent(site)),
    ));
  }
  spans
}

/// The query banner: `Search: <query>` on the left with the cursor when it has focus, the
/// source counts on the right.
fn draw_search_banner(f: &mut Frame<'_>, app: &App, area: Rect) {
  let focused = banner_focused(app);
  let theme = &app.user_config.theme;
  let border = if focused {
    theme.active
  } else {
    theme.inactive
  };
  let block = Block::default()
    .borders(Borders::ALL)
    .border_type(BorderType::Rounded)
    .border_style(Style::default().fg(border.into()))
    .style(theme.base_style());
  let inner = block.inner(area);
  f.render_widget(block, area);

  let counts = count_spans(app);
  let counts_width: u16 = counts
    .iter()
    .map(|span| span.content.width() as u16)
    .sum::<u16>()
    .min(inner.width);
  let [query_area, counts_area] = inner.layout(&Layout::horizontal([
    Constraint::Min(0),
    Constraint::Length(counts_width),
  ]));

  let prefix_width = SEARCH_PREFIX.width() as u16;
  let avail = query_area.width.saturating_sub(prefix_width);
  let offset = if focused {
    let offset = scroll_for(
      app.view.input_cursor_position,
      app.view.input_scroll_offset.get(),
      avail,
    );
    app.view.input_scroll_offset.set(offset);
    offset
  } else {
    app.view.input_scroll_offset.set(0);
    0
  };
  let query = visible_query(&app.view.input, offset, avail);
  let muted = Style::default().fg(theme.inactive.into());
  f.render_widget(
    Paragraph::new(Line::from(vec![
      Span::styled(SEARCH_PREFIX, muted),
      Span::raw(query),
    ]))
    .style(theme.base_style()),
    query_area,
  );
  if !counts.is_empty() {
    f.render_widget(Paragraph::new(Line::from(counts)), counts_area);
  }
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
pub(super) fn multi_search_accent(site: SearchSite) -> Color {
  match site {
    SearchSite::YouTubeMusic => crate::core::theme::source_accent::YOUTUBE_MUSIC.into(),
    SearchSite::SoundCloud => crate::core::theme::source_accent::SOUNDCLOUD.into(),
    SearchSite::Bandcamp => crate::core::theme::source_accent::BANDCAMP.into(),
  }
}

/// One album or playlist row of a box: `▤ title — artist (n tracks)`, the count only when the
/// search answer gave one.
pub(super) fn multi_search_collection_row(collection: &SearchCollection) -> String {
  let count = collection
    .track_count
    .map(|count| format!(" ({count} tracks)"))
    .unwrap_or_default();
  if collection.artist.is_empty() {
    format!("▤ {}{count}", collection.title)
  } else {
    format!("▤ {} — {}{count}", collection.title, collection.artist)
  }
}

/// One track row of a box: title, artists and duration. A row whose length is still being read
/// shows `…` in the duration column; a row without a length leaves the column out, not `0:00`.
pub(super) fn multi_search_row(
  track: &TrackInfo,
  marker: char,
  mark: &str,
  duration_pending: bool,
) -> String {
  let artists = track.artists.join(", ");
  let marker = format!("{marker} ");
  let title = if artists.is_empty() {
    track.name.clone()
  } else {
    format!("{} - {}", track.name, artists)
  };
  if track.duration_ms == 0 {
    if duration_pending {
      format!("{mark}{marker}{title}  …")
    } else {
      format!("{mark}{marker}{title}")
    }
  } else {
    let duration = millis_to_minutes(u128::from(track.duration_ms));
    format!("{mark}{marker}{title}  {duration}")
  }
}

#[cfg(test)]
mod row_tests {
  use super::*;

  fn row(duration_ms: u64) -> TrackInfo {
    TrackInfo {
      generated_name: None,
      uri: Some("bandcamp:x".to_string()),
      name: "Opener".to_string(),
      artists: vec!["Band".to_string()],
      album: String::new(),
      duration_ms,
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

  #[test]
  fn a_track_without_a_length_shows_no_duration_column() {
    assert_eq!(multi_search_row(&row(0), ' ', "", false), "  Opener - Band");
    assert_eq!(
      multi_search_row(&row(185_000), ' ', "", false),
      "  Opener - Band  3:05"
    );
  }

  #[test]
  fn a_pending_length_shows_an_ellipsis_and_a_failed_one_stays_blank() {
    assert_eq!(
      multi_search_row(&row(0), ' ', "", true),
      "  Opener - Band  …"
    );
    // Once the read has landed the length replaces the ellipsis.
    assert_eq!(
      multi_search_row(&row(185_000), ' ', "", true),
      "  Opener - Band  3:05"
    );
    assert_eq!(multi_search_row(&row(0), ' ', "", false), "  Opener - Band");
  }
}

/// The combined search: one box per source, side by side or stacked.
fn draw_multi_search_results(f: &mut Frame<'_>, app: &App, layout_chunk: Rect) {
  draw_multi_search_boxes(f, app, layout_chunk, app.multi_search());
}

/// The three source boxes. Before the first query (`search` is `None`) each one is empty
/// and says what to do, so the combined search reads the same from the moment it opens.
fn draw_multi_search_boxes(
  f: &mut Frame<'_>,
  app: &App,
  layout_chunk: Rect,
  search: Option<&MultiSourceSearch>,
) {
  let boxes: [Rect; 3] = match multi_search_layout(layout_chunk.width) {
    MultiSearchLayout::SideBySide => {
      layout_chunk.layout(&Layout::horizontal([Constraint::Ratio(1, 3); 3]))
    }
    MultiSearchLayout::Stacked => {
      layout_chunk.layout(&Layout::vertical([Constraint::Ratio(1, 3); 3]))
    }
  };
  let marks = PlaybackMarks::of(app);
  for site in SearchSite::ALL {
    let focused = app.view.multi_search_focus == site.index();
    click_regions::record(
      app,
      boxes[site.index()],
      ClickTarget::SearchBox(site.index()),
    );
    draw_multi_search_box(f, app, search, site, boxes[site.index()], focused, &marks);
  }
}

/// One source's box: its tracks, or what its search reported while or instead of them.
fn draw_multi_search_box(
  f: &mut Frame<'_>,
  app: &App,
  search: Option<&MultiSourceSearch>,
  site: SearchSite,
  area: Rect,
  focused: bool,
  marks: &PlaybackMarks,
) {
  let accent = multi_search_accent(site);
  let strings = &app.strings().screens;
  let Some(search) = search else {
    let block = Block::default()
      .borders(Borders::ALL)
      .border_type(BorderType::Rounded)
      .border_style(Style::default().fg(accent))
      .title(Span::styled(
        format!(" {} ", site.title()),
        Style::default().fg(accent),
      ))
      .style(app.user_config.theme.base_style());
    let muted = Style::default().fg(app.user_config.theme.inactive.into());
    f.render_widget(
      Paragraph::new(strings.multi_search_type_to_search)
        .style(muted)
        .block(block),
      area,
    );
    return;
  };
  let results = search.results(site);
  let title = match results {
    SiteResults::Loading => format!(" {} - {} ", site.title(), strings.multi_search_searching),
    SiteResults::Ready(_) => format!(" {} ", site.title()),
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
    SiteResults::Ready(tracks) if tracks.is_empty() && search.collections(site).is_empty() => {
      f.render_widget(
        Paragraph::new(strings.multi_search_no_results)
          .style(muted)
          .block(block),
        area,
      );
    }
    SiteResults::Ready(tracks) => {
      // Tracks first, then the albums and playlists; the cursor indexes this same order.
      let rows: Vec<ListItem> = tracks
        .iter()
        .map(|track| {
          let uri = track.uri.as_deref();
          let marker = app.multi_search_row_marker(uri.unwrap_or_default());
          let pending = search.duration_pending(uri);
          ListItem::new(multi_search_row(
            track,
            marker,
            &marks.row_prefix(uri),
            pending,
          ))
        })
        .chain(
          search
            .collections(site)
            .iter()
            .map(|collection| ListItem::new(multi_search_collection_row(collection))),
        )
        .collect();
      let highlight = if focused {
        Style::default().add_modifier(Modifier::REVERSED)
      } else {
        Style::default().add_modifier(Modifier::BOLD)
      };
      let inner = block.inner(area);
      let targets: Vec<Option<ClickTarget>> = (0..rows.len())
        .map(|row| {
          Some(ClickTarget::SearchRow {
            site: site.index(),
            row,
          })
        })
        .collect();
      let list = List::new(rows)
        .block(block)
        .highlight_style(highlight)
        .highlight_symbol(if focused { "> " } else { "  " });
      let mut state =
        ListState::default().with_selected(app.view.multi_search_cursor[site.index()]);
      f.render_stateful_widget(list, area, &mut state);
      click_regions::record_list_rows(app, inner, state.offset(), &targets);
    }
  }
}

/// The Search view: the query banner over the results of the search.
pub fn draw_search_results(f: &mut Frame<'_>, app: &App, layout_chunk: Rect) {
  let [main, footer] = layout_chunk.layout(&Layout::vertical([
    Constraint::Min(0),
    Constraint::Length(1),
  ]));
  let (banner, body) = split_banner(main);
  click_regions::record(app, banner, ClickTarget::SearchBanner);
  draw_search_banner(f, app, banner);
  draw_search_body(f, app, body);
  draw_search_footer(f, app, footer);
}

/// The keys the footer names for what has focus, each with what it does.
fn footer_keys(app: &App) -> Vec<(&'static str, &'static str)> {
  if app.link_overlay().is_some() {
    return vec![
      ("Enter", "link"),
      ("Esc", "close"),
      ("↑/↓", "move"),
      ("type", "filter"),
    ];
  }
  if banner_focused(app) {
    return vec![("Enter", "search"), ("Esc", "back"), ("↓", "results")];
  }
  if app.multi_search().is_some() {
    let site = SearchSite::ALL[app.view.multi_search_focus.min(SearchSite::ALL.len() - 1)];
    let row = app.view.multi_search_cursor[site.index()]
      .and_then(|index| app.multi_search_row(site, index));
    return match row {
      Some(MultiSearchRow::Track(_)) => vec![
        ("Enter", "play"),
        ("a", "queue"),
        ("i", "preview"),
        ("v", "sample"),
        ("o", "web"),
        ("I", "inbox"),
        ("w", "playlist"),
        ("P", "save"),
        ("m", "link"),
        ("^H", "help"),
      ],
      Some(MultiSearchRow::Collection(_)) => vec![
        ("Enter", "open"),
        ("a", "queue"),
        ("A", "queue all"),
        ("^H", "help"),
      ],
      None => vec![("Enter", "play"), ("Esc", "back"), ("^H", "help")],
    };
  }
  vec![("Enter", "play"), ("Esc", "back"), ("^H", "help")]
}

/// The footer line for `keys`, cut to `width` cells: a key in the hint colour, its word muted,
/// the pairs joined by `·`. A pair that does not fit ends the line with `…`.
fn footer_line(keys: &[(&'static str, &'static str)], app: &App, width: u16) -> Line<'static> {
  let theme = app.user_config.theme;
  let muted = Style::default().fg(theme.inactive.into());
  let width = width as usize;
  let mut spans = Vec::new();
  let mut used = 0;
  for (index, (key, what)) in keys.iter().enumerate() {
    let separator = if index == 0 { "" } else { " · " };
    let cells = separator.width() + key.width() + 1 + what.width();
    if used + cells > width {
      if used < width {
        spans.push(Span::styled("…", muted));
      }
      break;
    }
    if index > 0 {
      spans.push(Span::styled(separator, muted));
    }
    spans.push(hint_span(key, theme));
    spans.push(Span::styled(format!(" {what}"), muted));
    used += cells;
  }
  Line::from(spans)
}

fn draw_search_footer(f: &mut Frame<'_>, app: &App, area: Rect) {
  if area.height == 0 {
    return;
  }
  let line = footer_line(&footer_keys(app), app, area.width);
  f.render_widget(Paragraph::new(line), area);
}

/// The results under the banner: the three source boxes, or the Spotify-style lists.
fn draw_search_body(f: &mut Frame<'_>, app: &App, layout_chunk: Rect) {
  if app.multi_search().is_some() {
    draw_multi_search_results(f, app, layout_chunk);
    return;
  }
  // The combined search is the screen of these sources, so it is drawn empty from the start.
  if matches!(
    app.active_source,
    crate::core::source::Source::YouTube
      | crate::core::source::Source::SoundCloud
      | crate::core::source::Source::Bandcamp
  ) {
    draw_multi_search_boxes(f, app, layout_chunk, None);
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
  pub(super) fn multi_app() -> App {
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
  fn multi_search_sits_side_by_side_from_115_columns_and_stacks_below() {
    assert_eq!(multi_search_layout(114), MultiSearchLayout::Stacked);
    assert_eq!(multi_search_layout(115), MultiSearchLayout::SideBySide);
  }

  #[test]
  fn multi_search_draws_three_boxes_and_a_failed_source_does_not_hide_the_others() {
    let app = multi_app();

    let content = rendered(&app, Rect::new(0, 0, 130, 20));

    assert!(content.contains("YouTube Music"), "{content}");
    assert!(content.contains("Firestone - Artist"), "{content}");
    assert!(content.contains("SoundCloud - unavailable"), "{content}");
    assert!(content.contains("yt-dlp failed"), "{content}");
    assert!(content.contains("Bandcamp"), "{content}");
    assert!(content.contains("No results"), "{content}");
  }

  #[test]
  fn a_collection_row_reads_title_artist_and_track_count_after_the_tracks() {
    let mut app = App::default();
    app.start_multi_source_search("kygo".to_string());
    app.set_multi_source_answer(
      1,
      SearchSite::Bandcamp,
      Ok((
        vec![multi_track("Firestone")],
        vec![SearchCollection {
          site: SearchSite::Bandcamp,
          title: "Album".to_string(),
          artist: "Band".to_string(),
          track_count: Some(2),
          url: "https://band.bandcamp.com/album/album".to_string(),
        }],
      )),
    );

    let content = rendered(&app, Rect::new(0, 0, 130, 20));

    let track_at = content
      .find("Firestone - Artist")
      .expect("the track row is drawn");
    let collection_at = content
      .find("▤ Album — Band (2 tracks)")
      .expect("the collection row is drawn");
    assert!(collection_at > track_at, "{content}");
  }

  #[test]
  fn multi_search_stacks_its_boxes_in_a_narrow_terminal() {
    let app = multi_app();

    let content = rendered(&app, Rect::new(0, 0, 100, 40));

    for title in ["YouTube Music", "SoundCloud - unavailable", "Bandcamp"] {
      assert!(content.contains(title), "{title} missing: {content}");
    }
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
}

#[cfg(test)]
mod banner_tests {
  use super::*;
  use crate::core::plugin_api::TrackInfo;
  use crate::core::source::Source;
  use ratatui::{backend::TestBackend, Terminal};

  fn track(name: &str, uri: &str) -> TrackInfo {
    TrackInfo {
      generated_name: None,
      uri: Some(uri.to_string()),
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

  /// A combined search for "kygo": YouTube Music 1 track, SoundCloud failed, Bandcamp 0.
  fn searched_app() -> App {
    let mut app = App::default();
    app.view.input = "kygo".chars().collect();
    app.view.input_idx = 4;
    app.view.input_cursor_position = 4;
    app.start_multi_source_search("kygo".to_string());
    app.set_multi_source_results(
      1,
      SearchSite::YouTubeMusic,
      Ok(vec![track("Firestone", "youtube:firestone")]),
    );
    app.set_multi_source_results(1, SearchSite::SoundCloud, Err("yt-dlp failed".to_string()));
    app.set_multi_source_results(1, SearchSite::Bandcamp, Ok(vec![]));
    app
  }

  fn lines(app: &App, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
      .draw(|f| draw_search_results(f, app, Rect::new(0, 0, width, height)))
      .unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
      .map(|y| {
        (0..width)
          .filter_map(|x| buffer.cell((x, y)))
          .map(|cell| cell.symbol())
          .collect::<String>()
      })
      .collect()
  }

  #[test]
  fn the_banner_shows_the_query_and_the_counts_above_the_boxes_at_140_by_40() {
    let app = searched_app();
    let rows = lines(&app, 140, 40);

    assert!(rows[1].contains("Search: kygo"), "{rows:?}");
    assert!(rows[1].contains("YT 1  SC -  BC 0"), "{rows:?}");
    assert!(rows[3].contains("YouTube Music"), "{rows:?}");
    assert!(rows[4].contains("Firestone - Artist"), "{rows:?}");
    assert!(rows[4].contains("Bandcamp") || rows[3].contains("Bandcamp"));
  }

  #[test]
  fn the_banner_and_the_stacked_boxes_fit_90_by_30() {
    let app = searched_app();
    let rows = lines(&app, 90, 30);

    assert!(rows[1].contains("Search: kygo"), "{rows:?}");
    assert!(rows[1].contains("YT 1  SC -  BC 0"), "{rows:?}");
    let boxes = rows[3..].join("\n");
    for title in ["YouTube Music", "SoundCloud", "Bandcamp"] {
      assert!(boxes.contains(title), "{title} missing:\n{boxes}");
    }
  }

  #[test]
  fn the_boxes_say_enter_to_search_before_the_first_query() {
    let mut app = App::default();
    app.set_active_source(Source::YouTube);
    let rows = lines(&app, 140, 30);
    assert!(rows.join("\n").contains("Enter to search"), "{rows:?}");
  }

  #[test]
  fn the_counts_show_a_spinner_for_a_source_that_still_loads() {
    let mut app = App::default();
    app.start_multi_source_search("kygo".to_string());
    app.view.animation_tick = 3;
    let rows = lines(&app, 140, 30);
    assert!(rows[1].contains("YT ⠸  SC ⠸  BC ⠸"), "{rows:?}");
  }

  #[test]
  fn the_footer_names_the_banner_keys_at_140_by_40() {
    let mut app = searched_app();
    app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
    let rows = lines(&app, 140, 40);
    assert!(
      rows[39].contains("Enter search · Esc back · ↓ results"),
      "{rows:?}"
    );
  }

  #[test]
  fn the_footer_names_a_track_s_keys_at_90_by_30() {
    let mut app = super::tests::multi_app();
    app.view.multi_search_cursor[0] = Some(0);
    let rows = lines(&app, 90, 30);
    assert!(
      rows[29].contains("Enter play · a queue · i preview · v sample · o web · I inbox"),
      "{rows:?}"
    );
    let rows = lines(&app, 140, 30);
    assert!(
      rows[29].contains("w playlist · P save · m link · ^H help"),
      "{rows:?}"
    );
  }

  #[test]
  fn a_footer_too_wide_for_its_line_ends_with_an_ellipsis() {
    let app = App::default();
    let line = footer_line(
      &[("Enter", "play"), ("a", "queue"), ("m", "link")],
      &app,
      18,
    );
    let text: String = line
      .spans
      .iter()
      .map(|span| span.content.as_ref())
      .collect();
    assert_eq!(text, "Enter play…");
    assert!(text.width() <= 18);
  }

  #[test]
  fn the_banner_cursor_sits_after_the_query_inside_the_banner() {
    let mut app = searched_app();
    app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
    let content = Rect::new(0, 0, 140, 40);
    // "Search: " is 8 cells, the query 4 cells: the cursor is at column 1 + 8 + 4.
    assert_eq!(banner_cursor(&app, content), Some((13, 1)));
    app.set_current_route_state(Some(ActiveBlock::SearchResultBlock), None);
    assert_eq!(banner_cursor(&app, content), None);
  }

  #[test]
  fn a_long_query_scrolls_so_the_cursor_stays_in_the_banner() {
    let mut app = App::default();
    app.view.input = "a".repeat(200).chars().collect();
    app.view.input_idx = 200;
    app.view.input_cursor_position = 200;
    app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
    let rows = lines(&app, 60, 10);
    assert!(rows[1].starts_with('│'), "{rows:?}");
    assert!(app.view.input_scroll_offset.get() > 0);
    let (x, _) = banner_cursor(&app, Rect::new(0, 0, 60, 10)).unwrap();
    assert!(x < 59, "cursor leaves the banner at {x}");
  }
}

#[cfg(test)]
mod equalizer_tests {
  use super::*;
  use crate::core::plugin_api::TrackInfo;
  use crate::core::test_helpers::playing_with_art;
  use ratatui::{backend::TestBackend, Terminal};

  #[test]
  fn the_row_of_the_playing_track_shows_the_equalizer_at_the_start() {
    let mut app = App::default();
    app.current_playback_context = Some(playing_with_art("abc123", "https://example.com/a.jpg"));
    app.view.animation_tick = 1;
    app.start_multi_source_search("kygo".to_string());
    let playing = TrackInfo {
      generated_name: None,
      uri: Some("spotify:track:abc123".to_string()),
      name: "Playing".to_string(),
      artists: vec!["Artist".to_string()],
      album: String::new(),
      duration_ms: 185_000,
      id: Some("abc123".to_string()),
      album_id: None,
      artist_refs: vec![],
      is_playable: true,
      is_local: false,
      track_number: 0,
      explicit: false,
      image_url: None,
      release_date: None,
    };
    let other = TrackInfo {
      uri: Some("youtube:other".to_string()),
      name: "Other".to_string(),
      id: Some("other".to_string()),
      ..playing.clone()
    };
    app.set_multi_source_results(1, SearchSite::YouTubeMusic, Ok(vec![playing, other]));

    let mut terminal = Terminal::new(TestBackend::new(140, 30)).unwrap();
    terminal
      .draw(|f| draw_search_results(f, &app, Rect::new(0, 0, 140, 30)))
      .unwrap();
    let buffer = terminal.backend().buffer();
    let row = |y: u16| -> String {
      (0..140)
        .filter_map(|x| buffer.cell((x, y)))
        .map(|cell| cell.symbol())
        .collect()
    };
    let text: Vec<String> = (0..30).map(row).collect();
    let playing_row = text
      .iter()
      .find(|r| r.contains("Playing - Artist"))
      .expect("row drawn");
    assert!(playing_row.contains("▂▅▇"), "{playing_row}");
    let other_row = text
      .iter()
      .find(|r| r.contains("Other - Artist"))
      .expect("row drawn");
    assert!(!other_row.contains("▂▅▇"), "{other_row}");
  }
}
