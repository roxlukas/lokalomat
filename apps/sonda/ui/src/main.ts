import { mount } from 'svelte';
import '@fontsource-variable/inter/wght.css';
import '@ui/styles/fonts.css';
import '@ui/styles/tokens.css';
import '@ui/styles/base.css';
import App from './App.svelte';
import { setLocale, systemLocale } from './lib/i18n';

setLocale(systemLocale(typeof navigator === 'undefined' ? 'pl' : navigator.language));

const target = document.getElementById('app');
if (!target) throw new Error('#app element missing');

export default mount(App, { target });
