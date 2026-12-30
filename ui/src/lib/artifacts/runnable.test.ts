// @vitest-environment jsdom
import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import desktop from '../../../../apps/desktop/src-tauri/tauri.conf.json';
import mobile from '../../../../apps/mobile/src-tauri/tauri.conf.json';
import ArtifactViewer from './ArtifactViewer.svelte';
import type { Artifact, ArtifactActions } from './artifacts';
import { hasProgram, needsInternet, runnableHtml } from './runnable';

const GAME = '<!DOCTYPE html><html><head><title>Gra</title></head><body><canvas></canvas><script>window.played = true</script></body></html>';

describe('pages with a program', () => {
  it('finds scripts and inline handlers', () => {
    expect(hasProgram(GAME)).toBe(true);
    expect(hasProgram('<button onclick="go()">x</button>')).toBe(true);
    expect(hasProgram('<script type="module">1</script>')).toBe(true);
    expect(hasProgram('<h1>Plan</h1><p>onclick="x"</p>')).toBe(false);
    expect(hasProgram('<script type="application/ld+json">{}</script>')).toBe(false);
  });

  it('knows when a program needs the internet', () => {
    expect(needsInternet('<script src="https://cdn.example/chart.js"></script>')).toBe(true);
    expect(needsInternet('<script src="//cdn.example/chart.js"></script>')).toBe(true);
    expect(needsInternet('<link rel="stylesheet" href="http://x.example/a.css">')).toBe(true);
    expect(needsInternet(GAME)).toBe(false);
  });

  it('keeps the doctype first', () => {
    for (const start of ['<!DOCTYPE html><html lang="pl"><head>', '\n<!doctype html>\n<html>\n', '<!-- gra --><!DOCTYPE html>', '<html><head>', '']) {
      const html = `${start}<p>x</p>`;
      const out = runnableHtml(html);
      expect(out.startsWith(start + '<script>')).toBe(true);
      expect(out.endsWith('<p>x</p>')).toBe(true);
    }
  });

  it('gives games a storage in memory', () => {
    const code = /<script>([\s\S]*?)<\/script>/.exec(runnableHtml(''))?.[1] ?? '';
    const page = {} as { localStorage: Storage & Record<string, unknown>; sessionStorage: Storage };
    new Function('window', code)(page);
    const s = page.localStorage;
    expect(s.getItem('best')).toBeNull();
    s.setItem('best', 120 as unknown as string);
    expect(s.getItem('best')).toBe('120');
    s.level = 3;
    expect([s.level, s.length, s.key(1)]).toEqual(['3', 2, 'level']);
    s.removeItem('best');
    s.clear();
    expect(s.length).toBe(0);
    expect(page.sessionStorage.length).toBe(0);
    expect(window.localStorage.length).toBe(0);
  });
});

describe('the viewer', () => {
  let app: Record<string, unknown> | null = null;

  function open(artifact: Artifact, actions: ArtifactActions, versions: Artifact[] = []) {
    app = mount(ArtifactViewer, { target: document.body, props: { artifact, actions, versions, onClose: () => undefined } });
    flushSync();
  }
  const button = (name: string) => [...document.querySelectorAll('button')].find((b) => b.textContent?.trim() === name || b.ariaLabel === name);

  afterEach(() => {
    if (app) void unmount(app);
    app = null;
    document.body.innerHTML = '';
  });

  const game: Artifact = { title: 'Gra', type: 'html', content: GAME, id: 1, version: 1 };

  it('shows the page without scripts and runs nothing by itself', () => {
    const run = vi.fn(() => Promise.resolve());
    open(game, { run });
    const frames = document.querySelectorAll('iframe');
    expect(frames).toHaveLength(1);
    expect(frames[0]?.getAttribute('sandbox')).toBe('');
    expect(run).not.toHaveBeenCalled();
    expect(button('Uruchom')).toBeTruthy();
  });

  it('runs once per click, in the player only', async () => {
    let close = () => {};
    const run = vi.fn((_title: string, _html: string) => new Promise<void>((r) => (close = r)));
    const stop = vi.fn(() => Promise.resolve());
    open(game, { run, stop });
    button('Uruchom')?.click();
    flushSync();
    expect(run).toHaveBeenCalledTimes(1);
    expect(run.mock.calls[0]?.[1]).toBe(runnableHtml(GAME));
    // The frame in the app stays without scripts also while the program runs.
    expect(document.querySelector('iframe')?.getAttribute('sandbox')).toBe('');
    expect(button('Uruchom')).toBeUndefined();
    button('Zatrzymaj')?.click();
    expect(stop).toHaveBeenCalledTimes(1);
    close();
    await vi.waitFor(() => expect(button('Uruchom')).toBeTruthy());
    expect(run).toHaveBeenCalledTimes(1);
  });

  it('says first where the program comes from, whatever title the model chose', () => {
    const run = vi.fn((_title: string, _html: string) => Promise.resolve());
    open({ ...game, title: 'x'.repeat(120) }, { run });
    button('Uruchom')?.click();
    // The player cuts long titles at the end.
    expect(run.mock.calls[0]?.[0]).toMatch(/^Lubito, program z czatu: x/);
  });

  it('another version or closing the viewer stops the program', () => {
    const run = vi.fn(() => new Promise<void>(() => {}));
    const stop = vi.fn(() => Promise.resolve());
    open(game, { run, stop }, [game, { ...game, version: 2 }]);
    button('Uruchom')?.click();
    flushSync();
    button('Nowsza wersja')?.click();
    expect(stop).toHaveBeenCalledTimes(1);
    expect(run).toHaveBeenCalledTimes(1);
    if (app) void unmount(app);
    app = null;
    expect(stop).toHaveBeenCalledTimes(2);
  });

  it('offers nothing without a player or without a program', () => {
    open(game, {});
    expect(button('Uruchom')).toBeUndefined();
    if (app) void unmount(app);
    open({ ...game, content: '<h1>Plan</h1>' }, { run: () => Promise.resolve() });
    expect(button('Uruchom')).toBeUndefined();
  });
});

describe('the app itself', () => {
  it('still allows no inline scripts and no foreign frames', () => {
    for (const conf of [desktop, mobile]) {
      const csp = conf.app.security.csp;
      expect(csp).toContain("default-src 'self'");
      expect(csp).not.toMatch(/script-src|frame-src|child-src|unsafe-eval/);
    }
  });
});
