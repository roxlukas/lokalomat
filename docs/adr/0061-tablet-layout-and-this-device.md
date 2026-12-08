# ADR 0061: Tablet layout of the Android app and "this device"

- Status: accepted
- Date: 2026-12-08

## Context

The Google Play screenshots for 0.3.0 were taken on a Galaxy Tab S10 FE (2304×1440,
1316×823 CSS px in landscape). They showed two problems:

1. The app used the phone layout at full width. A line of the answer ran across the whole
   screen, and the chat list was hidden in a drawer even though there was room for it.
2. The app called itself a phone on the tablet: "Ten telefon" / "This phone" in the
   source dropdown, "Uruchom na telefonie", "Modele na telefonie" and more.

The owner asked for a tablet layout like Gemini on the same tablet: the chat list stays
open on the left, the conversation and the message box sit in a centred column.

## Decision

1. **Window size classes after Android's** (`ui/src/mobile/layout.svelte.ts`):
   - below 600 CSS px (phones): no change;
   - from 600 px (tablets, also held upright): every screen keeps to a centred column
     `--column` (760 px, `ui/src/styles/mobile.css`). The chat, the model list, the
     settings, the welcome and pairing screens and the bottom sheet do so. The conversation
     still scrolls at the edge of the screen and only its text keeps to the column;
   - from 840 px (a tablet held sideways): the chat list is a side panel on the left of the
     chat, for the device's own model and for the computer's chat. The chat bar then has no
     menu button. Other modes of the computer (voice, image…) keep the full width.
2. **`ChatList.svelte`** is the one list of chats for the drawer and the side panel.
   `chats.busy` (set by the chat bar) keeps the list from switching chats while an answer
   is written, in either place.
3. **"This device", not "this phone"**, in every text of the Android app that names the
   device it runs on (`mobile.*` in both locales, the descriptions in
   `catalog/phone-models.json`): "To urządzenie" / "This device". "Połącz telefon" stays
   in `mobile.pair.where`, because it quotes the computer's own button.

## Consequences

- The same APK serves phones and tablets; the layout follows the window, so a tablet
  turned upright or a split-screen window gets the phone or column layout by itself.
- The Play listing can show tablet screenshots taken in landscape.
- Technical ids (`mobile.*` keys, `phone-models.json`, `PhoneModel`) keep "phone".
