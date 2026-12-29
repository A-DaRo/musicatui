//! `musicatui cross`: edit the cross-source playlist file from the command line.
//!
//! `add` takes a Bandcamp, SoundCloud or YouTube link, or one of the
//! `bandcamp:`, `soundcloud:` or `youtube:` URIs. Without `--artist` and
//! `--title`, the track's metadata is read with yt-dlp; nothing is downloaded,
//! and a Bandcamp read is logged out like every Bandcamp call. `list` and
//! `remove` number the entries from 1, as `list` prints them.

use std::io::{IsTerminal, Write};
use std::path::Path;

use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, Utc};
use clap::{Arg, ArgAction, ArgMatches, Command};

use crate::core::cross_playlists::{
  add_entry, delete_playlist, library, link, store, CandidateSite, CrossEntry, CrossFile,
  DEFAULT_PLAYLIST,
};
#[cfg(feature = "mcp-server")]
use crate::core::now_status::NowStatus;
use crate::core::pending_match as pending;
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
      Command::new("tracks")
        .about("List every distinct track of the cross playlists, one TSV line each")
        .long_about(
          "One line per distinct track: key, artist, title, duration (m:ss or empty), the sites \
           with a copy (BC, YT, SC), and the playlists holding it. The key is what `cross match \
           --entry` takes.",
        )
        .arg(format_arg()),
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
    )
    .subcommand(
      Command::new("match")
        .about("Pick the copy of the track waiting from the Player's find key")
        .long_about(
          "Sets the link as the verified copy of the track that the Player's find key sent to a \
           web app, in every cross playlist that holds it. The link must be a track page: a \
           YouTube Music or YouTube watch link, a SoundCloud track link, or a Bandcamp track \
           link. The optional --artist, --title and --duration-ms must match the waiting track.",
        )
        .arg(Arg::new("url").required(true).value_name("URL"))
        .arg(
          Arg::new("entry")
            .long("entry")
            .value_name("KEY")
            .conflicts_with("artist")
            .conflicts_with("title")
            .help("Match the copy to the library track with this key, not the waiting one"),
        )
        .arg(Arg::new("artist").long("artist").value_name("ARTIST"))
        .arg(Arg::new("title").long("title").value_name("TITLE"))
        .arg(
          Arg::new("duration-ms")
            .long("duration-ms")
            .value_name("MS")
            .value_parser(clap::value_parser!(u64)),
        ),
    );
  #[cfg(feature = "mcp-server")]
  let command = command
    .mut_subcommand("match", |matched| {
      matched.arg(
        Arg::new("now")
          .long("now")
          .action(ArgAction::SetTrue)
          .conflicts_with("entry")
          .conflicts_with("artist")
          .conflicts_with("title")
          .help("Match the copy to the track playing now"),
      )
    })
    .subcommand(
      Command::new("now")
        .about("Print the track playing now as a picker line")
        .arg(format_arg()),
    );
  #[cfg(feature = "mcp-server")]
  let mut command = command.subcommand(
    Command::new("play")
      .about("Start a cross playlist in the running musicatui")
      .long_about(
        "Start a cross playlist in the running musicatui, replacing what is queued. The \
         running musicatui must have behavior.mcp_enabled set; this command does not start \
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
  command = command.subcommand(
    Command::new("eval")
      .about("Evaluate the cross-link matcher thresholds on a calibration dataset")
      .arg(
        Arg::new("file")
          .long("file")
          .value_name("PATH")
          .help("JSON calibration dataset (defaults to the built-in set)"),
      )
      .arg(
        Arg::new("max-ber")
          .long("max-ber")
          .value_name("BER")
          .value_parser(clap::value_parser!(f64))
          .help("Maximum sliding bit error rate"),
      )
      .arg(
        Arg::new("min-margin")
          .long("min-margin")
          .value_name("MARGIN")
          .value_parser(clap::value_parser!(f64))
          .help("Minimum gap between mean BER and best offset BER"),
      ),
  );
  command
}

/// `musicatui open-url <URL>`: handle `music-queue://` links directly.
pub fn open_url_subcommand() -> Command {
  Command::new("open-url")
    .about("Handle a music-queue:// URL (add or match a track)")
    .arg(Arg::new("url").required(true).value_name("URL"))
}

/// Executes `musicatui open-url <URL>` against the default cross-playlist file.
pub fn handle_open_url_matches(matches: &ArgMatches) -> Result<String> {
  use crate::core::cross_playlists::matcher::{parse_music_queue_url, OpenUrlAction};
  let raw = matches.get_one::<String>("url").expect("required by clap");
  let path = store::default_path()?;
  match parse_music_queue_url(raw)? {
    OpenUrlAction::Add {
      items,
      playlist,
      verified,
    } => {
      let playlist_name = playlist.as_deref().unwrap_or(DEFAULT_PLAYLIST);
      let total = items.len();
      let mut added = 0usize;
      for item in items {
        let mut argv: Vec<String> = vec![
          "cross".into(),
          "add".into(),
          item.url,
          "--playlist".into(),
          playlist_name.into(),
        ];
        if verified {
          argv.push("--verified".into());
        }
        if let Some(artist) = item.artist {
          argv.push("--artist".into());
          argv.push(artist);
        }
        if let Some(title) = item.title {
          argv.push("--title".into());
          argv.push(title);
        }
        if let Some(duration_ms) = item.duration_ms {
          argv.push("--duration-ms".into());
          argv.push(duration_ms.to_string());
        }
        let parsed = cross_subcommand().try_get_matches_from(argv)?;
        if handle_cross_matches(&parsed).is_ok() {
          added += 1;
        }
      }
      if added < total {
        bail!("added {added} of {total} track(s) to {playlist_name}");
      }
      Ok(format!(
        "Added {added} of {total} track(s) to {playlist_name} ({})",
        path.display()
      ))
    }
    OpenUrlAction::Match { url, entry } => {
      let mut argv = vec!["cross", "match", &url];
      if let Some(ref key) = entry {
        argv.extend(["--entry", key]);
      } else {
        let has_waiting = pending::path()
          .and_then(|p| pending::load(&p).ok().flatten())
          .is_some_and(|m| pending::is_fresh(&m, Utc::now()));
        if !has_waiting {
          argv.push("--now");
        }
      }
      let parsed = cross_subcommand().try_get_matches_from(argv)?;
      handle_cross_matches(&parsed)
    }
  }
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
    Some(("tracks", _)) => cross_tracks(&path),
    Some(("match", matched)) if matched.get_one::<String>("entry").is_some() => {
      let key = matched.get_one::<String>("entry").expect("checked above");
      match_entry(matched, key, &path)
    }
    Some(("match", matched)) => {
      let pending_path =
        pending::path().ok_or_else(|| anyhow!("no state directory for the waiting match"))?;
      match_track(matched, &path, &pending_path, Utc::now())
    }
    Some(("eval", eval_matches)) => eval_matcher(eval_matches),
    _ => bail!("expected add, list, remove, delete, tracks, match, eval or now"),
  }
}

fn eval_matcher(matches: &ArgMatches) -> Result<String> {
  use crate::core::cross_playlists::matcher::{
    builtin_eval_dataset, evaluate_pairs, EvalDataset, DEFAULT_MAX_BER, DEFAULT_MIN_MARGIN,
  };
  let dataset: EvalDataset = match matches.get_one::<String>("file") {
    Some(file_path) => {
      let text = std::fs::read_to_string(file_path)?;
      serde_json::from_str(&text)?
    }
    None => builtin_eval_dataset(),
  };
  let max_ber = matches
    .get_one::<f64>("max-ber")
    .copied()
    .unwrap_or(DEFAULT_MAX_BER);
  let min_margin = matches
    .get_one::<f64>("min-margin")
    .copied()
    .unwrap_or(DEFAULT_MIN_MARGIN);
  let report = evaluate_pairs(&dataset, max_ber, min_margin);
  Ok(format!(
    "pairs: {} | tp: {} fp: {} tn: {} fn: {} | precision: {:.3} | recall: {:.3} (max_ber={max_ber:.3}, min_margin={min_margin:.3})",
    dataset.pairs.len(),
    report.tp,
    report.fp,
    report.tn,
    report.fn_,
    report.precision,
    report.recall
  ))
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

/// The track page a `match` link names, as the copy's URI and its site. Only track pages pass:
/// https links to a YouTube watch page, a SoundCloud `user/track` page, or a Bandcamp
/// `artist.bandcamp.com/track/slug` page. Sets, albums, playlists and any other host are refused.
fn track_link(input: &str) -> Result<(CandidateSite, String)> {
  let not_a_track = || anyhow!("not a YouTube Music, YouTube, SoundCloud or Bandcamp track link");
  let url = url::Url::parse(input.trim()).map_err(|_| not_a_track())?;
  if url.scheme() != "https" {
    bail!("only https track links are accepted");
  }
  let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
  let segments: Vec<&str> = url
    .path_segments()
    .map(|parts| parts.filter(|part| !part.is_empty()).collect())
    .unwrap_or_default();
  if host == "music.youtube.com" || host == "www.youtube.com" {
    if segments != ["watch"] {
      return Err(not_a_track());
    }
    let id = url
      .query_pairs()
      .find(|(key, _)| key == "v")
      .map(|(_, value)| value.into_owned())
      .unwrap_or_default();
    let valid = id.len() == 11
      && id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid {
      return Err(not_a_track());
    }
    return Ok((CandidateSite::YouTube, Site::YouTube.page_uri(&id)?));
  }
  if host == "soundcloud.com" {
    if segments.len() != 2 || segments.contains(&"sets") {
      return Err(not_a_track());
    }
    let target = format!("https://soundcloud.com/{}/{}", segments[0], segments[1]);
    return Ok((
      CandidateSite::SoundCloud,
      Site::SoundCloud.page_uri(&target)?,
    ));
  }
  if let Some(artist) = host.strip_suffix(".bandcamp.com") {
    if artist.is_empty() || artist == "www" || segments.len() != 2 || segments[0] != "track" {
      return Err(not_a_track());
    }
    let target = format!("https://{host}/track/{}", segments[1]);
    return Ok((CandidateSite::Bandcamp, Site::Bandcamp.page_uri(&target)?));
  }
  Err(not_a_track())
}

/// `cross match`: sets the link as the verified copy of the waiting track, in every cross
/// playlist that holds it, then clears the waiting match. The running TUI sees the new copy
/// through the same file-change check that `cross add` relies on.
fn match_track(
  matches: &ArgMatches,
  cross_path: &Path,
  pending_path: &Path,
  now: DateTime<Utc>,
) -> Result<String> {
  let (site, uri) = track_link(matches.get_one::<String>("url").expect("required by clap"))?;
  let linked = link::link_waiting_copy(cross_path, pending_path, now, site, &uri)?;
  Ok(linked_report(&linked))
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
        preferred: None,
        rejected: Vec::new(),
        bandcamp_album_wishlisted: false,
        bandcamp: Some(Candidate {
          uri: "bandcamp:x".into(),
          verified: true,
          streamable: Some(false),
          evidence: None,
        }),
        youtube: Some(Candidate {
          uri: "youtube:y".into(),
          verified: false,
          streamable: None,
          evidence: None,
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

#[cfg(test)]
mod match_command_tests {
  use super::*;
  use crate::core::cross_playlists::{CrossPlaylist, DEFAULT_PLAYLIST as LIST};
  use crate::core::pending_match::PendingMatch;
  use chrono::{Duration, TimeZone};

  fn command(args: &[&str]) -> ArgMatches {
    cross_subcommand()
      .try_get_matches_from(std::iter::once("cross").chain(args.iter().copied()))
      .unwrap()
      .subcommand_matches("match")
      .unwrap()
      .clone()
  }

  #[test]
  fn accepted_track_links_become_the_copy_uri_of_their_site() {
    let cases = [
      (
        "https://music.youtube.com/watch?v=dQw4w9WgXcQ&si=tracking",
        CandidateSite::YouTube,
        "youtube:dQw4w9WgXcQ".to_string(),
      ),
      (
        "https://www.youtube.com/watch?feature=share&v=dQw4w9WgXcQ",
        CandidateSite::YouTube,
        "youtube:dQw4w9WgXcQ".to_string(),
      ),
      (
        "https://soundcloud.com/lone/airglow?si=abc#frag",
        CandidateSite::SoundCloud,
        Site::SoundCloud
          .page_uri("https://soundcloud.com/lone/airglow")
          .unwrap(),
      ),
      (
        "https://lone.bandcamp.com/track/airglow?from=search",
        CandidateSite::Bandcamp,
        Site::Bandcamp
          .page_uri("https://lone.bandcamp.com/track/airglow")
          .unwrap(),
      ),
    ];
    for (input, site, uri) in cases {
      let (got_site, got_uri) = track_link(input).unwrap_or_else(|e| panic!("{input}: {e}"));
      assert_eq!(got_site, site, "{input}");
      assert_eq!(got_uri, uri, "{input}");
    }
  }

  #[test]
  fn links_that_are_not_track_pages_are_refused() {
    let refused = [
      "javascript:alert(1)",
      "http://lone.bandcamp.com/track/airglow",
      "https://example.com/watch?v=dQw4w9WgXcQ",
      "https://music.youtube.com/watch?v=short",
      "https://music.youtube.com/watch?v=dQw4w9WgXc!",
      "https://music.youtube.com/playlist?list=PL123",
      "https://www.youtube.com/watch",
      "https://soundcloud.com/lone/sets/dusk",
      "https://soundcloud.com/lone/sets",
      "https://soundcloud.com/lone",
      "https://soundcloud.com/lone/airglow/extra",
      "https://lone.bandcamp.com/album/dusk",
      "https://bandcamp.com/track/airglow",
      "not a url",
    ];
    for input in refused {
      assert!(track_link(input).is_err(), "accepted {input}");
    }
  }

  #[test]
  fn match_refuses_without_a_waiting_track_and_for_the_wrong_site() {
    let dir = tempfile::tempdir().unwrap();
    let cross = dir.path().join("cross.yml");
    let waiting = dir.path().join("pending_match.json");
    let now = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
    let url = "https://lone.bandcamp.com/track/airglow";
    let none = match_track(&command(&["match", url]), &cross, &waiting, now).unwrap_err();
    assert_eq!(
      none.to_string(),
      "no track is waiting for a match: press f in the Player first"
    );
    pending::save(
      &waiting,
      &PendingMatch {
        artist: "Lone".into(),
        title: "Airglow".into(),
        duration_ms: None,
        uri: None,
        site: "youtube".into(),
        created_at: now,
      },
    )
    .unwrap();
    let wrong = match_track(&command(&["match", url]), &cross, &waiting, now).unwrap_err();
    assert_eq!(
      wrong.to_string(),
      "the waiting track expects a YouTube Music link"
    );
    assert!(waiting.exists(), "a site mismatch keeps the waiting match");
  }

  #[test]
  fn match_refuses_an_expired_waiting_track_and_clears_it() {
    let dir = tempfile::tempdir().unwrap();
    let cross = dir.path().join("cross.yml");
    let waiting = dir.path().join("pending_match.json");
    let made = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
    pending::save(
      &waiting,
      &PendingMatch {
        artist: "Lone".into(),
        title: "Airglow".into(),
        duration_ms: None,
        uri: None,
        site: "youtube".into(),
        created_at: made,
      },
    )
    .unwrap();
    let url = "https://music.youtube.com/watch?v=dQw4w9WgXcQ";
    let late = made + Duration::minutes(31);
    let err = match_track(&command(&["match", url]), &cross, &waiting, late).unwrap_err();
    assert_eq!(
      err.to_string(),
      "the waiting track expired: press f in the Player again"
    );
    assert!(!waiting.exists());
  }

  #[test]
  fn match_sets_the_copy_on_the_waiting_track_in_every_playlist_and_clears_it() {
    let dir = tempfile::tempdir().unwrap();
    let cross = dir.path().join("cross.yml");
    let waiting = dir.path().join("pending_match.json");
    let made = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
    let entry = |artist: &str, title: &str| CrossEntry {
      artist: artist.into(),
      title: title.into(),
      duration_ms: Some(151_000),
      added: String::new(),
      candidates: Default::default(),
      local_path: None,
    };
    store::save(
      &cross,
      &CrossFile {
        playlists: vec![
          CrossPlaylist {
            name: LIST.into(),
            offline: false,
            entries: vec![entry("Lone", "Airglow"), entry("Lone", "Other")],
          },
          CrossPlaylist {
            name: "Late".into(),
            offline: false,
            entries: vec![entry("Lone", "Airglow")],
          },
        ],
        ..Default::default()
      },
    )
    .unwrap();
    pending::save(
      &waiting,
      &PendingMatch {
        artist: "Lone".into(),
        title: "Airglow".into(),
        duration_ms: Some(151_000),
        uri: None,
        site: "youtube".into(),
        created_at: made,
      },
    )
    .unwrap();
    let url = "https://music.youtube.com/watch?v=dQw4w9WgXcQ";
    let text = match_track(
      &command(&[
        "match",
        url,
        "--artist",
        "Lone",
        "--title",
        "Airglow",
        "--duration-ms",
        "151000",
      ]),
      &cross,
      &waiting,
      made,
    )
    .unwrap();
    assert_eq!(text, "matched: Lone — Airglow → YouTube Music copy");
    assert!(!waiting.exists());
    let file = store::load(&cross).unwrap();
    for list in &file.playlists {
      let found = list.entries.iter().find(|e| e.title == "Airglow").unwrap();
      let copy = found.candidates.get(CandidateSite::YouTube).unwrap();
      assert_eq!(copy.uri, "youtube:dQw4w9WgXcQ");
      assert!(copy.verified);
    }
    assert!(file.playlists[0].entries[1]
      .candidates
      .get(CandidateSite::YouTube)
      .is_none());
  }

  #[test]
  fn match_accepts_a_copy_its_site_names_differently() {
    let dir = tempfile::tempdir().unwrap();
    let cross = dir.path().join("cross.yml");
    let waiting = dir.path().join("pending_match.json");
    let made = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
    store::save(
      &cross,
      &CrossFile {
        playlists: vec![CrossPlaylist {
          name: LIST.into(),
          offline: false,
          entries: vec![CrossEntry {
            artist: "Lone".into(),
            title: "Airglow".into(),
            duration_ms: None,
            added: String::new(),
            candidates: Default::default(),
            local_path: None,
          }],
        }],
        ..Default::default()
      },
    )
    .unwrap();
    pending::save(
      &waiting,
      &PendingMatch {
        artist: "Lone".into(),
        title: "Airglow".into(),
        duration_ms: None,
        uri: None,
        site: "youtube".into(),
        created_at: made,
      },
    )
    .unwrap();
    let url = "https://music.youtube.com/watch?v=dQw4w9WgXcQ";
    let text = match_track(
      &command(&[
        "match",
        url,
        "--artist",
        "Lone - Topic",
        "--title",
        "Airglow (Remastered)",
        "--duration-ms",
        "200000",
      ]),
      &cross,
      &waiting,
      made,
    )
    .unwrap();
    assert_eq!(text, "matched: Lone — Airglow → YouTube Music copy");
    assert!(pending::load(&waiting).unwrap().is_none());
  }
}

/// The `--format` argument of the picker commands: TSV is the only format, and the default.
fn format_arg() -> Arg {
  Arg::new("format")
    .long("format")
    .value_name("FORMAT")
    .value_parser(["tsv"])
    .default_value("tsv")
    .help("Output format")
}

/// Runs one `cross` subcommand. `now` and `match --now` first read the track the running player
/// plays, over the control channel; the rest is [`handle_cross_matches`].
pub async fn run_cross(matches: &ArgMatches) -> Result<String> {
  #[cfg(feature = "mcp-server")]
  match matches.subcommand() {
    Some(("now", _)) => {
      let path = store::default_path()?;
      let playing = fetch_now().await?;
      return cross_now(&playing, &path);
    }
    Some(("match", matched)) if matched.get_flag("now") => {
      let path = store::default_path()?;
      let playing = fetch_now().await?;
      let url = matched.get_one::<String>("url").expect("required by clap");
      return match_now(url, &playing, &path);
    }
    _ => {}
  }
  handle_cross_matches(matches)
}

/// The track the running player plays or has paused, from its status over the control channel.
#[cfg(feature = "mcp-server")]
async fn fetch_now() -> Result<NowStatus> {
  let text = crate::infra::mcp::relay::call_tool("get_playback_status", serde_json::json!({}))
    .await
    .map_err(|_| anyhow!("nothing is playing: no running musicatui answers"))?;
  serde_json::from_str(&text)
    .map_err(|_| anyhow!("nothing is playing: no running musicatui answers"))
}

/// Every distinct track of the cross playlists, one picker line each.
fn cross_tracks(path: &Path) -> Result<String> {
  let file = store::load(path)?;
  let lines: Vec<String> = library::library_tracks(&file)
    .iter()
    .map(library::tsv_row)
    .collect();
  Ok(lines.join("\n"))
}

/// The identity of the playing track, from its artist, title and playing copy.
#[cfg(feature = "mcp-server")]
fn playing_identity(playing: &NowStatus) -> String {
  let copies: Vec<&str> = playing.item_uri.as_deref().into_iter().collect();
  library::identity(&playing.artist, &playing.title, &copies)
}

/// The playing track's picker line: its key and playlists when it is in a cross playlist, else
/// the track with an empty key.
#[cfg(feature = "mcp-server")]
fn cross_now(playing: &NowStatus, path: &Path) -> Result<String> {
  if !playing.loaded {
    bail!("nothing is playing");
  }
  let file = store::load(path)?;
  let identity = playing_identity(playing);
  let row = library::library_groups(&file)
    .into_iter()
    .find(|(id, _)| *id == identity)
    .map(|(_, track)| track)
    .unwrap_or_else(|| library::LibraryTrack {
      key: String::new(),
      artist: playing.artist.clone(),
      title: playing.title.clone(),
      duration_ms: (playing.duration_ms > 0).then_some(playing.duration_ms),
      sites: Vec::new(),
      playlists: Vec::new(),
    });
  Ok(library::tsv_row(&row))
}

/// Sets the link as the copy of the library track with `key`, on every entry of that track.
fn match_entry(matches: &ArgMatches, key: &str, path: &Path) -> Result<String> {
  let (site, uri) = track_link(matches.get_one::<String>("url").expect("required by clap"))?;
  let linked = link::link_library_copy(path, key, site, &uri)?;
  Ok(linked_report(&linked))
}

/// The line `cross match` and `match --entry` print for a linked copy.
fn linked_report(linked: &link::Linked) -> String {
  let note = if linked.added_to_inbox {
    " (added to Inbox first)"
  } else {
    ""
  };
  format!(
    "matched: {} — {} → {} copy{note}",
    linked.artist,
    linked.title,
    pending::site_name(linked.site)
  )
}

/// Sets the link as the copy of the playing track. A track in no cross playlist is first added to
/// the Inbox with the copy it plays.
#[cfg(feature = "mcp-server")]
fn match_now(url: &str, playing: &NowStatus, path: &Path) -> Result<String> {
  if !playing.loaded {
    bail!("nothing is playing");
  }
  let (site, uri) = track_link(url)?;
  let track = link::PlayingTrack {
    artist: playing.artist.clone(),
    title: playing.title.clone(),
    duration_ms: (playing.duration_ms > 0).then_some(playing.duration_ms),
    copy_uri: playing.item_uri.clone(),
  };
  let linked = link::link_playing_copy(path, &track, site, &uri)?;
  Ok(linked_report(&linked))
}

#[cfg(test)]
mod picker_tests {
  use super::*;
  use crate::core::cross_playlists::{Candidate, CrossEntry, CrossPlaylist};

  fn entry(artist: &str, title: &str, copy: Option<(CandidateSite, &str)>) -> CrossEntry {
    let mut candidates = crate::core::cross_playlists::Candidates::default();
    if let Some((site, uri)) = copy {
      candidates.set(
        site,
        Candidate {
          uri: uri.to_string(),
          verified: true,
          streamable: None,
          evidence: None,
        },
      );
    }
    CrossEntry {
      artist: artist.to_string(),
      title: title.to_string(),
      duration_ms: Some(65_004),
      added: "2026-01-01T00:00:00Z".to_string(),
      candidates,
      local_path: None,
    }
  }

  /// A cross file with one track in Inbox (a YouTube copy) and a second one in Liked, saved to a
  /// temporary path that stays alive with the returned directory.
  fn saved_file() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    let file = CrossFile {
      version: 1,
      playlists: vec![
        CrossPlaylist {
          name: "Inbox".into(),
          offline: false,
          entries: vec![entry(
            "Lone",
            "Air\tglow\nLive",
            Some((CandidateSite::YouTube, "youtube:abcdefghijk")),
          )],
        },
        CrossPlaylist {
          name: "Liked".into(),
          offline: false,
          entries: vec![entry("Boards", "Olson", None)],
        },
      ],
    };
    store::save(&path, &file).unwrap();
    (dir, path)
  }

  fn matches(args: &[&str]) -> ArgMatches {
    cross_subcommand().try_get_matches_from(args).unwrap()
  }

  fn match_args(matched: &ArgMatches) -> &ArgMatches {
    matched
      .subcommand_matches("match")
      .expect("a match subcommand")
  }

  #[test]
  fn tracks_lists_each_track_in_six_escaped_fields() {
    let (_dir, path) = saved_file();
    let text = cross_tracks(&path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    for line in &lines {
      assert_eq!(line.split('\t').count(), 6, "{line}");
    }
    assert!(lines[0].contains("Air\\tglow\\nLive"), "{text}");
    assert!(lines[0].ends_with("\t1:05\tYT\tInbox"), "{text}");
    assert!(lines[1].ends_with("\t1:05\t\tLiked"), "{text}");
  }

  #[test]
  fn a_key_from_the_listing_matches_its_track() {
    let (_dir, path) = saved_file();
    let key = cross_tracks(&path)
      .unwrap()
      .lines()
      .nth(1)
      .unwrap()
      .split('\t')
      .next()
      .unwrap()
      .to_string();
    let matched = matches(&[
      "cross",
      "match",
      "https://music.youtube.com/watch?v=zzzzzzzzzzz",
      "--entry",
      &key,
    ]);
    let text = match_entry(match_args(&matched), &key, &path).unwrap();
    assert!(text.starts_with("matched: Boards — Olson"), "{text}");
    let file = store::load(&path).unwrap();
    let copies = file.playlists[1].entries[0].candidates.youtube.clone();
    assert_eq!(copies.unwrap().uri, "youtube:zzzzzzzzzzz");
  }

  #[test]
  fn an_unknown_entry_key_is_an_error_and_changes_nothing() {
    let (_dir, path) = saved_file();
    let before = std::fs::read_to_string(&path).unwrap();
    let matched = matches(&[
      "cross",
      "match",
      "https://music.youtube.com/watch?v=zzzzzzzzzzz",
      "--entry",
      "0000000000000000",
    ]);
    let error = match_entry(match_args(&matched), "0000000000000000", &path).unwrap_err();
    assert_eq!(
      error.to_string(),
      "no library track with key 0000000000000000"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
  }

  #[test]
  fn now_with_nothing_playing_is_an_error() {
    let (_dir, path) = saved_file();
    let error = cross_now(&NowStatus::default(), &path).unwrap_err();
    assert_eq!(error.to_string(), "nothing is playing");
    let error = match_now(
      "https://music.youtube.com/watch?v=zzzzzzzzzzz",
      &NowStatus::default(),
      &path,
    )
    .unwrap_err();
    assert_eq!(error.to_string(), "nothing is playing");
  }

  #[test]
  fn now_of_a_track_in_no_playlist_has_an_empty_key() {
    let (_dir, path) = saved_file();
    let playing = NowStatus {
      loaded: true,
      artist: "Nobody".into(),
      title: "Unlisted".into(),
      duration_ms: 120_000,
      item_uri: Some("youtube:qqqqqqqqqqq".into()),
      ..NowStatus::default()
    };
    let line = cross_now(&playing, &path).unwrap();
    assert!(line.starts_with("\tNobody\tUnlisted\t2:00\t\t"), "{line}");
  }

  #[test]
  fn now_matches_a_track_in_a_playlist_by_its_identity() {
    let (_dir, path) = saved_file();
    let playing = NowStatus {
      loaded: true,
      artist: "boards".into(),
      title: "Olson".into(),
      duration_ms: 0,
      item_uri: None,
      ..NowStatus::default()
    };
    let line = cross_now(&playing, &path).unwrap();
    assert!(!line.starts_with('\t'), "{line}");
    assert!(line.ends_with("\tLiked"), "{line}");
  }

  #[test]
  fn match_now_adds_an_unlisted_track_to_the_inbox_with_its_copy_first() {
    let (_dir, path) = saved_file();
    let playing = NowStatus {
      loaded: true,
      artist: "Nobody".into(),
      title: "Unlisted".into(),
      duration_ms: 120_000,
      item_uri: Some("youtube:qqqqqqqqqqq".into()),
      ..NowStatus::default()
    };
    let text = match_now(
      "https://music.youtube.com/watch?v=zzzzzzzzzzz",
      &playing,
      &path,
    )
    .unwrap();
    assert!(text.ends_with("(added to Inbox first)"), "{text}");
    let file = store::load(&path).unwrap();
    let inbox = file.playlists.iter().find(|l| l.name == "Inbox").unwrap();
    let added = inbox
      .entries
      .iter()
      .find(|e| e.title == "Unlisted")
      .unwrap();
    assert_eq!(
      added.candidates.youtube.as_ref().unwrap().uri,
      "youtube:zzzzzzzzzzz"
    );
  }

  #[test]
  fn the_entry_and_now_options_exclude_each_other() {
    assert!(cross_subcommand()
      .try_get_matches_from([
        "cross",
        "match",
        "https://music.youtube.com/watch?v=abcdefghijk",
        "--entry",
        "k",
        "--now",
      ])
      .is_err());
  }
}
