{
  description = "Flecs-Rust (Flecs 4.2 fork): development shells";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # rustc 1.97.1, the CI toolchain (RUST_MIN_VER in .github/workflows/ci.yml).
    nixpkgs-msrv.url = "github:NixOS/nixpkgs/c27cdad491a991b11ed731760aa2ef8db0cb0410";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = { self, nixpkgs, nixpkgs-msrv, flake-utils }:
    flake-utils.lib.eachDefaultSystem (system:
      let
        pkgs = import nixpkgs { inherit system; };
        msrv = import nixpkgs-msrv { inherit system; };

        # One shell recipe per toolchain: Rust, the C toolchain for flecs.c, and
        # libclang + libc headers for bindgen (`--features flecs_regenerate_binding`).
        mkDevShell = rpkgs: extra: pkgs.mkShell {
          nativeBuildInputs = (with rpkgs; [ rustc cargo rustfmt clippy ]) ++ (with pkgs; [
            stdenv.cc
            llvmPackages.libclang
            pkg-config
            curl
            patch
            gh
          ]) ++ extra;

          shellHook = ''
            export CC="${pkgs.stdenv.cc}/bin/cc"
            export LIBCLANG_PATH="${pkgs.llvmPackages.libclang.lib}/lib"
            export BINDGEN_EXTRA_CLANG_ARGS="$(cat ${pkgs.stdenv.cc}/nix-support/libc-cflags) -isystem ${pkgs.llvmPackages.libclang.lib}/lib/clang/${pkgs.lib.versions.major pkgs.llvmPackages.libclang.version}/include"
          '';
        };
      in {
        devShells = {
          # Day-to-day work: current stable Rust.
          default = mkDevShell pkgs [ pkgs.rust-analyzer ];
          # Reproduce CI: `nix develop .#msrv -c cargo clippy --all-targets --workspace -- -D warnings`.
          msrv = mkDevShell msrv [ ];
        };
      });
}
