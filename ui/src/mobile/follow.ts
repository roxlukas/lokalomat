/**
 * Svelte action for the phone chat: keeps the conversation scrolled to the newest text
 * while it grows, unless the user scrolled up to read something earlier.
 */
const NEAR_PX = 80;

export function follow(node: HTMLElement) {
  let pinned = true;
  const onScroll = () => {
    pinned = node.scrollHeight - node.scrollTop - node.clientHeight < NEAR_PX;
  };
  const observer = new MutationObserver(() => {
    if (pinned) node.scrollTop = node.scrollHeight;
  });
  node.addEventListener('scroll', onScroll, { passive: true });
  observer.observe(node, { childList: true, subtree: true, characterData: true });
  node.scrollTop = node.scrollHeight;
  return {
    destroy() {
      observer.disconnect();
      node.removeEventListener('scroll', onScroll);
    },
  };
}
