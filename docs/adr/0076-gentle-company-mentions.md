# ADR 0076: Gentle company mentions

- Status: accepted
- Date: 2026-12-30

## Context

The app is free and MIT (ADR 0075). The product owner wants people to learn who makes it, without
pushing anything on them.

## Decision

1. One line at the end of the first-run wizard: who makes Lubito. It is shown once.
2. An "O nas" view: why the app is free, where the name comes from, four links. It has no menu
   entry; a button in Settings opens it.
3. Guide links (`ui/src/lib/guides.ts`, `GuideLink.svelte`) stand only where the guide answers
   what the user is looking at: no version of a model fits → graphics cards; Bielik; coding models;
   the server opened to the network → local AI in a company. At most one link in a place.
4. The guides are in Polish, so the links and their switch ("Pokazuj poradniki", on by default,
   `settings.guides`) show in the Polish UI only.
5. Never: banners, pop-ups, tracking parameters, e-mail forms, notifications.

## Consequences

- The guide pages must stay at their addresses; a removed page means a new app version.
