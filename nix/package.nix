# Builds Harmus from source with Nix.
#
# Everything is pinned: the Rust dependencies come from `crates/Cargo.lock`,
# the OpenTUI native library is a fixed-output derivation with real hashes,
# and Bun is a declared runtime dependency of the wrapper instead of something
# the user has to install. Nothing is downloaded at run time.
{
  lib,
  stdenv,
  rustPlatform,
  fetchzip,
  bun,
  makeWrapper,
  installShellFiles,
  ...
}:

let
  opentuiVersion = "0.9.18";

  opentui =
    let
      platform =
        {
          x86_64-linux = "linux-x64";
          aarch64-linux = "linux-arm64";
          x86_64-darwin = "darwin-x64";
          aarch64-darwin = "darwin-arm64";
        }
        .${stdenv.hostPlatform.system} or (throw "harmus: OpenTUI has no build for ${stdenv.hostPlatform.system}");

      hashes = {
        linux-x64 = "sha256-zOvYl5/XyOscJPEG65UmXy37qznmDbzUJ28TbYLIHoM=";
        linux-arm64 = "sha256-ZiJGe6isgxD/uOVF+DYDsJ/kNYJ0d7SD78XsXyYjyCw=";
        darwin-x64 = "sha256-8pxaPcTuethuQhwS3JPjIlKDmA9zx17gKGrA2KG7C5g=";
        darwin-arm64 = "sha256-50vB+EHP7KlbfKQlMK/u4hYLgRpZeYjFecCCsa3+0k0=";
      };
    in
    fetchzip {
      name = "opentui-native-${opentuiVersion}-${platform}";
      url = "https://github.com/anomalyco/opentui/releases/download/v${opentuiVersion}/opentui-native-v${opentuiVersion}-${platform}.zip";
      hash = hashes.${platform};
      # The archive has no single root directory, so nothing is stripped and
      # the headers and libraries land directly in $out.
      stripRoot = false;
    };

  version = lib.removeSuffix "\n" (builtins.readFile ../VERSION);
in
rustPlatform.buildRustPackage {
  pname = "harmus";
  inherit version;

  src = lib.cleanSource ./..;
  cargoRoot = "crates";
  cargoLock.lockFile = ../crates/Cargo.lock;
  cargoBuildFlags = [
    "-p"
    "harmus-core"
    "-p"
    "harmus-launcher"
    "-p"
    "harmus-tui"
  ];

  nativeBuildInputs = [
    bun
    makeWrapper
    installShellFiles
  ];

  env = {
    OPENTUI_LIB_DIR = "${opentui}";
    # Bun must not touch a network or a user cache while bundling.
    HOME = "/build";
    DO_NOT_TRACK = "1";
  };

  postBuild = ''
    mkdir -p "$TMPDIR/harmus-lib"
    HOME="$TMPDIR" bun build packages/harmus/src/bin.ts \
      --target=bun --outfile "$TMPDIR/harmus-lib/harmus.js"
    cp -R packages/harmus-plugin-sdk "$TMPDIR/harmus-lib/sdk"
  '';

  # buildRustPackage installs `target/release/*` into $out/bin; add the
  # bundled CLI, the plugin SDK, and the completions beside it.
  postInstall = ''
    libdir="$out/lib/harmus"
    mkdir -p "$libdir"
    cp "$TMPDIR/harmus-lib/harmus.js" "$libdir/harmus.js"
    cp -R "$TMPDIR/harmus-lib/sdk" "$libdir/sdk"

    installShellCompletion --cmd harmus \
      --bash completions/harmus.bash \
      --zsh completions/harmus.zsh \
      --fish completions/harmus.fish

    # `harmus` is the Rust launcher: it needs the CLI bundle and a Bun runtime.
    wrapProgram "$out/bin/harmus" \
      --set HARMUS_CLI "$libdir/harmus.js" \
      --set HARMUS_BUN "${bun}/bin/bun" \
      --prefix PATH : "${bun}/bin"
  '';

  passthru = { inherit opentui; };

  meta = {
    description = "Terminal coding agent with a Rust engine, an OpenTUI interface, and a Bun CLI";
    homepage = "https://github.com/fumaly/harmus";
    license = lib.licenses.mit;
    mainProgram = "harmus";
    platforms = [
      "x86_64-linux"
      "aarch64-linux"
      "x86_64-darwin"
      "aarch64-darwin"
    ];
    sourceProvenance = [ lib.sourceTypes.fromSource ];
  };
}
