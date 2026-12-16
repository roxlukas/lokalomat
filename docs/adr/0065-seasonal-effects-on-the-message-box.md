# ADR 0065: Seasonal effects on the edge of the message box

- Status: accepted
- Date: 2026-12-12

## Context

The owner saw a winter effect around the prompt field in another app (falling snow
and a frozen field) and asked for something similar, but our own: decorations around
the message box that follow the season or a holiday (Christmas, Easter, 11 November;
no Halloween), on by default and switchable in the settings. The frost should look
real, not drawn. Hard limit: at most 10 frames per second, so the effect does not
drain the battery, distract or slow the app down.

Three variants were shown as an HTML preview: A "Opad" (flakes over the whole
conversation, decoration on the edge, frost), B "Krawędź" (only a thin strip on the
box's edge and a few flakes right above it) and C "Diorama" (sky, hills and a snowman
or tree beside the box). The owner chose **B**, the most discreet one.

## Decision

1. **Calendar** (`ui/src/lib/seasonal.ts`, `occasionFor`). A holiday wins over the
   season: Boże Narodzenie 20–26 December, Sylwester 31 December – 1 January,
   Narodowe Święto Niepodległości 11 November, Wielkanoc from Maundy Thursday to
   Easter Monday (Easter computed for each year). Otherwise the season by whole months
   (December–February winter, March–May spring, June–August summer, September–November
   autumn), so December already shows winter. The occasion is checked again every
   minute, so it changes at midnight.
2. **What is drawn** (`ui/src/lib/seasonalEdge.ts`, `EdgeEffect`): one canvas over the
   box's top edge and a 70 px strip above it.
   - winter: a snow cap with glints and frost on the box's edges;
   - Christmas: the same plus a string of lights and a small tree;
   - Sylwester: a thin snow cap, streamers and twinkling stars;
   - spring and Easter: grass in a slow wind, flowers, painted eggs at Easter;
   - summer: taller grass, poppies, cornflowers and wheat, dandelion seeds
     (fireflies in the dark theme);
   - autumn: maple leaves and a chestnut on the edge, falling leaves;
   - 11 November: a waving white-and-red ribbon with a rosette.
   Snow, lights and the ribbon are drawn small (scale 0.62); grass, flowers, eggs,
   leaves and streamers at 1.4, because at the small size they were hard to see.
   Frost is a second canvas inside the box: ice needles that branch at 60° grow from
   the corners and edges for about 2 s, plus a noise grain (`feTurbulence`) masked to
   the edges. Both sit under the text (`z-index: -1` in the box, which isolates its
   stacking), the rim canvas above it; all with `pointer-events: none`.
3. **Cost.** One shared `setTimeout` clock every 100 ms (`FRAME_MS`), not
   `requestAnimationFrame`, so the page wakes 10 times a second. It stops when the
   window is hidden, when no box is mounted, and the box skips frames while it is off
   screen. What does not move (snow cap, leaves, tree) is drawn once into a layer;
   finished frost is never redrawn. Under "reduce motion" one still frame is drawn.
   CSS fades use `steps()`. Measured in the preview: 10 frames/s, below 0.5 ms each.
4. **Setting** `seasonal_effects` (`AppSettings`, default on), a checkbox in
   Settings → General, visible in Basic mode.

## Consequences

- The desktop Workshop box and, since Android 0.3.4-a, the phone's message box (`ChatComposer`, chat with the computer and on the phone) are decorated. The phone keeps its own switch (Settings → Wygląd, `localStorage` `lokalomat.phone.seasonal`, on by default), because it has no `AppSettings`; `SeasonalEdge` reads no app settings and follows `<html data-theme>` itself.
- Text in the box is never covered: the frost reaches at most ~15 px from the edges
  and the lights hang a few px into the top padding.
- New occasions are a case in `occasionFor` and a branch in `buildRim`.
