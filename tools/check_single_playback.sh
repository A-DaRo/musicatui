#!/usr/bin/env bash
# Live check: how many of this user's mpv processes started by musicatui are playing right now.
#
# Usage: check_single_playback.sh [musicatui-pid]
#
# Counts the mpv processes owned by the current user whose command line carries musicatui's
# socket marker (--input-ipc-server=<runtime dir>/musicatui/mpv-<pid>-<n>.sock). With a pid, only
# the mpv processes that instance started are counted. Each socket is asked for its `pause` and
# `idle-active` properties; a process that is not paused and has a file loaded is playing.
#
# Exit status: 0 when at most one is playing, 1 when more than one is, 2 when the check cannot run.
# Needs socat on PATH. Plays nothing and changes no playback state.
set -euo pipefail

if ! command -v socat >/dev/null 2>&1; then
  echo "check_single_playback: needs socat on PATH" >&2
  exit 2
fi

owner_pid="${1:-}"
if [[ -n "$owner_pid" && ! "$owner_pid" =~ ^[0-9]+$ ]]; then
  echo "usage: $0 [musicatui-pid]" >&2
  exit 2
fi

# The same folder the app uses for its sockets: $XDG_RUNTIME_DIR/musicatui, else the temp dir.
runtime_base="${XDG_RUNTIME_DIR:-${TMPDIR:-/tmp}}"
socket_dir="$runtime_base/musicatui"
marker="--input-ipc-server=$socket_dir/mpv-"
me="$(id -u)"

# Prints the value of an mpv property read over the socket, or nothing when it does not answer.
read_property() {
  local socket="$1" name="$2"
  printf '{"command":["get_property","%s"]}\n' "$name" \
    | timeout 2 socat -t1 - "UNIX-CONNECT:$socket" 2>/dev/null \
    | grep -o '"data":\(true\|false\)' \
    | head -n 1 \
    | sed 's/"data"://' || true
}

app_mpv=0
playing=0
for proc in /proc/[0-9]*; do
  pid="${proc#/proc/}"
  [[ "$(stat -c %u "$proc" 2>/dev/null || true)" == "$me" ]] || continue
  [[ -r "$proc/cmdline" ]] || continue
  mapfile -d '' -t argv < "$proc/cmdline" 2>/dev/null || continue
  [[ "${#argv[@]}" -gt 0 && "${argv[0]##*/}" == "mpv" ]] || continue

  socket=""
  for arg in "${argv[@]}"; do
    if [[ "$arg" == "$marker"* ]]; then
      rest="${arg#"$marker"}"
      owner="${rest%%-*}"
      if [[ -z "$owner_pid" || "$owner" == "$owner_pid" ]]; then
        socket="${arg#--input-ipc-server=}"
      fi
      break
    fi
  done
  [[ -n "$socket" ]] || continue

  app_mpv=$((app_mpv + 1))
  pause="$(read_property "$socket" pause)"
  idle="$(read_property "$socket" idle-active)"
  state="unknown"
  if [[ -n "$pause" && -n "$idle" ]]; then
    if [[ "$pause" == "false" && "$idle" == "false" ]]; then
      state="playing"
      playing=$((playing + 1))
    else
      state="silent"
    fi
  fi
  echo "mpv pid $pid: $state ($socket)"
done

echo "app mpv processes: $app_mpv, playing: $playing"
if [[ "$playing" -gt 1 ]]; then
  echo "FAIL: more than one audible player" >&2
  exit 1
fi
exit 0
