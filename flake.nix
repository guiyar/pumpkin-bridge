{
  description = "PumpkinBridge, a Luanti frontend for Minecraft Java servers";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";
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
    minecraft-data = {
      url = "github:PrismarineJS/minecraft-data/58d24389309b26db59454cf8b7813ad688beeb55";
      flake = false;
    };
  };

  outputs =
    {
      nixpkgs,
      rust-overlay,
      luanti-src,
      mineclonia-src,
      minecraft-data,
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
      rustPlatform = pkgs.makeRustPlatform {
        cargo = rust;
        rustc = rust;
      };
      itemData = "${minecraft-data}/data/pc/26.1";
      textures =
        pkgs.runCommand "pumpkinbridge-mineclonia-textures"
          {
            nativeBuildInputs = [ pkgs.python3 ];
          }
          ''
            python3 ${./scripts/build-textures.py} ${mineclonia-src} ${./assets/mineclonia-textures.tsv} "$out"
          '';
      bridge = rustPlatform.buildRustPackage {
        pname = "pumpkinbridge";
        version = "0.1.0";
        src = pkgs.lib.fileset.toSource {
          root = ./.;
          fileset = pkgs.lib.fileset.unions [
            ./Cargo.toml
            ./Cargo.lock
            ./LICENSE
            ./build.rs
            ./extra_data
            ./src
          ];
        };
        cargoLock = {
          lockFile = ./Cargo.lock;
          allowBuiltinFetchGit = true;
        };
        # Keep native sources pinned by Cargo.lock available to the crate
        # build scripts, including the AWS-LC version used by rustls.
        dontCargoUseSystemLibs = true;
        dontUseCmakeConfigure = true;
        nativeBuildInputs = [
          pkgs.cmake
          pkgs.pkg-config
          pkgs.makeWrapper
        ];
        env.PUMPKINBRIDGE_ITEM_DATA = itemData;
        postInstall = ''
          mv "$out/bin/bridgetest" "$out/bin/pumpkinbridge"
          wrapProgram "$out/bin/pumpkinbridge" \
            --set-default PUMPKINBRIDGE_TEXTURES "${textures}/textures"
          install -Dm644 ${minecraft-data}/README.md \
            "$out/share/doc/pumpkinbridge/minecraft-data-README.md"
        '';
        meta.mainProgram = "pumpkinbridge";
      };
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
        pumpkin: luanti:
        pkgs.mkShell {
          packages = with pkgs; [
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
          ];
          RUST_SRC_PATH = "${rust}/lib/rustlib/src/rust/library";
          PUMPKINBRIDGE_TEXTURES = "${textures}/textures";
          PUMPKINBRIDGE_ITEM_DATA = itemData;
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
          PUMPKINBRIDGE_ITEM_DATA = itemData;
        };
        default = integrationShell pkgs.pumpkin pkgs.luanti;
        integration = integrationShell baselinePumpkin pkgs.luanti;
        baseline = integrationShell baselinePumpkin baselineLuanti;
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
      checks.${system} = { inherit bridge textures; };
      formatter.${system} = pkgs.nixfmt;
    };
}
