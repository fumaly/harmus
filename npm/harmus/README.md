# @fumaly/harmus

The npm package for [Harmus](https://github.com/fumaly/harmus), a terminal
coding agent.

```sh
npm install -g @fumaly/harmus
harmus --version
```

The binaries for your platform are installed through an optional dependency
(`@fumaly/harmus-linux-x64`, `@fumaly/harmus-macos-arm64`, …), so no Rust or Bun
toolchain is needed. The same release is published as archives, a Nix flake, and
a Docker image; Homebrew formulae come from the separate
[fumaly/homebrew-tap](https://github.com/fumaly/homebrew-tap) tap.

- Install guide: https://github.com/fumaly/harmus/blob/main/docs/installation.md
- Updates: `harmus update --check`, then `harmus update --yes`
- Uninstall: `npm uninstall -g @fumaly/harmus`
