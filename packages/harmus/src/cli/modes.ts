/**
 * `harmus modes` — the development modes and the policy each one enforces.
 *
 * The list comes from the core, so the CLI never drifts from the modes the
 * agent loop actually applies.
 */

import { CoreBridge } from "../core-bridge.ts";
import { findCore } from "../binaries.ts";
import { bold, dim, green } from "../ansi.ts";

interface ModePolicy {
        mode: string;
        description: string;
        writes: string;
        tools: string[];
        requireVerification: boolean;
        requirePlan: boolean;
        readBeforeWrite: number;
        requireCommandBeforeWrite: boolean;
        allowExternalTools: boolean;
        active: boolean;
}

function flag(args: string[], name: string): string | undefined {
        const index = args.indexOf(name);
        return index >= 0 ? args[index + 1] : undefined;
}

export async function cmdModes(args: string[]): Promise<number> {
        const cwd = flag(args, "--cwd") ?? process.cwd();
        const json = args.includes("--json");
        const bridge = new CoreBridge(findCore(), cwd);
        await bridge.start();
        try {
                const result = await bridge.request("modes.list", { cwd });
                const modes: ModePolicy[] = result.modes ?? [];
                if (json) {
                        console.log(JSON.stringify(result, null, 2));
                        return 0;
                }
                console.log(`${bold("development modes")} ${dim(`(active: ${result.active})`)}`);
                for (const mode of modes) {
                        const marker = mode.active ? green("*") : " ";
                        const rules: string[] = [];
                        if (mode.requirePlan) rules.push("plan required");
                        if (mode.requireVerification) rules.push("checks required");
                        if (mode.writes !== "none" && mode.readBeforeWrite > 0) {
                                rules.push(`read ${mode.readBeforeWrite} before writing`);
                        }
                        if (mode.writes !== "none" && mode.requireCommandBeforeWrite) {
                                rules.push("reproduce before fixing");
                        }
                        if (!mode.allowExternalTools) rules.push("plugin/MCP tools off");
                        console.log(`${marker} ${mode.mode.padEnd(10)} ${dim(`writes ${mode.writes}`)}  ${mode.description}`);
                        if (rules.length > 0) console.log(`  ${" ".repeat(10)} ${dim(rules.join(" · "))}`);
                }
                console.log(
                        dim(
                                "\nuse: harmus ask --mode <name> \"...\" · harmus tui then /mode <name> · settings: mode",
                        ),
                );
                return 0;
        } catch (error) {
                console.error(`harmus modes: ${String(error)}`);
                return 1;
        } finally {
                await bridge.shutdown().catch(() => {});
        }
}
