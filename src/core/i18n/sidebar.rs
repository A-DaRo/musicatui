//! Sidebar labels and messages shared by frontends.

#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct SidebarStrings {
  pub library: &'static str,
  pub friends: &'static str,
  pub stats: &'static str,
  pub artists: &'static str,
  pub youtube_playlists: &'static str,
  pub playlists: &'static str,
  pub youtube: &'static str,
  pub bandcamp: &'static str,
  pub soundcloud: &'static str,
}

pub const EN: SidebarStrings = SidebarStrings {
  library: "Library",
  friends: "Friends",
  stats: "Stats",
  artists: "Artists",
  youtube_playlists: "YouTube Playlists",
  playlists: "Playlists",
  youtube: "YouTube",
  bandcamp: "Bandcamp",
  soundcloud: "SoundCloud",
};

pub const ZH_HANS: SidebarStrings = SidebarStrings {
  library: "音乐库",
  friends: "好友",
  stats: "统计",
  artists: "艺人",
  youtube_playlists: "YouTube 播放列表",
  playlists: "播放列表",
  ..EN
};
pub const ZH_HANT: SidebarStrings = SidebarStrings {
  library: "音樂庫",
  friends: "好友",
  stats: "統計",
  artists: "藝人",
  youtube_playlists: "YouTube 播放清單",
  playlists: "播放清單",
  ..EN
};

impl SidebarStrings {
  pub fn source_label(&self, source: crate::core::source::Source) -> &'static str {
    use crate::core::source::Source;
    match source {
      Source::YouTube => self.youtube,
      Source::Bandcamp => self.bandcamp,
      Source::SoundCloud => self.soundcloud,
    }
  }
}
