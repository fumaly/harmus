import { component, flushEffects, type Props } from 'jango-web';
import { start } from './lib/store';
import './app.css';

/**
 * Root layout. The page is prerendered at build time with the pairing screen
 * (no token yet) and hydrated in the browser.
 *
 * jango-web 0.4.2 does not flush `onMount()` hooks after hydration, so the
 * app starts itself one microtask after hydration: by then the DOM is
 * attached and `start()` only needs `location` and `WebSocket`.
 */
export default component(function App({ children }: Props) {
	if (typeof window !== 'undefined') {
		queueMicrotask(() => {
			flushEffects();
			start();
		});
	}

	return <div class="app">{children}</div>;
});
