import DefaultTheme from 'vitepress/theme';
import type { Theme } from 'vitepress';
import Screenshot from './Screenshot.vue';
import Video from './Video.vue';
import './custom.css';

export default {
	extends: DefaultTheme,
	enhanceApp({ app }) {
		// Usable in any page without an import: <Screenshot alt="…" /> and <Video title="…" />.
		app.component('Screenshot', Screenshot);
		app.component('Video', Video);
	}
} satisfies Theme;
