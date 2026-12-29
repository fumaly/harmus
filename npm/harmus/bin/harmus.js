#!/usr/bin/env node
/**
 * Entry point for `npm install -g @fumaly/harmus`.
 *
 * The platform binaries live in an optional dependency
 * (`@fumaly/harmus-<os>-<arch>`), which npm, Bun, pnpm, and Yarn install only
 * on a matching machine. This shim locates that package and starts its
 * launcher, which in turn starts the bundled CLI with the bundled Bun.
 */
"use strict";

const { spawnSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

const PLATFORMS = {
    "linux-x64": "linux-x64",
    "linux-arm64": "linux-arm64",
    "darwin-x64": "macos-x64",
    "darwin-arm64": "macos-arm64",
    "win32-x64": "windows-x64",
};

function platformTarget() {
    const key = `${process.platform}-${process.arch}`;
    const target = PLATFORMS[key];
    if (!target) {
        console.error(
            `harmus: no binaries are published for ${process.platform}/${process.arch}.\n` +
                "  supported: linux-x64, linux-arm64, macos-x64, macos-arm64, windows-x64\n" +
                "  build from source: https://github.com/fumaly/harmus#from-source",
        );
        process.exit(1);
    }
    return target;
}

/**
 * Find the installed platform package.
 *
 * A global bin is a symlink into the package, so `__dirname` is the real path
 * and normal resolution misses a global install. Walk up from both the invoked
 * path and the real path instead, checking the npm global layout
 * (`<prefix>/lib/node_modules`), the Windows global layout
 * (`<prefix>/node_modules`), and project-local `node_modules`.
 */
function packageDir(target) {
    const starts = new Set();
    if (process.argv[1]) starts.add(path.dirname(process.argv[1]));
    starts.add(__dirname);
    try {
        starts.add(path.dirname(fs.realpathSync(process.argv[1])));
    } catch {
        /* the invoked path may be gone; the other roots still apply */
    }
    for (const start of starts) {
        let dir = start;
        for (;;) {
            for (const root of [path.join(dir, "node_modules"), path.join(dir, "lib", "node_modules")]) {
                const candidate = path.join(root, "@fumaly", `harmus-${target}`);
                if (fs.existsSync(path.join(candidate, "package.json"))) return candidate;
            }
            const parent = path.dirname(dir);
            if (parent === dir) break;
            dir = parent;
        }
    }
    try {
        return path.dirname(require.resolve(`@fumaly/harmus-${target}/package.json`));
    } catch {
        return null;
    }
}

const target = platformTarget();
const dir = packageDir(target);
if (!dir) {
    console.error(
        `harmus: the optional package @fumaly/harmus-${target} is missing.\n` +
            `  reinstall it: npm install -g @fumaly/harmus-${target}\n` +
            "  optional dependencies must be enabled for this to work (not --no-optional)",
    );
    process.exit(1);
}

const exe = process.platform === "win32" ? "harmus.exe" : "harmus";
const launcher = path.join(dir, "bin", exe);
const result = spawnSync(launcher, process.argv.slice(2), { stdio: "inherit" });
if (result.error) {
    console.error(`harmus: could not start ${launcher}: ${result.error.message}`);
    process.exit(1);
}
process.exit(result.status === null ? 1 : result.status);
