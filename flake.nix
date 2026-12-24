{
  description = "Terminal music player for YouTube Music, SoundCloud and Bandcamp";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      lib = nixpkgs.lib;
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = f: lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});

      # Name, version and main binary come from Cargo.toml, so renaming the
      # crate or its binary needs no change here. The first [[bin]] target is
      # the one the package runs; without any, cargo names the binary after
      # the package.
      manifest = builtins.fromTOML (builtins.readFile ./Cargo.toml);
      pname = manifest.package.name;
      version = manifest.package.version;
      mainProgram = (builtins.head (manifest.bin or [ { } ])).name or pname;

      # The unwrapped package builds with the crate's default features. The test
      # suite runs in `checks.tests`, so a host rebuild compiles the crate once.
      unwrappedFor =
        pkgs:
        pkgs.rustPlatform.buildRustPackage {
          inherit pname version;
          src = self;
          cargoLock.lockFile = ./Cargo.lock;

          nativeBuildInputs = [
            pkgs.pkg-config
            # pipewire-sys generates its bindings with bindgen at build time;
            # the hook points it at libclang and the C headers of this stdenv.
            pkgs.rustPlatform.bindgenHook
          ];

          buildInputs = [
            # Linked through native-tls by the Spotify login stack, which the
            # default features still include.
            pkgs.openssl
            # Audio output: cpal and the rodio-based players use ALSA on Linux.
            pkgs.alsa-lib
            # MPRIS media keys talk to the session bus.
            pkgs.dbus
            # Visualizer capture (audio-viz).
            pkgs.pipewire
            # rustls uses aws-lc-rs; its build script links the packaged aws-lc
            # instead of compiling the vendored copy, which fails in the sandbox.
            pkgs.aws-lc
          ];

          doCheck = false;

          meta = {
            description = "Terminal music player for YouTube Music, SoundCloud and Bandcamp";
            homepage = "https://github.com/A-DaRo/musicatui";
            license = lib.licenses.mit;
            inherit mainProgram;
          };
        };

      # The wrapper puts the runtime helpers on PATH at the end, so a newer
      # yt-dlp that the user already has still takes precedence.
      wrappedFor =
        pkgs: unwrapped:
        pkgs.symlinkJoin {
          name = "${pname}-${version}";
          paths = [ unwrapped ];
          nativeBuildInputs = [ pkgs.makeWrapper ];
          postBuild = ''
            wrapProgram $out/bin/${mainProgram} \
              --suffix PATH : ${
                lib.makeBinPath [
                  pkgs.mpv
                  pkgs.yt-dlp
                  pkgs.wireplumber
                  pkgs.pipewire
                  pkgs.ffmpeg-headless
                ]
              }
            mkdir -p $out/share/applications
            cat > $out/share/applications/${mainProgram}.desktop <<EOF
            [Desktop Entry]
            Type=Application
            Name=${mainProgram}
            Comment=Terminal music player for YouTube Music, SoundCloud and Bandcamp
            Exec=$out/bin/${mainProgram} open-url %u
            Terminal=false
            NoDisplay=true
            MimeType=x-scheme-handler/music-queue;
            EOF
          '';
          passthru = { inherit unwrapped; };
          meta = unwrapped.meta;
        };
    in
    {
      packages = forAllSystems (
        pkgs:
        let
          unwrapped = unwrappedFor pkgs;
        in
        {
          inherit unwrapped;
          default = wrappedFor pkgs unwrapped;
        }
      );

      apps = forAllSystems (
        pkgs:
        let
          system = pkgs.stdenv.hostPlatform.system;
        in
        {
          default = {
            type = "app";
            program = "${self.packages.${system}.default}/bin/${mainProgram}";
            meta.description = "Terminal music player";
          };
        }
      );

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          inputsFrom = [ (unwrappedFor pkgs) ];
          packages = [
            pkgs.rustc
            pkgs.cargo
            pkgs.clippy
            pkgs.rustfmt
            pkgs.rust-analyzer
            pkgs.mpv
            pkgs.yt-dlp
          ];
        };
      });

      checks = forAllSystems (pkgs: {
        # The tests build HTTP clients, which load the CA store.
        tests = (unwrappedFor pkgs).overrideAttrs (_: {
          pname = "${pname}-tests";
          doCheck = true;
          nativeCheckInputs = [ pkgs.cacert ];
        });
      });

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
