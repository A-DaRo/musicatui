//! The Album/set detail: a collection's header over its track list. The list says
//! "Loading…" while the tracks are listed and "failed: <reason>" when they are not.

use crate::core::app::{App, ClickTarget, CollectionTracks};
use crate::tui::theme::ThemeExt;
use crate::tui::ui::click_regions;
use crate::tui::ui::playback_marks::PlaybackMarks;
use crate::tui::ui::search::{multi_search_accent, multi_search_row};
use ratatui::{
  layout::{Constraint, Layout, Rect},
  style::{Modifier, Style},
  text::{Line, Span},
  widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph, Wrap},
  Frame,
};

/// The detail screen: the header with the collection's title, artist, source and track count,
/// then its tracks.
pub fn draw_search_collection(f: &mut Frame<'_>, app: &App, area: Rect) {
  let Some(load) = app.search_collection_load() else {
    return;
  };
  let collection = &load.collection;
  let accent = multi_search_accent(collection.site);
  let muted = Style::default().fg(app.user_config.theme.inactive.into());
  let [header, body] = area.layout(&Layout::vertical([
    Constraint::Length(5),
    Constraint::Min(0),
  ]));

  let track_count = match &load.tracks {
    CollectionTracks::Ready(tracks) => Some(tracks.len()),
    _ => collection.track_count,
  };
  let source_line = match track_count {
    Some(count) => format!("{} · {count} tracks", collection.site.title()),
    None => collection.site.title().to_string(),
  };
  let mut lines = vec![Line::from(Span::styled(
    collection.title.clone(),
    Style::default().add_modifier(Modifier::BOLD),
  ))];
  if !collection.artist.is_empty() {
    lines.push(Line::from(collection.artist.clone()));
  }
  lines.push(Line::from(Span::styled(source_line, muted)));
  let header_block = Block::default()
    .borders(Borders::ALL)
    .border_type(BorderType::Rounded)
    .border_style(Style::default().fg(accent))
    .style(app.user_config.theme.base_style());
  f.render_widget(Paragraph::new(lines).block(header_block), header);

  let body_block = Block::default()
    .borders(Borders::ALL)
    .border_type(BorderType::Rounded)
    .border_style(Style::default().fg(accent))
    .style(app.user_config.theme.base_style());
  match &load.tracks {
    CollectionTracks::Loading => {
      f.render_widget(
        Paragraph::new("Loading…").style(muted).block(body_block),
        body,
      );
    }
    CollectionTracks::Failed(reason) => {
      f.render_widget(
        Paragraph::new(format!("failed: {reason}"))
          .style(muted)
          .wrap(Wrap { trim: true })
          .block(body_block),
        body,
      );
    }
    CollectionTracks::Ready(tracks) if tracks.is_empty() => {
      f.render_widget(
        Paragraph::new("No tracks").style(muted).block(body_block),
        body,
      );
    }
    CollectionTracks::Ready(tracks) => {
      let marks = PlaybackMarks::of(app);
      let rows: Vec<ListItem> = tracks
        .iter()
        .map(|track| {
          let uri = track.uri.as_deref();
          let marker = app.multi_search_row_marker(uri.unwrap_or_default());
          ListItem::new(multi_search_row(
            track,
            marker,
            &marks.row_prefix(uri),
            false,
          ))
        })
        .collect();
      let inner = body_block.inner(body);
      let targets: Vec<Option<ClickTarget>> = (0..rows.len())
        .map(|index| Some(ClickTarget::CollectionRow(index)))
        .collect();
      let list = List::new(rows)
        .block(body_block)
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
        .highlight_symbol("> ");
      let mut state = ListState::default().with_selected(app.view.collection_cursor);
      f.render_stateful_widget(list, body, &mut state);
      click_regions::record_list_rows(app, inner, state.offset(), &targets);
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::app::{SearchCollection, SearchSite};
  use crate::core::plugin_api::TrackInfo;
  use crate::core::user_config::UserConfig;
  use ratatui::{backend::TestBackend, Terminal};
  use std::sync::mpsc::channel;
  use std::time::SystemTime;

  fn track(name: &str) -> TrackInfo {
    TrackInfo {
      generated_name: None,
      uri: Some(format!("bandcamp:{name}")),
      name: name.to_string(),
      artists: vec!["Band".to_string()],
      album: "Album".to_string(),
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

  /// The detail of a Bandcamp album, opened and answered with `outcome` (`None` leaves it loading).
  fn detail_app(outcome: Option<Result<Vec<TrackInfo>, String>>) -> App {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.open_search_collection(SearchCollection {
      site: SearchSite::Bandcamp,
      title: "Greatest Hits".to_string(),
      artist: "The Band".to_string(),
      track_count: Some(2),
      url: "https://band.bandcamp.com/album/hits".to_string(),
    });
    if let Some(outcome) = outcome {
      let generation = app.latest_collection_request();
      app.set_collection_tracks(generation, outcome);
    }
    app
  }

  fn rendered(app: &App, area: Rect) -> String {
    let mut terminal = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    terminal
      .draw(|f| draw_search_collection(f, app, area))
      .unwrap();
    let buffer = terminal.backend().buffer();
    (0..area.height)
      .flat_map(|y| (0..area.width).map(move |x| (x, y)))
      .filter_map(|(x, y)| buffer.cell((x, y)).map(|c| c.symbol().to_string()))
      .collect()
  }

  #[test]
  fn the_detail_at_140_by_40_shows_the_header_and_every_track() {
    let app = detail_app(Some(Ok(vec![track("Opener"), track("Closer")])));
    let content = rendered(&app, Rect::new(0, 0, 140, 40));
    assert!(content.contains("Greatest Hits"), "{content}");
    assert!(content.contains("The Band"), "{content}");
    assert!(content.contains("Bandcamp · 2 tracks"), "{content}");
    assert!(content.contains("Opener - Band"), "{content}");
    assert!(content.contains("Closer - Band"), "{content}");
  }

  #[test]
  fn the_detail_at_90_by_30_keeps_its_header_and_tracks_in_view() {
    let app = detail_app(Some(Ok(vec![track("Opener"), track("Closer")])));
    let content = rendered(&app, Rect::new(0, 0, 90, 30));
    assert!(content.contains("Greatest Hits"), "{content}");
    assert!(content.contains("Opener - Band"), "{content}");
  }

  #[test]
  fn the_detail_says_loading_until_its_tracks_arrive() {
    let app = detail_app(None);
    let content = rendered(&app, Rect::new(0, 0, 90, 30));
    assert!(content.contains("Loading…"), "{content}");
  }

  #[test]
  fn a_failed_listing_says_why_and_never_stays_silent() {
    let app = detail_app(Some(Err("yt-dlp failed".to_string())));
    let content = rendered(&app, Rect::new(0, 0, 140, 40));
    assert!(content.contains("failed: yt-dlp failed"), "{content}");
  }
}
