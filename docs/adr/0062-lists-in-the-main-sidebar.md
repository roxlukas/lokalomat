# ADR 0062: Chats and other lists in the main sidebar

- Status: accepted
- Date: 2026-12-08

## Context

On the desktop the Workshop had its own drawer with the chats, next to the main sidebar.
Two narrow columns on the left took room from the chat, and the Pro Automations view
did the same with its list of templates and saved automations, which squeezed the
node canvas. The owner asked to merge the chat list with the main menu and to move the
automation list there too, so the middle keeps more room.

## Decision

1. **The expanded sidebar holds a list** between the views and Settings. It is 260 px
   wide (`--rail-w-expanded`, the old drawer's width) and expanded by default; the
   collapsed sidebar shows icons only, as before.
2. **The chats by default.** `SessionDrawer.svelte` is the chat list in the sidebar, on
   every view; picking a chat or "Nowa rozmowa" opens the Workshop in chat mode. The
   Workshop's list button now expands and collapses the sidebar (`lib/rail.svelte.ts`).
3. **A view can bring its own list**: `ViewDef.rail` (a loader, like `load`). While the
   view is open the sidebar shows that list instead of the chats. Pro uses it for the
   automation list; the free edition registers none.
4. **Narrow windows** (up to 640 px): the expanded sidebar slides over the content and
   closes after a chat is picked.

## Consequences

- One column on the left instead of two; the chat and the canvas get the room.
- A view's list and the view share their state through a store (Pro: the automation
  being edited), since they are separate components.
- Users who had collapsed the sidebar keep it collapsed and see the list after expanding it.
