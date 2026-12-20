### Alternative sources (Local / Subsonic / Radio / YouTube / Qobuz)

- All three platforms play decoded sources. macOS was gated off in
  `LocalPlayer` until rodio 0.22 / cpal 0.17 were measured on CoreAudio; the
  SIGSEGVs behind that gate (#9/#20) were librespot's own rodio-backend, which
  is why librespot still uses portaudio-backend there and this player does not.
- Losing the output device has **two** shapes and only one is an error. cpal
  reports the device being *removed* (`DeviceNotAvailable`); it cannot report the
  common case - the OS moving its **default output** elsewhere (headphones out,
  AirPods in the case), which leaves the stream bound to a device nobody hears.
  So `LocalPlayer` both raises a `lost` flag from its own cpal error callback
  *and* remembers the device name it opened, comparing it against the current
  default in `device_lost()`. It then *refuses* `play_file`/`play_prepared`/
  `stop`/`seek`: those wait on rodio's audio callback with no timeout, and they
  run on the serial pump, so blocking one wedges the whole app rather than just
  falling silent. Every such wait also goes through `bounded()`, which re-asks
  the device every 3s rather than timing out blind - a dead device and a source
  stalled on the network are indistinguishable from the caller's side, and
  Qobuz's stream stall alone is 60s.
  The driver's tick polls `device_lost()` (one device read a second), calls
  `LocalPlayer::recover_device()` to rebuild on the new default device (a
  spaced, bounded retry - a Bluetooth output takes seconds to come back), and
  restages the track: it sets the session's `resume_at` (the seek, and paused
  only when `device_removed()` says cpal saw a *removal* or the session was
  already paused - a default that merely moved means the user plugged
  something in and keeps playing) and dispatches `ReplayCurrentTrack`. The
  path that stages the track applies `resume_at` itself
  (`infra::queue::restage`), so no `Seek` or `PausePlayback` is ever queued
  blind behind work that ends in `play()`. That recovery must stay *before*
  every advance block: a dead sink never drains, so `is_finished()` is false
  and would otherwise read as a still-playing track. The queue slot has no
  replay event: a removal clears `queue_slot_desired_playing`, which the
  paths that stage the next item and the suspended context's resume read,
  and a device given up on hands the slot to `FinishNativeQueue` (the same
  teardown a drained queue runs) rather than dropping `queue_now`. Every
  `LocalPlayer` wait runs off the `App` lock (`stop_detached`,
  `stop_detached_holding`, `spawn_blocking`): the runner takes that lock on
  every frame.

### One audible player per process (mpv)

- The decoded engine is mpv over JSON IPC (`mpv.rs`, used by `LocalPlayer` when mpv is on
  `PATH`). One `Mpv` process serves one `LocalPlayer`.
- **Forking.** mpv is forked from one dedicated thread (`mpv-spawner`, `run_on_spawner`), never
  from a tokio or blocking-pool thread. `PR_SET_PDEATHSIG` fires when the forking *thread* exits,
  so the spawner must outlive every child; it only ends with the process.
- **Stale processes.** At UI launch, under the instance lock, `reap_stale_players()` ends mpv
  processes whose socket marker (`--input-ipc-server=<runtime>/musicatui/mpv-<pid>-<n>.sock`)
  names a musicatui pid that no longer exists. Other mpv processes are never touched.
- **One audible player.** A sample (`infra/youtube/sample.rs`) is a `LocalPlayer` made with
  `new_sample`, registered with `LocalPlayer::register_sample`. Any `resume()` of a non-sample
  player first silences the registered sample (stop on a detached thread, marked `yielded`); a
  second sample silences the first. A yielded sample never resumes, and finishing it does not
  resume the main playback it was paused for. Starting another source stops the players of the
  sources it replaces (`take_decoded_sessions_except`), so one main player plays at a time.
- **Lock holder only.** `LocalPlayer::new` refuses while another musicatui process holds the
  instance lock (`runtime/instance.rs::player_refusal`): a CLI subcommand that would start a
  decoded source gets that message instead of a second mpv. The MCP server relays to the running
  UI and never opens a player.
- **Loads.** `stage_file_at` checks the stage and sends `loadfile … replace` under the stage lock
  (`load_for_stage`), so a superseded stage cannot load after a newer one.
- **Live check.** `tools/check_single_playback.sh [musicatui-pid]` lists this user's mpv processes
  carrying the socket marker, asks each socket for `pause` and `idle-active`, and exits 1 when
  more than one is playing (exit 2 when `socat` is missing). It only reads properties.
