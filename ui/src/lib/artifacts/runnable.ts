/**
 * Pages with scripts (ADR 0073). The viewer never runs them; "Uruchom" hands the page to
 * a sealed player outside the app. What is here only helps the page to work there: the
 * protection is the player's (its own process, no bridge, no network, a strict CSP).
 */

/** The page has a program: a script or an inline handler such as `onclick`. */
export function hasProgram(html: string): boolean {
  const doc = parse(html);
  if (doc.querySelector('script:not([type]), script[type=""], script[type*="javascript" i], script[type="module" i]')) return true;
  return Array.from(doc.querySelectorAll('*')).some((el) => el.getAttributeNames().some((n) => n.startsWith('on')));
}

/** The program loads code or styles from the internet, which the player does not allow. */
export function needsInternet(html: string): boolean {
  const doc = parse(html);
  const outside = (el: Element, name: string) => /^\s*(https?:)?\/\//i.test(el.getAttribute(name) ?? '');
  return (
    Array.from(doc.querySelectorAll('script[src]')).some((el) => outside(el, 'src')) ||
    Array.from(doc.querySelectorAll('link[rel~="stylesheet" i][href]')).some((el) => outside(el, 'href'))
  );
}

/** Parsed only to look at it: a document from DOMParser runs no scripts and loads nothing. */
function parse(html: string): Document {
  return new DOMParser().parseFromString(html, 'text/html');
}

/**
 * Games keep their best score in `localStorage`, which throws in a page without an origin
 * and would stop the whole program. This gives them one in memory, gone with the player.
 */
const MEMORY_STORAGE = `<script>
for (const name of ['localStorage', 'sessionStorage']) {
  const data = new Map();
  const storage = {
    getItem: (k) => data.get(String(k)) ?? null,
    setItem: (k, v) => void data.set(String(k), String(v)),
    removeItem: (k) => void data.delete(String(k)),
    clear: () => data.clear(),
    key: (i) => [...data.keys()][i] ?? null,
  };
  const value = new Proxy(storage, {
    get: (t, k) => (k === 'length' ? data.size : k in t ? t[k] : typeof k === 'string' ? data.get(k) : undefined),
    set: (t, k, v) => (data.set(String(k), String(v)), true),
    deleteProperty: (t, k) => (data.delete(String(k)), true),
    has: (t, k) => k in t || data.has(k),
  });
  Object.defineProperty(window, name, { value });
}
</script>`;

/** The page as the player gets it. The doctype stays first, or the layout would change. */
export function runnableHtml(html: string): string {
  const start = /^\s*(?:<!--[\s\S]*?-->\s*)*(?:<!doctype[^>]*>)?(?:\s|<!--[\s\S]*?-->)*(?:<html(?:\s[^>]*)?>)?(?:\s|<!--[\s\S]*?-->)*(?:<head(?:\s[^>]*)?>)?/i.exec(html)?.[0] ?? '';
  return start + MEMORY_STORAGE + html.slice(start.length);
}
