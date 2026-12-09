# ADR 0064: The Workshop's modes in the main menu

- Status: accepted
- Date: 2026-12-09

## Context

The Workshop chose its mode (Czat, Obraz, Transkrypcja, Głos, Muzyka, Decyzje,
Automatyzacja) with tabs in the bar above the prompt, while the main menu on the left
held a single "Warsztat" entry next to the other views. In Pro two views repeated a
mode: "Głosy" next to the voice mode and "Automatyzacje" next to the automation mode.
There was no place to search across the chats and the results. The owner asked to
move the modes into the menu, put a Search view and the Library at the top, merge the
voice library into the voice mode, and keep the menu and the chat list in the sidebar
half and half, with an arrow that shows the whole menu.

## Decision

1. **The menu lists the modes.** `menuEntries()` (`lib/views.ts`) takes the views in
   order and puts the Workshop's modes in place of the Workshop view. The order is:
   Szukaj (5), Biblioteka (Pro, 20), the modes (Workshop, 25), Automatyzacje (Pro, 30),
   Modele, Silniki, Narzędzia (Pro), Serwer; Settings stays at the bottom. A mode entry
   opens the Workshop in that mode (`openMode`). The tabs above the prompt are gone;
   Alt+1…9 still switch modes, numbered as in the menu.
2. **Search view** (`views/SearchView.svelte`): one field, results grouped by source.
   Sources are registered by the edition (`registerSearchSource`): the free edition
   searches the chats (titles and messages, `list_sessions`), Pro adds the Library
   (finished results whose prompt or text matches, `list_jobs`). A Library hit opens
   the Library with that result shown.
3. **A view can stay out of the menu** (`ViewDef.hidden`) and light a mode's entry while
   it is open (`ViewDef.menuMode`). Pro's voice library is such a view: the voice
   panel has a "Biblioteka głosów" button, and "Głos" stays lit in the voice library.
4. **Pro's automation mode is gone**: the Automations view runs automations itself,
   so the menu has one "Automatyzacje" entry. The Gallery is renamed "Biblioteka".
5. **Half and half**: in the expanded sidebar the menu gets at most half the height,
   cut to whole entries; when it does not fit, an arrow under it shows the whole menu
   (remembered, `lokalsi.rail-menu-open`) and the chat list keeps at least 120 px.
6. Example prompts may be long (an image prompt): the card shows a short label
   (`workshop.examples.<mode>`), the field gets `workshop.examplePrompts.<mode>` when
   present; the short-text test skips `workshop.examplePrompts.*`.

## Consequences

- Every mode is one click away from any view, and the Workshop's bar has more room.
- The menu grows with each mode; small windows rely on the arrow.
- "Warsztat" stays as an internal view id and in the command palette only through its
  modes; texts that said "w Warsztacie" now say what happens instead.
