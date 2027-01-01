/**
 * `harmus answer "<question>"` — grounded repository answers with file and
 * line citations, computed from the index and the source text.
 *
 * Every citation comes from a file that exists; when nothing matches, the
 * answer says so instead of guessing.
 */

import { CoreBridge } from "../core-bridge.ts";
import { findCore } from "../binaries.ts";

function flag(args: string[], name: string): string | undefined {
        const index = args.indexOf(name);
        return index >= 0 ? args[index + 1] : undefined;
}

export async function cmdAnswer(args: string[]): Promise<number> {
        const cwd = flag(args, "--cwd") ?? process.cwd();
        const json = args.includes("--json");
        const positional: string[] = [];
        for (let i = 0; i < args.length; i++) {
                const arg = args[i];
                if (arg === "--cwd") {
                        i += 1;
                        continue;
                }
                if (arg === "--json") continue;
                positional.push(arg);
        }
        const question = positional.join(" ").trim();
        if (!question) {
                console.error('harmus answer: provide a question — e.g. harmus answer "where is authentication implemented?"');
                return 2;
        }
        const bridge = new CoreBridge(findCore(), cwd);
        await bridge.start();
        try {
                const result = await bridge.request("repo.answer", { cwd, question });
                if (json) {
                        console.log(JSON.stringify(result.answer, null, 2));
                } else {
                        process.stdout.write(result.rendered ?? "");
                }
                const answer = result.answer;
                return answer && (answer.citations ?? []).length === 0 && (answer.related ?? []).length === 0 ? 1 : 0;
        } catch (error) {
                console.error(`harmus answer: ${String(error)}`);
                return 1;
        } finally {
                await bridge.shutdown().catch(() => {});
        }
}
