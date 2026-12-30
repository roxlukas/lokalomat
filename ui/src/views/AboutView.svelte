<script lang="ts">
  import ArrowLeft from '@lucide/svelte/icons/arrow-left';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import BrandMark from '../lib/components/BrandMark.svelte';
  import { t } from '../lib/i18n/index.svelte';
  import { openExternal } from '../lib/external';
  import { COMPANY_LINKS } from '../lib/guides';
  import { router } from '../lib/router.svelte';

  // "O nas" (ADR 0076): who makes the app, opened from Settings.
</script>

<div class="about">
  <button type="button" class="btn small back" onclick={() => router.go('settings')}>
    <ArrowLeft size={14} aria-hidden="true" />{t('about.back')}
  </button>

  <header>
    <BrandMark size={40} />
    <h1>{t('about.title')}</h1>
  </header>
  <p class="lead">{t('about.signature')}</p>

  <section aria-labelledby="about-free">
    <h2 id="about-free">{t('about.free.title')}</h2>
    <p>{t('about.free.body')}</p>
    <p>{t('about.free.privacy')}</p>
  </section>

  <section aria-labelledby="about-name">
    <h2 id="about-name">{t('about.name.title')}</h2>
    <p>{t('about.name.body')}</p>
    <p>{t('about.name.quote')}</p>
  </section>

  <section aria-labelledby="about-links">
    <h2 id="about-links">{t('about.links.title')}</h2>
    <ul>
      {#each COMPANY_LINKS as link (link.id)}
        <li>
          <a href={link.url} target="_blank" rel="noopener" onclick={(e) => openExternal(e, link.url)}>
            {t(`about.links.${link.id}`)}<ExternalLink size={12} aria-hidden="true" />
          </a>
          <span class="muted">{t(`about.links.${link.id}Hint`)}</span>
        </li>
      {/each}
    </ul>
  </section>
</div>

<style>
  .about {
    display: flex;
    flex-direction: column;
    gap: var(--space-5);
    max-width: 640px;
    height: 100%;
    margin: 0 auto;
    padding: var(--space-6) var(--space-4) var(--space-10);
    overflow-y: auto;
  }

  .back {
    width: fit-content;
  }

  header {
    display: flex;
    gap: var(--space-3);
    align-items: center;
  }

  h1 {
    font-size: var(--text-2xl);
  }

  h2 {
    font-size: var(--text-l);
  }

  p {
    margin: 0;
  }

  .lead {
    font-size: var(--text-l);
  }

  section {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  ul {
    display: grid;
    gap: var(--space-3);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: grid;
  }

  a {
    display: inline-flex;
    gap: 6px;
    align-items: center;
    width: fit-content;
  }

  .muted {
    color: var(--text-muted);
    font-size: var(--text-s);
  }
</style>
