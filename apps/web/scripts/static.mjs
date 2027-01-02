// Runs after `jango build --target static`. jango-web 0.4.2 emits
// root-absolute asset URLs (`/chunks/...`) and has no base-path option, so the
// same files would only work at the root of a host. This rewrites them to
// depth-relative URLs so app.harmus.sh, a `harmus connect` server on
// 127.0.0.1, and a build served under any path all work, and adds the
// favicon and theme meta to the prerendered pages.
import { readdir, readFile, stat, writeFile } from 'node:fs/promises';
import path from 'node:path';

const root = path.resolve(process.argv[2] ?? 'dist/deploy/static');

const HEAD = [
	'<link rel="icon" type="image/svg+xml" href="./favicon.svg" />',
	'<meta name="theme-color" content="#000000" />',
	'<meta name="color-scheme" content="dark" />',
];

async function walk(dir) {
	const out = [];
	for (const entry of await readdir(dir)) {
		const full = path.join(dir, entry);
		if ((await stat(full)).isDirectory()) out.push(...(await walk(full)));
		else out.push(full);
	}
	return out;
}

let changed = 0;
for (const file of await walk(root)) {
	if (!file.endsWith('.html')) continue;
	const depth = path.relative(root, path.dirname(file)).split(path.sep).filter(Boolean).length;
	const prefix = depth === 0 ? './' : '../'.repeat(depth);
	const before = await readFile(file, 'utf8');
	let after = before.replace(/(href|src)="\/(chunks|assets)\//g, `$1="${prefix}$2/`);
	if (after.includes('<title>') && !after.includes('rel="icon"')) {
		after = after.replace(/(<title>[^<]*<\/title>)/, `$1\n${HEAD.map((line) => line.replace(/"\.\//g, `"${prefix}`)).join('\n')}\n`);
	}
	if (after !== before) {
		await writeFile(file, after);
		changed += 1;
	}
	const leftover = /(href|src)="\/[^/]/.exec(after);
	if (leftover) {
		console.error(`[static] ${file} still has an absolute URL: ${leftover[0]}`);
		process.exitCode = 1;
	}
}
console.log(`[static] processed ${changed} HTML file(s) under ${root}`);
