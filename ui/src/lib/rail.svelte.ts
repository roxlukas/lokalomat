import { readLocal, writeLocal } from './storage';

const STORAGE_KEY = 'lokalsi.rail-expanded';

/**
 * The main sidebar: expanded it also lists the chats (they used to sit in a
 * separate drawer in the Workshop). Shared so the Workshop's list button can
 * open and close it.
 */
class RailState {
  expanded = $state(readLocal(STORAGE_KEY, true));

  toggle(): void {
    this.expanded = !this.expanded;
    writeLocal(STORAGE_KEY, this.expanded);
  }
}

export const rail = new RailState();
