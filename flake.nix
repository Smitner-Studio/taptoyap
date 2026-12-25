{
  description = "Tap to Yap: tap your earbud and yap; your words land in any app";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    # Builds the dependencies as their own derivation, keyed by Cargo.lock, so an app change
    # rebuilds only the app (GPUI and transcribe.cpp stay in the store).
    crane.url = "github:ipetkov/crane";
    # The RustSec advisory database, pinned like any input so `task lint` audits Cargo.lock
    # offline and the same way on every machine. A release bumps it:
    # `nix flake update advisory-db`.
    advisory-db = {
      url = "github:rustsec/advisory-db";
      flake = false;
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
      crane,
      advisory-db,
    }:
    let
      # Linux first (Wayland only). macOS has a dev shell and no package yet.
      linux = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forSystems =
        systems: f:
        nixpkgs.lib.genAttrs systems (
          system:
          f (
            import nixpkgs {
              inherit system;
              overlays = [ rust-overlay.overlays.default ];
            }
          )
        );
      forLinux = forSystems linux;
      forDev = forSystems (linux ++ [ "aarch64-darwin" ]);
      # The one toolchain pin: rust-toolchain.toml.
      toolchainFor = pkgs: pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
      # What the transcribe.cpp build needs (its -sys crate runs cmake): the Vulkan loader and
      # headers, and glslc for the shaders. The CPU is pinned to x86-64-v3 so a build on one
      # machine runs on another (the default is the build host's own, `-march=native`).
      nativeDeps = pkgs: [
        pkgs.cmake
        pkgs.pkg-config
        pkgs.shaderc
      ];
      nativeLibs = pkgs: [
        pkgs.spirv-headers
        pkgs.vulkan-headers
        pkgs.vulkan-loader
      ];
      nativeEnv.TRANSCRIBE_CMAKE_ARGS = "-DGGML_NATIVE=OFF -DGGML_AVX2=ON -DGGML_FMA=ON -DGGML_F16C=ON -DGGML_BMI2=ON";
      # transcribe.cpp's crate, by the checksum it has in Cargo.lock, with the patches of ears/transcribe-cpp,
      # so that Cohere is told the listed words. Cargo takes it in the crate's place ("paths"), and Cargo.lock stays as it is.
      speechFor =
        pkgs:
        pkgs.applyPatches {
          name = "transcribe-cpp-sys-0.6.0";
          src = pkgs.fetchurl {
            name = "transcribe-cpp-sys-0.6.0.tar.gz";
            url = "https://static.crates.io/crates/transcribe-cpp-sys/transcribe-cpp-sys-0.6.0.crate";
            sha256 = "7f20aca77f01e07a7080ee850286b03518e65514b7478348287d2c7a7c69473e";
          };
          patches = [
            ./ears/transcribe-cpp/1-cohere-bonus.patch
            ./ears/transcribe-cpp/2-cohere-second-look.patch
            ./ears/transcribe-cpp/4-cohere-relatives.patch
          ];
        };
      # The UI's native pieces (GPUI on Wayland): `build` to compile against, `runtime` to find
      # at run time (GPUI loads Wayland, xkbcommon and Vulkan with dlopen).
      uiNative = pkgs: {
        build = [
          pkgs.fontconfig
          pkgs.freetype
          pkgs.libxkbcommon
          pkgs.wayland
        ];
        runtime = [
          pkgs.fontconfig
          pkgs.libxkbcommon
          pkgs.vulkan-loader
          pkgs.wayland
        ];
      };
    in
    {
      packages = forLinux (
        pkgs:
        let
          craneLib = (crane.mkLib pkgs).overrideToolchain toolchainFor;
          cargoToml = builtins.fromTOML (builtins.readFile ./Cargo.toml);
          models = import ./nix/models.nix { inherit pkgs; };
          ui = uiNative pkgs;
          runtimeTools = [
            pkgs.wl-clipboard
            pkgs.pipewire
          ];
          # What the dependency build and the app build share. The dependencies see only
          # the Cargo.toml files and Cargo.lock (crane stubs the sources), so they rebuild when those change.
          common = {
            pname = "taptoyap";
            version = cargoToml.package.version;
            # Only what cargo reads (the README too: `taptoyap words` prints its Teach section),
            # so a script or other doc change is not a rebuild.
            src = pkgs.lib.fileset.toSource {
              root = ./.;
              fileset = pkgs.lib.fileset.unions [
                ./Cargo.toml
                ./Cargo.lock
                ./README.md
                ./ears
                ./src
                ./tests
              ];
            };
            strictDeps = true;
            cargoExtraArgs = "--locked --config 'paths=[\"${speechFor pkgs}\"]'";
            # The tests run in `task test`; building the package does not run them again.
            doCheck = false;
            nativeBuildInputs = nativeDeps pkgs;
            buildInputs = nativeLibs pkgs ++ ui.build;
            inherit (nativeEnv) TRANSCRIBE_CMAKE_ARGS;
            # At most 6 rustc at once (about 4 GiB at peak), however many cores the builder
            # offers: the biggest crates need over 1.5 GiB each, so 32 jobs can reach 50 GiB.
            # 0 means "all cores" to Nix, so it is capped too.
            preBuild = ''
              if [ "''${NIX_BUILD_CORES:-0}" -eq 0 ] || [ "$NIX_BUILD_CORES" -gt 6 ]; then
                export NIX_BUILD_CORES=6
              fi
              export CARGO_BUILD_JOBS=$NIX_BUILD_CORES
            '';
          };
          # GPUI, transcribe.cpp and the rest, built once per Cargo.lock and kept in the store. The
          # app's own version is not theirs: they see Cargo.toml and Cargo.lock with it held at
          # 0.0.0, rewritten at evaluation so a release bump yields the same derivation. The
          # source keeps the name "source" (the app's own), or rustc's remapped paths would
          # differ and cargo would rebuild the dependencies inside the app build.
          depsSrc =
            let
              v = cargoToml.package.version;
              held =
                file: from: to:
                pkgs.writeText (baseNameOf file) (builtins.replaceStrings [ from ] [ to ] (builtins.readFile file));
              toml = held ./Cargo.toml "\nversion = \"${v}\"\n" "\nversion = \"0.0.0\"\n";
              lock =
                held ./Cargo.lock "name = \"taptoyap\"\nversion = \"${v}\"\n"
                  "name = \"taptoyap\"\nversion = \"0.0.0\"\n";
            in
            pkgs.runCommand "source" { } ''
              mkdir -p $out/src $out/ears/src
              cp ${toml} $out/Cargo.toml
              cp ${lock} $out/Cargo.lock
              cp ${./ears/Cargo.toml} $out/ears/Cargo.toml
              touch $out/src/main.rs $out/src/lib.rs $out/ears/src/lib.rs
            '';
          cargoArtifacts = craneLib.buildDepsOnly (
            common
            // {
              version = "0.0.0";
              dummySrc = craneLib.mkDummySrc { src = depsSrc; };
            }
          );
        in
        {
          default = craneLib.buildPackage (
            common
            // {
              inherit cargoArtifacts;
              # What `taptoyap --version` says behind the version. Every commit is a build of its own
              # for that; the dependencies are not.
              TAPTOYAP_COMMIT = self.shortRev or self.dirtyShortRev or "";
              nativeBuildInputs = common.nativeBuildInputs ++ [ pkgs.makeWrapper ];
              # The typing and click commands the binary runs (src/typing/desk.rs, src/ui/sounds.rs),
              # the microphone (`pw-cat`), where the models are (TAPTOYAP_MODEL_DIR), and the
              # libraries GPUI opens at run time.
              postInstall = ''
                install -Dm644 ${./share/applications/taptoyap.desktop} $out/share/applications/taptoyap.desktop
                install -Dm644 ${./share/icons/hicolor/512x512/apps/taptoyap.png} $out/share/icons/hicolor/512x512/apps/taptoyap.png
                wrapProgram $out/bin/taptoyap \
                  --set-default TAPTOYAP_MODEL_DIR ${models.dir} \
                  --prefix PATH : ${pkgs.lib.makeBinPath runtimeTools} \
                  --prefix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath ui.runtime}
                # The patched library and no other: a word its second look leaves in the program.
                grep -q respell $out/bin/.taptoyap-wrapped
              '';
              meta = {
                description = cargoToml.package.description;
                license = pkgs.lib.licenses.asl20;
                mainProgram = "taptoyap";
                platforms = pkgs.lib.platforms.linux;
              };
            }
          );
        }
      );

      # On macOS the frameworks come with the compiler and the shaders are compiled at run time, so
      # the shell needs cmake and no Xcode.
      devShells = forDev (
        pkgs:
        let
          ui = uiNative pkgs;
          inherit (pkgs.stdenv.hostPlatform) isLinux;
          inherit (pkgs.lib) optionalAttrs optionals;
          # 11 s of a speech of 1961, in the public domain.
          clip = pkgs.fetchurl {
            url = "https://raw.githubusercontent.com/ggml-org/whisper.cpp/2eeeba56e9edd762b4b38467bab96c2517163158/samples/jfk.wav";
            sha256 = "59dfb9a4acb36fe2a2affc14bacbee2920ff435cb13cc314a08c13f66ba7860e";
          };
        in
        {
          default = pkgs.mkShell {
            packages = [
              (toolchainFor pkgs)
              pkgs.cargo-audit
              pkgs.cargo-deny
              pkgs.desktop-file-utils
              pkgs.go-task
              pkgs.jq
              pkgs.nixfmt
              pkgs.shellcheck
            ]
            ++ optionals isLinux [
              pkgs.wl-clipboard
              pkgs.pipewire
            ]
            ++ (if isLinux then nativeDeps pkgs else [ pkgs.cmake ]);
            buildInputs = optionals isLinux (nativeLibs pkgs ++ ui.build);
            TRANSCRIBE_CMAKE_ARGS = if isLinux then nativeEnv.TRANSCRIBE_CMAKE_ARGS else null;
            # What `task lint` audits Cargo.lock against, and the day the pin was taken.
            ADVISORY_DB = "${advisory-db}";
            ADVISORY_DB_DATE =
              let
                d = advisory-db.lastModifiedDate;
              in
              "${builtins.substring 0 4 d}-${builtins.substring 4 2 d}-${builtins.substring 6 2 d}";
            # `cargo run` here finds every model but Parakeet's, and the libraries GPUI opens at run
            # time; `task try` runs the packaged build, which carries them all.
            TAPTOYAP_MODEL_DIR = (import ./nix/models.nix { inherit pkgs; }).devDir;
            LD_LIBRARY_PATH = if isLinux then pkgs.lib.makeLibraryPath ui.runtime else null;
            # What .cargo/config.toml names. The path of the store, not of a home folder, is what the program then holds.
            shellHook = ''
              mkdir -p target && ln -sfn ${speechFor pkgs} target/speech
            '';
          };
          # What `task ears-android` builds with, but for Google's NDK, which it fetches itself.
          android = pkgs.mkShell {
            packages = [
              ((toolchainFor pkgs).override { targets = [ "aarch64-linux-android" ]; })
              pkgs.cmake
              pkgs.curl
              pkgs.jq
              pkgs.unzip
            ];
          };
        }
        // optionalAttrs isLinux {
          # What `task ears-arm` builds for arm64 with, qemu to run it, the phone's model and a recording.
          arm = pkgs.mkShell {
            packages = [
              ((toolchainFor pkgs).override { targets = [ "aarch64-unknown-linux-gnu" ]; })
              pkgs.cmake
              pkgs.qemu-user
            ];
            ARM_CC = "${pkgs.pkgsCross.aarch64-multiplatform.stdenv.cc}/bin/aarch64-unknown-linux-gnu-";
            EARS_MODEL = (import ./nix/models.nix { inherit pkgs; }).cohere;
            EARS_CLIP = clip;
          };
          # What `task mac-check` compiles for a Mac with. Two things that only a Mac makes are handed to it: the speech
          # library's C++, as if it were built, and the file GPUI's build puts its shaders in, empty.
          mac = pkgs.mkShell {
            packages = [ ((toolchainFor pkgs).override { targets = [ "aarch64-apple-darwin" ]; }) ];
            TRANSCRIBE_DIR = pkgs.writeTextDir "lib/transcribe-link.json" "{}";
            RUSTC_WRAPPER = pkgs.writeShellScript "rustc-wrapper" ''
              if [ "$CARGO_PKG_NAME" = gpui_platform_apple ] && [ -n "$OUT_DIR" ]; then
                : > "$OUT_DIR/stitched_shaders.metal"
              fi
              exec "$@"
            '';
          };
          # What `task check` uses the app with (nix/check/check.py): a desk without a screen, a text
          # field, a terminal, OCR for the pop-up, a software Vulkan driver and a recording. A shell of its own,
          # so the other tasks do not fetch it.
          check = pkgs.mkShellNoCC {
            packages = [
              pkgs.dbus
              pkgs.foot
              pkgs.grim
              pkgs.pipewire
              pkgs.python3
              pkgs.strace
              pkgs.sway-unwrapped
              (pkgs.tesseract4.override { enableLanguages = [ "eng" ]; })
              pkgs.vulkan-tools
              pkgs.wireplumber
              pkgs.wl-clipboard
              (pkgs.runCommandCC "check-field"
                {
                  nativeBuildInputs = [ pkgs.pkg-config ];
                  buildInputs = [ pkgs.gtk4 ];
                }
                ''
                  mkdir -p $out/bin
                  $CC -Wall -o $out/bin/check-field ${./nix/check/field.c} $(pkg-config --cflags --libs gtk4)
                ''
              )
            ];
            CHECK_CLIP = clip;
            CHECK_FONTS = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
            CHECK_BUS = "${pkgs.dbus}/share/dbus-1/session.conf";
            CHECK_VULKAN = "${pkgs.mesa}/share/vulkan/icd.d";
          };
          # What `task check-hyprland` needs beside that (nix/check/hyprland.py).
          hyprland = self.devShells.${pkgs.stdenv.hostPlatform.system}.check.overrideAttrs (check: {
            nativeBuildInputs = check.nativeBuildInputs ++ [
              pkgs.firefox-unwrapped
              pkgs.ghostty
              pkgs.hyprland
              pkgs.xwayland
            ];
            CHECK_BINDS = import ./nix/check/binds.nix {
              inherit pkgs;
              module = self.homeManagerModules.default;
            };
            CHECK_MESA = pkgs.mesa;
            CHECK_NODRM = pkgs.runCommandCC "nodrm.so" { } ''
              $CC -Wall -Wextra -Werror -O1 -shared -fPIC -o $out ${./nix/check/nodrm.c}
            '';
          });
        }
      );

      nixosModules.default = import ./nix/nixos-module.nix self;
      homeManagerModules.default = import ./nix/hm-module.nix self;

      formatter = forDev (pkgs: pkgs.nixfmt);
    };
}
