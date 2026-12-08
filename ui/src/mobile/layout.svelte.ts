/**
 * Screen size of the Android app (ADR 0061), after Android's window size classes:
 * up to 600px wide is a phone, from 600px the screens keep a centred column,
 * from 840px (a tablet held sideways) the chat list stays open on the left.
 */
export const WIDE_QUERY = '(min-width: 840px)';

class Layout {
  /** The chat list is a side panel, not a drawer. */
  wide = $state(false);
}

export const layout = new Layout();

const wide = globalThis.matchMedia?.(WIDE_QUERY);
if (wide) {
  layout.wide = wide.matches;
  wide.addEventListener?.('change', (e) => (layout.wide = e.matches));
}
