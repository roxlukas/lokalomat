import { registeredViews, registeredWorkshopModes, type ViewDef, type WorkshopModeDef } from './edition/registry';

export type { ViewDef };

/** Views for the current mode, in rail order (what the edition registered). */
export function visibleViews(expert: boolean): ViewDef[] {
  return registeredViews().filter((v) => expert || !v.expert);
}

/** Workshop modes for the current mode, in menu order; their numbers are the Alt+N keys. */
export function visibleModes(expert: boolean): WorkshopModeDef[] {
  return registeredWorkshopModes().filter((m) => expert || !m.expert);
}

/** One entry of the main menu: a view, or a mode of the Workshop (ADR 0064). */
export type MenuEntry = { kind: 'view'; view: ViewDef } | { kind: 'mode'; mode: WorkshopModeDef };

/**
 * The upper part of the main menu (ADR 0064): the views in order, with the
 * Workshop's modes (Czat, Obraz…) in place of the Workshop itself. Hidden
 * views and the bottom ones (Settings) are left out.
 */
export function menuEntries(expert: boolean): MenuEntry[] {
  const entries: MenuEntry[] = [];
  for (const view of visibleViews(expert)) {
    if (view.bottom || view.hidden) continue;
    if (view.id === 'workshop') {
      for (const mode of visibleModes(expert)) entries.push({ kind: 'mode', mode });
    } else {
      entries.push({ kind: 'view', view });
    }
  }
  return entries;
}

/** Is this menu entry the open place? A hidden view lights its mode (Pro: voices → Głos). */
export function entryActive(entry: MenuEntry, current: string, mode: string): boolean {
  if (entry.kind === 'view') return current === entry.view.id;
  if (current === 'workshop') return mode === entry.mode.id;
  return registeredViews().find((v) => v.id === current)?.menuMode === entry.mode.id;
}
