# Installation

musicatui runs on Linux (`x86_64-linux` and `aarch64-linux` via the Nix flake, or anywhere Rust,
`mpv` and `yt-dlp` are available via Cargo). It streams audio through [mpv](https://mpv.io) and
finds streams with [yt-dlp](https://github.com/yt-dlp/yt-dlp).

## Nix

Try or install directly from the flake:

```sh
nix run github:A-DaRo/musicatui
nix profile install github:A-DaRo/musicatui
```

`packages.default` wraps the binary with `mpv`, `yt-dlp` and `wpctl` (`wireplumber`) appended as a
`PATH` suffix, so a newer `yt-dlp` of your own takes precedence. `packages.unwrapped` is the bare
binary without the wrapper.

### NixOS

Add the flake input and install the package:

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    musicatui.url = "github:A-DaRo/musicatui";
  };

  outputs = { nixpkgs, musicatui, ... }: {
    nixosConfigurations.my-host = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        ({ pkgs, ... }: {
          environment.systemPackages = [
            musicatui.packages.${pkgs.stdenv.hostPlatform.system}.default
          ];

          services.pipewire = {
            enable = true;
            alsa.enable = true;
          };
        })
      ];
    };
  };
}
```

### Home Manager

```nix
{
  home.packages = [
    inputs.musicatui.packages.${pkgs.stdenv.hostPlatform.system}.default
  ];
}
```

The flake has a single `nixpkgs` input and targets `x86_64-linux` and `aarch64-linux`.

## Cargo

Requires Rust 1.95 or newer, plus `mpv` and `yt-dlp` on your `PATH`.

Install build dependencies for the default features:

- **Debian/Ubuntu:** `libssl-dev libasound2-dev libdbus-1-dev libpipewire-0.3-dev libspa-0.2-dev pkg-config`
- **Arch Linux:** `openssl alsa-lib dbus pipewire pkg-config`
- **Fedora:** `openssl-devel alsa-lib-devel dbus-devel pipewire-devel pkg-config`

On Linux you also need `libclang` / `clang` (used by `bindgen` for PipeWire bindings).

Then install from git:

```sh
cargo install --git https://github.com/A-DaRo/musicatui --locked
```

### Feature flags

The default build enables:

`tui`, `youtube`, `mcp-server`, `scripting`, `mpris`, `discord-rpc`, `audio-viz`,
`audio-viz-cpal`, `cover-art`.

| Feature | Purpose |
| --- | --- |
| `tui` | Terminal UI |
| `youtube` | YouTube Music, SoundCloud and Bandcamp playback through `yt-dlp` (pulls audio decode and queue features) |
| `mcp-server` | `musicatui mcp`, `musicatui status`, `cross play`/`now`/`match --now`, and the loopback MCP socket |
| `scripting` | Lua 5.4 plugin engine and `musicatui plugin` |
| `mpris` | MPRIS D-Bus media controls (Linux) |
| `discord-rpc` | Discord Rich Presence |
| `audio-viz` | PipeWire audio capture for the visualizer (Linux) |
| `audio-viz-cpal` | cpal audio capture backend for the visualizer |
| `cover-art` | Terminal cover art rendering (pulls `tui` and `art-decode`) |

To build the slim UI-only binary without playback or services:

```sh
cargo install --git https://github.com/A-DaRo/musicatui --locked --no-default-features --features tui
```

## Building from source

```sh
git clone https://github.com/A-DaRo/musicatui.git
cd musicatui
cargo build --release --locked
```

With Nix, `nix develop` opens a shell containing the Rust toolchain, `mpv`, `yt-dlp` and every
native build dependency:

```sh
nix develop
nix build
nix flake check
```

## Runtime notes

- **Updating `yt-dlp`:** YouTube playback depends on `yt-dlp`. If YouTube changes break playback,
  update `yt-dlp` with your package manager or `yt-dlp -U`. A newer `yt-dlp` on your `PATH` wins
  over the Nix wrapper's bundled copy.
- **Sign-in:** Optional per site. See [Sign-in](sign-in.md).
- **Audio backend:** Playback uses `mpv` by default. Set `MUSICATUI_AUDIO_BACKEND=builtin` to use
  the built-in rodio backend instead.
- **Background playback:** Plain `musicatui` attaches to a background server (`musicatui.service`
  on systemd, or a detached process otherwise). Run `musicatui --foreground` to keep playback tied
  to one terminal.
