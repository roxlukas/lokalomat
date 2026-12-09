import { beforeEach, describe, expect, it } from 'vitest';
import { registerView, registerWorkshopMode, resetRegistry } from './edition/registry';
import { entryActive, menuEntries, visibleModes, type MenuEntry } from './views';

const icon = (() => {}) as never;
const load = async () => ({ default: (() => {}) as never });

function ids(entries: MenuEntry[]): string[] {
  return entries.map((e) => (e.kind === 'view' ? e.view.id : `mode:${e.mode.id}`));
}

describe('main menu (ADR 0064)', () => {
  beforeEach(() => {
    resetRegistry();
    registerView({ id: 'search', labelKey: 'nav.search', icon, order: 5, load });
    registerView({ id: 'gallery', labelKey: 'nav.gallery', icon, order: 20, load });
    registerView({ id: 'workshop', labelKey: 'nav.workshop', icon, order: 25, load });
    registerView({ id: 'pipelines', labelKey: 'nav.pipelines', icon, order: 30, load });
    registerView({ id: 'voices', labelKey: 'nav.voices', icon, order: 40, hidden: true, menuMode: 'tts', load });
    registerView({ id: 'models', labelKey: 'nav.models', icon, order: 50, load });
    registerView({ id: 'engines', labelKey: 'nav.engines', icon, order: 60, expert: true, load });
    registerView({ id: 'settings', labelKey: 'nav.settings', icon, order: 90, bottom: true, load });
    registerWorkshopMode({ id: 'chat', order: 10, load });
    registerWorkshopMode({ id: 'tts', order: 40, load });
    registerWorkshopMode({ id: 'decision', order: 60, expert: true, load });
  });

  it('puts the Workshop modes in place of the Workshop', () => {
    expect(ids(menuEntries(true))).toEqual(['search', 'gallery', 'mode:chat', 'mode:tts', 'mode:decision', 'pipelines', 'models', 'engines']);
  });

  it('leaves out Expert entries in Basic mode', () => {
    expect(ids(menuEntries(false))).toEqual(['search', 'gallery', 'mode:chat', 'mode:tts', 'pipelines', 'models']);
  });

  it('numbers the modes in menu order', () => {
    expect(visibleModes(true).map((m) => m.id)).toEqual(['chat', 'tts', 'decision']);
  });

  it('lights the mode while the Workshop shows it', () => {
    const [tts] = menuEntries(true).filter((e) => e.kind === 'mode' && e.mode.id === 'tts');
    expect(entryActive(tts!, 'workshop', 'tts')).toBe(true);
    expect(entryActive(tts!, 'workshop', 'chat')).toBe(false);
    expect(entryActive(tts!, 'models', 'tts')).toBe(false);
  });

  it('lights the mode of a hidden view', () => {
    const [tts] = menuEntries(true).filter((e) => e.kind === 'mode' && e.mode.id === 'tts');
    expect(entryActive(tts!, 'voices', 'chat')).toBe(true);
  });
});
