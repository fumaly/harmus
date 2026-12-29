/**
 * `harmus update` — check for, install, and roll back releases.
 *
 * The engine lives in the Rust core (`harmus-core update`), so the CLI and the
 * TUI take exactly the same path and report the same facts. The CLI only
 * forwards arguments and streams output.
 */

import { spawnSync } from "node:child_process";
import { findBinary } from "../binaries.ts";
import { dim } from "../ansi.ts";

/** Run the core updater with the given arguments. */
export function cmdUpdate(args: string[]): number {
    if (args.includes("--help") || args.includes("-h")) {
        console.log(
            "harmus update [--check] [--yes] [--version x.y.z] [--channel stable|preview]\n" +
                "             [--rollback] [--status] [--json]\n" +
                "  reports the installed version, the newest release, and how Harmus was installed\n" +
                "  --check     only check (the default)\n" +
                "  --yes       perform the update when it is safe to do so\n" +
                "  --status    report from the local metadata cache, without the network\n" +
                "  --rollback  restore the binaries kept by the last update",
        );
        return 0;
    }
    const core = findBinary("harmus-core");
    if (!core) {
        console.error(
            "harmus update: harmus-core was not found, so the update cannot be planned.\n" +
                "  reinstall Harmus: https://github.com/fumaly/harmus#install",
        );
        return 1;
    }
    const result = spawnSync(core, ["update", ...args], { stdio: "inherit" });
    if (result.error) {
        console.error(`harmus update: ${result.error.message}`);
        return 1;
    }
    return result.status ?? 1;
}

/**
 * One-line notice for a newer cached release, or null. Never touches the
 * network: it only reads the metadata a previous check cached.
 */
export function cachedUpdateNotice(): string | null {
    const core = findBinary("harmus-core");
    if (!core) return null;
    const result = spawnSync(core, ["update", "--cached"], {
        encoding: "utf8",
        timeout: 5_000,
        stdio: ["ignore", "pipe", "ignore"],
    });
    if (result.status !== 0 || !result.stdout) return null;
    const line = result.stdout.split("\n").map((l) => l.trim()).find(Boolean);
    return line ? dim(line) : null;
}
