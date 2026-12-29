{
  description = "Harmus — a terminal coding agent (Rust engine, OpenTUI interface, Bun CLI)";

  inputs = {
    # 26.05 supports x86_64-darwin and still ships an Intel Bun build.
    # Unstable dropped both, so the Intel macOS output fails there.
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";
  };

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];
      forEachSystem = f: nixpkgs.lib.genAttrs systems (system: f (import nixpkgs { inherit system; }));
    in
    {
      packages = forEachSystem (
        pkgs:
        let
          harmus = pkgs.callPackage ./nix/package.nix { };
        in
        {
          inherit harmus;
          default = harmus;
        }
      );

      apps = forEachSystem (pkgs: {
        default = {
          type = "app";
          program = "${self.packages.${pkgs.stdenv.hostPlatform.system}.default}/bin/harmus";
          meta.description = "Run Harmus";
        };
        harmus = self.apps.${pkgs.stdenv.hostPlatform.system}.default;
      });

      devShells = forEachSystem (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            cargo
            rustc
            rustfmt
            clippy
            bun
            curl
            unzip
            jq
          ];
          shellHook = ''
            echo "Harmus dev shell — build: cd crates && cargo build"
            echo "The OpenTUI native library is fetched by scripts/fetch-opentui-native.sh"
          '';
        };
      });

      formatter = forEachSystem (pkgs: pkgs.nixfmt-rfc-style);
    };
}
