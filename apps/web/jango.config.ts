import { defineConfig } from 'jango-web';

// `deploy.target: 'static'` makes `jango build` prerender the page into
// dist/deploy/static (HTML, chunks, CSS, public/). No server runs in
// production: `harmus connect` serves that directory, and app.harmus.sh is
// the same files on a static host.
export default defineConfig({
	app: { name: 'Harmus', description: 'Harmus, from your browser.' },
	deploy: { target: 'static' },
});
