import { readLocal, writeLocal } from './storage';

const STORAGE_KEY = 'lokalsi.rail-expanded';
const MENU_KEY = 'lokalsi.rail-menu-open';

/**
 * The main sidebar: expanded it also lists the chats (they used to sit in a
 * separate drawer in the Workshop). Shared so the Workshop's list button can
 * open and close it.
 */
class RailState {
  expanded = $state(readLocal(STORAGE_KEY, true));

  /** The whole menu, not just the half of the sidebar it gets next to the chats (ADR 0064). */
  menuOpen = $state(readLocal(MENU_KEY, false));

  toggle(): void {
    this.expanded = !this.expanded;
    writeLocal(STORAGE_KEY, this.expanded);
  }

  toggleMenu(): void {
    this.menuOpen = !this.menuOpen;
    writeLocal(MENU_KEY, this.menuOpen);
  }
}

export const rail = new RailState();
