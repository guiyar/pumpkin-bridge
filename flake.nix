{
  description = "PumpkinBridge, a Luanti frontend for Minecraft Java servers";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";
    crane.url = "github:ipetkov/crane/v0.24.0";
    rust-overlay = {
      url = "github:oxalica/rust-overlay/2218bb2a9ebb59adb5280d7be8e67ac792d26a01";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    luanti-src = {
      url = "github:luanti-org/luanti/4f8b52c93f466344feda1cc07c9391d841a7fbb6";
      flake = false;
    };
    mineclonia-src = {
      url = "git+https://codeberg.org/mineclonia/mineclonia?ref=refs/heads/main&rev=a7cfd9e89cd444e0add7264312d92848862ed892";
      flake = false;
    };
  };

  outputs =
    {
      nixpkgs,
      crane,
      rust-overlay,
      luanti-src,
      mineclonia-src,
      ...
    }:
    let
      system = "x86_64-linux";
      pkgs = import nixpkgs {
        inherit system;
        overlays = [ rust-overlay.overlays.default ];
      };
      # BridgeTest and its pinned Azalea crates still use unstable Rust features.
      rust = pkgs.rust-bin.nightly."2026-11-29".default.override {
        extensions = [ "rust-src" ];
      };
      craneLib = (crane.mkLib pkgs).overrideToolchain (_: rust);
      textures =
        pkgs.runCommand "pumpkinbridge-mineclonia-textures"
          {
            nativeBuildInputs = [ pkgs.python3 ];
          }
          ''
            python3 ${./scripts/build-textures.py} ${mineclonia-src} ${./assets/mineclonia-textures.tsv} "$out"
          '';
      src = pkgs.lib.fileset.toSource {
        root = ./.;
        fileset = pkgs.lib.fileset.unions [
          ./Cargo.toml
          ./Cargo.lock
          ./LICENSE
          ./build.rs
          ./clippy.toml
          ./extra_data
          ./src
          ./tests
        ];
      };
      commonArgs = {
        pname = "pumpkinbridge";
        version = "0.1.0";
        inherit src;
        cargoVendorDir = craneLib.vendorCargoDeps {
          cargoLock = ./Cargo.lock;
          overrideVendorGitCheckout =
            packages: drv:
            if builtins.any (pkg: pkg.name == "luanti-protocol") packages then
              drv.overrideAttrs (old: {
                # Cargo's packaging pass requires the README metadata targets.
                postPatch = (old.postPatch or "") + ''
                  touch luanti-core/README.md luanti-cli/README.md \
                    luanti-server/README.md luanti-server/demo-server/README.md
                '';
              })
            else
              drv;
        };
        cargoExtraArgs = "--locked --offline";
        strictDeps = true;
        # AWS-LC uses its vendored Cargo source and runs CMake itself.
        dontUseCmakeConfigure = true;
        nativeBuildInputs = [
          pkgs.cmake
          pkgs.pkg-config
          pkgs.makeWrapper
        ];
      };
      dependencyArtifacts = craneLib.buildDepsOnly (
        commonArgs
        // {
          buildPhaseCargoCommand = "cargoWithProfile build ${commonArgs.cargoExtraArgs}";
        }
      );
      bridge = craneLib.buildPackage (
        commonArgs
        // {
          cargoArtifacts = dependencyArtifacts;
          passthru = { inherit dependencyArtifacts; };
          postInstall = ''
            mv "$out/bin/bridgetest" "$out/bin/pumpkinbridge"
            wrapProgram "$out/bin/pumpkinbridge" \
              --set-default PUMPKINBRIDGE_TEXTURES "${textures}/textures"
          '';
          meta.mainProgram = "pumpkinbridge";
        }
      );
      baselinePumpkin =
        pkgs.runCommand "pumpkin-0.1.0-dev-26.2-26.45"
          {
            release = pkgs.fetchurl {
              url = "https://github.com/Pumpkin-MC/Pumpkin/releases/download/0.1.0-dev%2B26.2-26.45/pumpkin-X64-Linux-musl";
              sha256 = "070f33ba16335087a8c949690aa5496d13c9b549ef9d7f09100c90ed709fe97d";
            };
            meta = {
              mainProgram = "pumpkin";
              license = pkgs.lib.licenses.gpl3Only;
            };
          }
          ''
            install -Dm755 "$release" "$out/bin/pumpkin"
          '';
      baselineLuanti = pkgs.luanti.overrideAttrs {
        version = "5.16.0-dev-protocol52";
        src = luanti-src;
      };
      integrationShell =
        pumpkin: luanti: extraPackages:
        pkgs.mkShell {
          packages =
            with pkgs;
            [
              rust
              rust-analyzer
              clang
              llvm
              lld
              cmake
              ninja
              pkg-config
              git
              python3
              luajit
              luanti
              pumpkin
              gdb
              hyperfine
              nixfmt
              xvfb-run
              xdotool
              tcpdump
              tmux
            ]
            ++ extraPackages;
          RUST_SRC_PATH = "${rust}/lib/rustlib/src/rust/library";
          CARGO_PROFILE_RELEASE_INCREMENTAL = "true";
          PUMPKINBRIDGE_TEXTURES = "${textures}/textures";
        };
    in
    {
      devShells.${system} = {
        rust = pkgs.mkShell {
          packages = [
            rust
            pkgs.cmake
            pkgs.pkg-config
            pkgs.git
            pkgs.nixfmt
            pkgs.python3
          ];
          RUST_SRC_PATH = "${rust}/lib/rustlib/src/rust/library";
          CARGO_PROFILE_RELEASE_INCREMENTAL = "true";
        };
        default = integrationShell pkgs.pumpkin pkgs.luanti [ ];
        profile = integrationShell pkgs.pumpkin pkgs.luanti [ pkgs.heaptrack ];
        baseline = integrationShell baselinePumpkin baselineLuanti [ pkgs.openssl ];
      };

      packages.${system} = {
        default = bridge;
        pumpkinbridge = bridge;
        inherit (pkgs) pumpkin luanti;
        inherit textures;
      };
      apps.${system}.default = {
        type = "app";
        program = "${bridge}/bin/pumpkinbridge";
        meta.description = "Run PumpkinBridge";
      };
      checks.${system} = {
        inherit bridge textures;
        rustfmt = craneLib.cargoFmt { inherit src; };
        clippy = craneLib.cargoClippy (
          commonArgs
          // {
            cargoArtifacts = dependencyArtifacts;
            cargoClippyExtraArgs = "--workspace --all-targets";
          }
        );
      };
      formatter.${system} = pkgs.nixfmt;
    };
}
