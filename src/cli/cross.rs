//! `spotatui cross`: edit the cross-source playlist file from the command line.
//!
//! `add` takes a Bandcamp, SoundCloud or YouTube link, or one of the
//! `bandcamp:`, `soundcloud:` or `youtube:` URIs. Without `--artist` and
//! `--title`, the track's metadata is read with yt-dlp; nothing is downloaded,
//! and a Bandcamp read is logged out like every Bandcamp call. `list` and
//! `remove` number the entries from 1, as `list` prints them.

use std::io::{IsTerminal, Write};
use std::path::Path;

use anyhow::{anyhow, bail, Result};
use clap::{Arg, ArgAction, ArgMatches, Command};

use crate::core::cross_playlists::{
  add_entry, delete_playlist, store, CandidateSite, CrossEntry, CrossFile, DEFAULT_PLAYLIST,
};
use crate::infra::youtube::site::Site;
use crate::infra::youtube::YouTubeSource;

pub fn cross_subcommand() -> Command {
  let command = Command::new("cross")
    .about(
      "Manage cross-source playlists: one track with its Bandcamp, YouTube and SoundCloud copies",
    )
    .subcommand_required(true)
    .subcommand(
      Command::new("add")
        .about("Add a track from a Bandcamp, SoundCloud or YouTube link or URI")
        .arg(Arg::new("input").required(true).value_name("URL_OR_URI"))
        .arg(
          Arg::new("playlist")
            .long("playlist")
            .value_name("NAME")
            .default_value(DEFAULT_PLAYLIST)
            .help("Cross playlist to add to"),
        )
        .arg(
          Arg::new("verified")
            .long("verified")
            .action(ArgAction::SetTrue)
            .help("Mark this copy as the one picked by the user"),
        )
        .arg(Arg::new("artist").long("artist").value_name("ARTIST"))
        .arg(Arg::new("title").long("title").value_name("TITLE"))
        .arg(
          Arg::new("duration-ms")
            .long("duration-ms")
            .value_name("MS")
            .value_parser(clap::value_parser!(u64)),
        ),
    )
    .subcommand(
      Command::new("list")
        .about("List the cross playlists, or the entries of one")
        .arg(Arg::new("name").value_name("NAME")),
    )
    .subcommand(
      Command::new("remove")
        .about("Remove one entry, by the number that list shows")
        .arg(Arg::new("name").required(true).value_name("NAME"))
        .arg(
          Arg::new("index")
            .required(true)
            .value_name("INDEX")
            .value_parser(clap::value_parser!(usize)),
        ),
    )
    .subcommand(
      Command::new("delete")
        .about("Delete a whole cross playlist and its entries")
        .arg(Arg::new("name").required(true).value_name("NAME"))
        .arg(
          Arg::new("yes")
            .long("yes")
            .action(ArgAction::SetTrue)
            .help("Delete without asking"),
        ),
    );
  #[cfg(feature = "mcp-server")]
  let command = command.subcommand(
    Command::new("play")
      .about("Start a cross playlist in the running spotatui")
      .long_about(
        "Start a cross playlist in the running spotatui, replacing what is queued. The \
         running spotatui must have behavior.mcp_enabled set; this command does not start \
         playback itself.",
      )
      .arg(
        Arg::new("name")
          .required(true)
          .value_name("NAME")
          .help("Playlist name, matched exactly first, then ignoring case"),
      )
      .arg(
        Arg::new("shuffle")
          .long("shuffle")
          .action(ArgAction::SetTrue)
          .help("Play the entries in a random order"),
      ),
  );
  command
}

/// Runs one `cross` subcommand against the default file and returns what to print.
pub fn handle_cross_matches(matches: &ArgMatches) -> Result<String> {
  let path = store::default_path()?;
  match matches.subcommand() {
    Some(("add", add)) => add_track(add, &path),
    Some(("list", list)) => {
      list_playlists(list.get_one::<String>("name").map(String::as_str), &path)
    }
    Some(("remove", remove)) => remove_entry(
      remove.get_one::<String>("name").expect("required by clap"),
      *remove.get_one::<usize>("index").expect("required by clap"),
      &path,
    ),
    Some(("delete", delete)) => delete_playlist_command(
      delete.get_one::<String>("name").expect("required by clap"),
      delete.get_flag("yes"),
      &path,
      std::io::stdin().is_terminal(),
      ask_on_terminal,
    ),
    _ => bail!("expected add, list, remove or delete"),
  }
}

/// A link or URI resolved to the site, and the target that site's calls take.
#[derive(Debug, PartialEq, Eq)]
struct Input {
  site: Site,
  target: String,
}

/// Resolves a URI (`bandcamp:`, `soundcloud:`, `youtube:`) or a link.
fn parse_input(input: &str) -> Result<Input> {
  let input = input.trim();
  if Site::from_uri(input).is_some() {
    let (site, target) = Site::target_from_uri(input)?;
    return Ok(Input { site, target });
  }
  let not_supported = || anyhow!("not a Bandcamp, SoundCloud or YouTube link or URI");
  let mut url = url::Url::parse(input).map_err(|_| not_supported())?;
  let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
  let on = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
  if on("bandcamp.com") || on("soundcloud.com") {
    // Tracking parameters and fragments are not part of the track.
    url.set_query(None);
    url.set_fragment(None);
    let site = if on("bandcamp.com") {
      Site::Bandcamp
    } else {
      Site::SoundCloud
    };
    return Ok(Input {
      site,
      target: url.to_string(),
    });
  }
  let video_id = if host == "youtu.be" {
    url
      .path()
      .trim_matches('/')
      .split('/')
      .next()
      .map(str::to_string)
  } else if on("youtube.com") {
    url
      .query_pairs()
      .find(|(key, _)| key == "v")
      .map(|(_, value)| value.into_owned())
  } else {
    None
  };
  match video_id {
    Some(id) => Ok(Input {
      site: Site::YouTube,
      target: id,
    }),
    None => Err(not_supported()),
  }
}

fn candidate_site(site: Site) -> CandidateSite {
  match site {
    Site::YouTube => CandidateSite::YouTube,
    Site::Bandcamp => CandidateSite::Bandcamp,
    Site::SoundCloud => CandidateSite::SoundCloud,
  }
}

fn add_track(matches: &ArgMatches, path: &Path) -> Result<String> {
  let input = parse_input(
    matches
      .get_one::<String>("input")
      .expect("required by clap"),
  )?;
  let uri = input.site.page_uri(&input.target)?;
  let playlist_name = matches
    .get_one::<String>("playlist")
    .cloned()
    .unwrap_or_else(|| DEFAULT_PLAYLIST.to_string());
  let verified = matches.get_flag("verified");
  let flag_duration = matches.get_one::<u64>("duration-ms").copied();

  let (artist, title, duration_ms) = match (
    matches.get_one::<String>("artist").cloned(),
    matches.get_one::<String>("title").cloned(),
  ) {
    (Some(artist), Some(title)) => (artist, title, flag_duration),
    (artist, title) => {
      let meta = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(YouTubeSource::new(None).track_metadata(input.site, &input.target))?;
      (
        artist.unwrap_or(meta.artist),
        title.unwrap_or(meta.title),
        flag_duration.or(meta.duration_ms),
      )
    }
  };
  if artist.trim().is_empty() || title.trim().is_empty() {
    bail!("the track needs an artist and a title (pass --artist and --title)");
  }

  add_entry(
    path,
    &playlist_name,
    candidate_site(input.site),
    &uri,
    &artist,
    &title,
    duration_ms,
    verified,
  )
}

fn list_playlists(name: Option<&str>, path: &Path) -> Result<String> {
  let file = store::load(path)?;
  match name {
    Some(name) => {
      let playlist = file
        .playlist(name)
        .ok_or_else(|| anyhow!("no cross playlist named \"{name}\""))?;
      if playlist.entries.is_empty() {
        return Ok(format!("\"{name}\" has no entries."));
      }
      Ok(
        playlist
          .entries
          .iter()
          .enumerate()
          .map(|(i, entry)| format!("{}. {}", i + 1, describe(entry)))
          .collect::<Vec<_>>()
          .join("\n"),
      )
    }
    None if file.playlists.is_empty() => Ok("No cross playlists yet.".to_string()),
    None => Ok(
      file
        .playlists
        .iter()
        .map(|p| format!("{} ({} entries)", p.name, p.entries.len()))
        .collect::<Vec<_>>()
        .join("\n"),
    ),
  }
}

/// Deletes cross playlist `name`. Without `yes` it asks first when `interactive` (stdin is a
/// terminal), and refuses when it cannot ask. `answer` gets the question and says whether to
/// go ahead.
fn delete_playlist_command(
  name: &str,
  yes: bool,
  path: &Path,
  interactive: bool,
  answer: impl FnOnce(&str) -> Result<bool>,
) -> Result<String> {
  let file = store::load(path)?;
  let list = file
    .playlist(name)
    .ok_or_else(|| anyhow!("no cross playlist named \"{name}\""))?;
  if !yes {
    if !interactive {
      bail!("not a terminal, so \"{name}\" was not deleted; pass --yes to delete without asking");
    }
    let question = format!(
      "Delete playlist \"{name}\" ({} tracks)? [y/N] ",
      list.entries.len()
    );
    if !answer(&question)? {
      return Ok(format!("Kept \"{name}\""));
    }
  }
  let count = delete_playlist(path, name)?;
  Ok(format!("Deleted \"{name}\" ({count} tracks)"))
}

/// Prints `question` and reads one line from the terminal: `y` or `yes` is a yes.
fn ask_on_terminal(question: &str) -> Result<bool> {
  print!("{question}");
  std::io::stdout().flush()?;
  let mut line = String::new();
  std::io::stdin().read_line(&mut line)?;
  Ok(matches!(line.trim().to_lowercase().as_str(), "y" | "yes"))
}

/// One entry for `list`: artist, title, and each copy with its state.
fn describe(entry: &CrossEntry) -> String {
  let copies: Vec<String> = [
    ("bandcamp", CandidateSite::Bandcamp),
    ("youtube", CandidateSite::YouTube),
    ("soundcloud", CandidateSite::SoundCloud),
  ]
  .into_iter()
  .filter_map(|(label, site)| {
    entry.candidates.get(site).map(|candidate| {
      let mut state = Vec::new();
      if candidate.verified {
        state.push("verified");
      }
      if candidate.streamable == Some(false) {
        state.push("not streamable");
      }
      if state.is_empty() {
        label.to_string()
      } else {
        format!("{label} ({})", state.join(", "))
      }
    })
  })
  .collect();
  format!(
    "{} - {} [{}]",
    entry.artist,
    entry.title,
    if copies.is_empty() {
      "no copies".to_string()
    } else {
      copies.join(", ")
    }
  )
}

fn remove_entry(name: &str, index: usize, path: &Path) -> Result<String> {
  store::update(path, |file: &mut CrossFile| {
    let playlist = file
      .playlists
      .iter_mut()
      .find(|p| p.name == name)
      .ok_or_else(|| anyhow!("no cross playlist named \"{name}\""))?;
    if index == 0 || index > playlist.entries.len() {
      bail!(
        "\"{name}\" has entries 1 to {}; {index} is out of range",
        playlist.entries.len()
      );
    }
    let removed = playlist.entries.remove(index - 1);
    Ok(format!(
      "Removed {} - {} from \"{name}\"",
      removed.artist, removed.title
    ))
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::cross_playlists::Candidate;

  #[test]
  fn bandcamp_and_soundcloud_links_keep_only_the_track_page() {
    assert_eq!(
      parse_input("https://artist.bandcamp.com/track/song?from=search#x").unwrap(),
      Input {
        site: Site::Bandcamp,
        target: "https://artist.bandcamp.com/track/song".into()
      }
    );
    assert_eq!(
      parse_input("https://soundcloud.com/user/slug").unwrap(),
      Input {
        site: Site::SoundCloud,
        target: "https://soundcloud.com/user/slug".into()
      }
    );
  }

  #[test]
  fn youtube_links_and_uris_resolve_to_the_video_id() {
    for input in [
      "https://www.youtube.com/watch?v=5NV6Rdv1a3I&t=5",
      "https://youtu.be/5NV6Rdv1a3I",
      "youtube:5NV6Rdv1a3I",
    ] {
      assert_eq!(
        parse_input(input).unwrap(),
        Input {
          site: Site::YouTube,
          target: "5NV6Rdv1a3I".into()
        },
        "{input}"
      );
    }
  }

  #[test]
  fn other_hosts_and_bad_uris_are_refused() {
    for input in [
      "https://example.com/watch?v=5NV6Rdv1a3I",
      "https://bandcamp.com.evil.example/track/x",
      "bandcamp:not base64!",
      "not a url",
      "https://www.youtube.com/watch",
    ] {
      assert!(parse_input(input).is_err(), "{input}");
    }
  }

  #[test]
  fn list_and_remove_number_entries_from_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    store::update(&path, |file| {
      let playlist = file.playlist_or_create("Inbox");
      for title in ["First", "Second"] {
        playlist.entries.push(CrossEntry {
          artist: "A".into(),
          title: title.into(),
          duration_ms: None,
          added: "2026-12-13T12:00:00Z".into(),
          candidates: Default::default(),
          local_path: None,
        });
      }
      Ok(())
    })
    .unwrap();

    let listed = list_playlists(Some("Inbox"), &path).unwrap();
    assert_eq!(
      listed,
      "1. A - First [no copies]\n2. A - Second [no copies]"
    );
    assert!(remove_entry("Inbox", 0, &path).is_err());
    assert!(remove_entry("Inbox", 3, &path).is_err());
    assert_eq!(
      remove_entry("Inbox", 1, &path).unwrap(),
      "Removed A - First from \"Inbox\""
    );
    assert_eq!(
      list_playlists(Some("Inbox"), &path).unwrap(),
      "1. A - Second [no copies]"
    );
    assert!(list_playlists(Some("Missing"), &path).is_err());
  }

  #[test]
  fn a_copy_shows_its_verified_and_failed_state() {
    let entry = CrossEntry {
      artist: "A".into(),
      title: "B".into(),
      duration_ms: None,
      added: "2026-12-13T12:00:00Z".into(),
      candidates: crate::core::cross_playlists::Candidates {
        bandcamp: Some(Candidate {
          uri: "bandcamp:x".into(),
          verified: true,
          streamable: Some(false),
        }),
        youtube: Some(Candidate {
          uri: "youtube:y".into(),
          verified: false,
          streamable: None,
        }),
        soundcloud: None,
      },
      local_path: None,
    };
    assert_eq!(
      describe(&entry),
      "A - B [bandcamp (verified, not streamable), youtube]"
    );
  }

  #[cfg(feature = "mcp-server")]
  #[test]
  fn play_takes_a_name_and_an_optional_shuffle_flag() {
    let matches = cross_subcommand()
      .try_get_matches_from(["cross", "play", "Night Drive", "--shuffle"])
      .unwrap();
    let (subcommand, play) = matches.subcommand().expect("a subcommand");
    assert_eq!(subcommand, "play");
    assert_eq!(
      play.get_one::<String>("name").map(String::as_str),
      Some("Night Drive")
    );
    assert!(play.get_flag("shuffle"));

    let plain = cross_subcommand()
      .try_get_matches_from(["cross", "play", "Inbox"])
      .unwrap();
    let (_, play) = plain.subcommand().expect("play");
    assert!(!play.get_flag("shuffle"));
  }

  #[cfg(feature = "mcp-server")]
  #[test]
  fn play_needs_a_playlist_name() {
    assert!(cross_subcommand()
      .try_get_matches_from(["cross", "play"])
      .is_err());
    assert!(cross_subcommand()
      .try_get_matches_from(["cross", "play", "Inbox", "--loud"])
      .is_err());
  }
}

#[cfg(test)]
mod delete_tests {
  use super::*;

  fn file_with_inbox(path: &Path) {
    store::update(path, |file| {
      let playlist = file.playlist_or_create("Inbox");
      for title in ["First", "Second"] {
        playlist.entries.push(CrossEntry {
          artist: "A".into(),
          title: title.into(),
          duration_ms: None,
          added: "2026-12-13T12:00:00Z".into(),
          candidates: Default::default(),
          local_path: None,
        });
      }
      Ok(())
    })
    .unwrap();
  }

  fn has_inbox(path: &Path) -> bool {
    store::load(path).unwrap().playlist("Inbox").is_some()
  }

  #[test]
  fn delete_is_refused_without_a_terminal_and_without_yes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    file_with_inbox(&path);
    let error = delete_playlist_command("Inbox", false, &path, false, |_| {
      panic!("nothing to ask without a terminal")
    })
    .unwrap_err()
    .to_string();
    assert!(error.contains("--yes"), "{error}");
    assert!(has_inbox(&path));
  }

  #[test]
  fn yes_deletes_without_asking_even_without_a_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    file_with_inbox(&path);
    let message =
      delete_playlist_command("Inbox", true, &path, false, |_| panic!("--yes never asks")).unwrap();
    assert_eq!(message, "Deleted \"Inbox\" (2 tracks)");
    assert!(!has_inbox(&path));
  }

  #[test]
  fn on_a_terminal_the_question_names_the_playlist_and_only_a_yes_deletes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    file_with_inbox(&path);
    let mut asked = String::new();
    let kept = delete_playlist_command("Inbox", false, &path, true, |question| {
      asked = question.to_string();
      Ok(false)
    })
    .unwrap();
    assert_eq!(kept, "Kept \"Inbox\"");
    assert_eq!(asked, "Delete playlist \"Inbox\" (2 tracks)? [y/N] ");
    assert!(has_inbox(&path));
    delete_playlist_command("Inbox", false, &path, true, |_| Ok(true)).unwrap();
    assert!(!has_inbox(&path));
  }

  #[test]
  fn a_missing_playlist_is_an_error_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    file_with_inbox(&path);
    assert!(delete_playlist_command("Late", true, &path, false, |_| Ok(true)).is_err());
    assert!(has_inbox(&path));
  }
}
