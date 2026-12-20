use super::*;

pub(super) fn queue_track(uri: Option<&str>, name: &str) -> TrackInfo {
  TrackInfo {
    generated_name: None,
    uri: uri.map(|u| u.to_string()),
    name: name.to_string(),
    artists: vec!["Artist".to_string()],
    album: "Album".to_string(),
    duration_ms: 1000,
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

/// A settings row with no name or description.
pub(super) fn setting(id: &str, value: SettingValue) -> SettingItem {
  SettingItem {
    id: id.to_string(),
    name: String::new(),
    description: String::new(),
    value,
  }
}

pub(super) fn make_app_simple() -> App {
  let (tx, _rx) = channel();
  App::new(tx, UserConfig::new())
}

/// An `App` with the receiver kept, so `dispatch` stays observable.
pub(super) fn session_free_app() -> (App, std::sync::mpsc::Receiver<IoEvent>) {
  let (tx, rx) = channel();
  (App::new(tx, UserConfig::new()), rx)
}
