//! What a sidebar row, a key, or a setting needs before it can do anything:
//! a Spotify session, a capability of the active source, or one particular
//! source. The three terminal tables (sidebar, help menu, settings) carry a
//! [`Requirement`] per row and filter through [`availability`], so the rows
//! a frontend offers and the keys that work cannot disagree.

use crate::core::source::Source;

/// A capability of the active source, one per `Source::supports_*` predicate.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Capability {
  Search,
  PlaylistWrite,
  Like,
  PlaylistSync,
}

impl Capability {
  pub fn supported_by(self, source: Source) -> bool {
    match self {
      Capability::Search => source.supports_search(),
      Capability::PlaylistWrite => source.supports_playlist_write(),
      Capability::Like => source.supports_like(),
      Capability::PlaylistSync => source.supports_playlist_sync(),
    }
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Requirement {
  None,
  /// A Spotify session, whatever the browse scope.
  SpotifySession,
  /// The active source must have the capability.
  Capability(Capability),
  /// Met when any one is met; unmet, it reports the first one.
  AnyOf(&'static [Requirement]),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Availability {
  Available,
  NeedsSpotify,
  /// The active source cannot do it.
  NotForSource(Source),
}

impl Availability {
  pub fn is_available(self) -> bool {
    self == Availability::Available
  }

  /// The suffix in the selected language, including the localized source name.
  pub fn localized_hint(self, strings: &crate::core::i18n::Strings) -> Option<String> {
    match self {
      Availability::Available => None,
      Availability::NeedsSpotify => Some(strings.help.needs_spotify.to_string()),
      Availability::NotForSource(source) => Some(
        strings
          .help
          .not_for_source(strings.sidebar.source_label(source)),
      ),
    }
  }
}

pub fn availability(
  requirement: Requirement,
  source: Source,
  spotify_connected: bool,
) -> Availability {
  let session = |met: bool| {
    if met {
      Availability::Available
    } else {
      Availability::NeedsSpotify
    }
  };
  match requirement {
    Requirement::None => Availability::Available,
    Requirement::SpotifySession => session(spotify_connected),
    Requirement::Capability(capability) => {
      if !capability.supported_by(source) {
        Availability::NotForSource(source)
      } else {
        Availability::Available
      }
    }
    Requirement::AnyOf(options) => options
      .iter()
      .map(|option| availability(*option, source, spotify_connected))
      .find(|met| met.is_available())
      .or_else(|| {
        options
          .first()
          .map(|first| availability(*first, source, spotify_connected))
      })
      .unwrap_or(Availability::Available),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn no_requirement_is_always_available() {
    for source in Source::ALL {
      assert!(availability(Requirement::None, source, false).is_available());
    }
  }

  #[test]
  fn a_session_requirement_ignores_the_browse_scope() {
    for source in Source::ALL {
      assert_eq!(
        availability(Requirement::SpotifySession, source, true),
        Availability::Available
      );
      assert_eq!(
        availability(Requirement::SpotifySession, source, false),
        Availability::NeedsSpotify
      );
    }
  }

  #[test]
  fn a_capability_needs_the_source_to_have_it() {
    let like = Requirement::Capability(Capability::Like);
    assert_eq!(
      availability(like, Source::Bandcamp, true),
      Availability::NotForSource(Source::Bandcamp)
    );
    let search = Requirement::Capability(Capability::Search);
    assert_eq!(
      availability(search, Source::Bandcamp, false),
      Availability::Available
    );
  }

  #[test]
  fn playlist_sync_needs_a_capable_source() {
    let sync = Requirement::Capability(Capability::PlaylistSync);
    assert_eq!(
      availability(sync, Source::YouTube, false),
      Availability::Available
    );
    assert_eq!(
      availability(sync, Source::Bandcamp, true),
      Availability::NotForSource(Source::Bandcamp)
    );
  }

  #[test]
  fn any_of_is_met_by_one_option_and_reports_the_first_otherwise() {
    let search_or_like = Requirement::AnyOf(&[
      Requirement::Capability(Capability::Like),
      Requirement::Capability(Capability::Search),
    ]);
    assert_eq!(
      availability(search_or_like, Source::YouTube, false),
      Availability::Available
    );
    let like_or_sync = Requirement::AnyOf(&[
      Requirement::Capability(Capability::Like),
      Requirement::Capability(Capability::PlaylistSync),
    ]);
    assert_eq!(
      availability(like_or_sync, Source::Bandcamp, true),
      Availability::NotForSource(Source::Bandcamp)
    );
  }

  #[test]
  fn hints_name_the_source_or_spotify() {
    assert_eq!(
      Availability::Available.localized_hint(&crate::core::i18n::EN),
      None
    );
    assert_eq!(
      Availability::NeedsSpotify
        .localized_hint(&crate::core::i18n::EN)
        .as_deref(),
      Some("needs Spotify")
    );
    assert_eq!(
      Availability::NotForSource(Source::Bandcamp)
        .localized_hint(&crate::core::i18n::EN)
        .as_deref(),
      Some("not for Bandcamp")
    );
  }
}
