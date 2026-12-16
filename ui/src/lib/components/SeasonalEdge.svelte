<script lang="ts">
  // Seasonal decoration on the message box's edge (ADR 0065). Put it inside the box.
  // Used on the desktop and on the phone, so it reads no app settings: the theme comes
  // from <html data-theme> and the system.
  import { onMount } from 'svelte';
  import { EdgeEffect } from '../seasonalEdge';

  let rim = $state<HTMLCanvasElement>();
  let frost = $state<HTMLCanvasElement>();
  let frosty = $state(false);
  let edge: EdgeEffect | null = null;

  onMount(() => {
    const box = rim?.parentElement;
    if (!rim || !frost || !box) return;
    try {
      edge = new EdgeEffect({ box, rim, frost, onFrost: (on) => (frosty = on) });
      edge.start();
    } catch (e) {
      // Loaded only here: the phone has no desktop log, and the import would pull it in.
      void import('../errors').then((m) => m.logToApp('warn', `seasonal effects off: ${String(e)}`)).catch(() => undefined);
      return;
    }
    // A theme chosen in the system or in the app changes the colours.
    const dark = window.matchMedia('(prefers-color-scheme: dark)');
    const onScheme = () => edge?.reset();
    dark.addEventListener('change', onScheme);
    const themed = new MutationObserver(() => requestAnimationFrame(onScheme));
    themed.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] });
    return () => {
      dark.removeEventListener('change', onScheme);
      themed.disconnect();
      edge?.destroy();
      edge = null;
    };
  });
</script>

<div class="haze" class:on={frosty} aria-hidden="true"></div>
<canvas class="frost" bind:this={frost} aria-hidden="true"></canvas>
<canvas class="rim" bind:this={rim} aria-hidden="true"></canvas>

<style>
  canvas,
  .haze {
    position: absolute;
    pointer-events: none;
  }

  /* Frost and its grain stay under the text (the box isolates its stacking). */
  .frost,
  .haze {
    inset: 0;
    z-index: -1;
    width: 100%;
    height: 100%;
    border-radius: inherit;
  }

  /* Reaches EDGE_TOP above the box and EDGE_SIDE past its sides (seasonalEdge.ts). */
  .rim {
    top: -80px;
    left: -8px;
    z-index: 1;
    width: calc(100% + 2 * 8px);
    height: calc(100% + 80px);
  }

  .haze {
    --fx: 36px;
    --fy: 7px;
    --tint: rgb(176 208 236 / 0.45);
    --grain: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='180' height='180'%3E%3Cfilter id='n'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='0.9' numOctaves='2' stitchTiles='stitch'/%3E%3CfeColorMatrix values='0 0 0 0 0.5 0 0 0 0 0.66 0 0 0 0 0.84 0 0 0 2.7 -1.25'/%3E%3C/filter%3E%3Crect width='100%25' height='100%25' filter='url(%23n)'/%3E%3C/svg%3E");
    opacity: 0;
    /* steps(): the fade is not drawn at 60 frames per second either */
    transition: opacity 1.6s steps(8);
    background:
      var(--grain),
      linear-gradient(to right, var(--tint), transparent var(--fx), transparent calc(100% - var(--fx)), var(--tint)),
      linear-gradient(to bottom, var(--tint), transparent var(--fy), transparent calc(100% - var(--fy)), var(--tint));
    mask:
      linear-gradient(to right, #000, transparent var(--fx), transparent calc(100% - var(--fx)), #000),
      linear-gradient(to bottom, #000, transparent var(--fy), transparent calc(100% - var(--fy)), #000);
  }

  .haze.on {
    opacity: 1;
  }

  :global(:root[data-theme='dark']) .haze {
    --tint: rgb(150 190 230 / 0.2);
  }

  @media (prefers-color-scheme: dark) {
    :global(:root:not([data-theme='light'])) .haze {
      --tint: rgb(150 190 230 / 0.2);
    }
  }
</style>
