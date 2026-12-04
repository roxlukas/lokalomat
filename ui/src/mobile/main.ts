import { mount } from 'svelte';
import '@fontsource-variable/inter/wght.css';
import '@fontsource-variable/jetbrains-mono/wght.css';
import '../styles/fonts.css';
import '../styles/tokens.css';
import '../styles/base.css';
import '../styles/mobile.css';
import MobileApp from './MobileApp.svelte';
import { setLocale } from '../lib/i18n/index.svelte';

// The phone follows its system language (Polish or English).
setLocale(navigator.language.toLowerCase().startsWith('pl') ? 'pl' : 'en');

// System bar insets from MainActivity (ADR 0055), in case they came before <html> existed.
const insets = (window as { __lokalomatInsets?: Record<string, number> }).__lokalomatInsets;
for (const [side, px] of Object.entries(insets ?? {})) {
  document.documentElement.style.setProperty(`--inset-${side}`, `${px}px`);
}

const target = document.getElementById('app');
if (!target) throw new Error('#app element missing');

export default mount(MobileApp, { target });
