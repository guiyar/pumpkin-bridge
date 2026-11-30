{
  description = "PumpkinBridge development environment";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";

  outputs =
    { nixpkgs, ... }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      rust = pkgs.rustPackages;
    in
    {
      devShells.${system}.default = pkgs.mkShell {
        packages = with pkgs; [
          rust.rustc
          rust.cargo
          rust.clippy
          rust.rustfmt
          rust-analyzer
          clang
          lld
          llvm
          cmake
          ninja
          pkg-config
          git
          python3
          luajit
          luanti
          gdb
          hyperfine
          nixfmt
          xvfb-run
        ];
        buildInputs = [ pkgs.openssl ];
        RUST_SRC_PATH = "${rust.rustPlatform.rustLibSrc}";
      };

      formatter.${system} = pkgs.nixfmt;
    };
}
