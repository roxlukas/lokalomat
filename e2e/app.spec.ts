import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';

const VIEWS = ['workshop', 'gallery', 'pipelines', 'voices', 'models', 'tools', 'settings', 'about'];
const EXPERT_VIEWS = ['engines', 'server'];

/** Skips the first-run wizard the way a user would. */
async function skipWizard(page: Page) {
  await page.goto('/');
  await page.getByRole('button', { name: 'Pomiń kreator' }).click();
  await expect(page.getByRole('dialog')).toHaveCount(0);
}

test.describe('first run', () => {
  test('the wizard keeps keyboard focus inside', async ({ page }) => {
    await page.goto('/');
    const wizard = page.getByRole('dialog');
    await expect(wizard).toBeVisible();
    for (let i = 0; i < 12; i++) {
      await page.keyboard.press('Tab');
      // Focus may rest on the browser itself (body), never on the page behind the wizard.
      expect(await page.evaluate(() => !document.querySelector('.shell')?.contains(document.activeElement))).toBe(true);
    }
  });

  test('language can be switched in the wizard', async ({ page }) => {
    await page.goto('/');
    await page.locator('label.card', { hasText: 'English' }).click();
    await expect(page.getByRole('heading', { name: /Welcome to/ })).toBeVisible();
  });

  test('skipping the wizard shows the workshop', async ({ page }) => {
    await skipWizard(page);
    await expect(page.getByRole('navigation')).toBeVisible();
    await expect(page.getByRole('main')).toBeVisible();
  });
});

test.describe('company mentions', () => {
  test('no paid version is offered; "O nas" opens from Settings', async ({ page }) => {
    await skipWizard(page);
    await expect(page.getByText(/wersję Pro|Lubito Pro/)).toHaveCount(0);
    await page.goto('/#/settings');
    await page.getByRole('button', { name: 'O nas' }).click();
    await expect(page.getByRole('heading', { name: 'Skąd nazwa Lubito?' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Szkolenia' })).toHaveAttribute('href', 'https://aitransformation.pl/#szkolenia');
  });

  test('guides can be switched off', async ({ page }) => {
    await skipWizard(page);
    await page.goto('/#/settings');
    const guides = page.getByRole('checkbox', { name: /Pokazuj poradniki/ });
    await expect(guides).toBeChecked();
    await guides.uncheck();
    await page.reload();
    await expect(page.getByRole('checkbox', { name: /Pokazuj poradniki/ })).not.toBeChecked();
  });
});

test.describe('navigation', () => {
  test('Basic hides advanced views, Expert shows them', async ({ page }) => {
    await skipWizard(page);
    const nav = page.getByRole('navigation');
    await expect(nav.getByRole('button', { name: 'Silniki' })).toHaveCount(0);
    await page.getByRole('radio', { name: 'Expert' }).click();
    await expect(nav.getByRole('button', { name: 'Silniki' })).toBeVisible();
    await expect(nav.getByRole('button', { name: 'Serwer' })).toBeVisible();
  });

  test('every view opens from the rail', async ({ page }) => {
    await skipWizard(page);
    for (const id of VIEWS) {
      await page.goto(`/#/${id}`);
      await expect(page.getByRole('main')).not.toBeEmpty();
      await expect(page.getByRole('main').getByRole('heading').first()).toBeVisible();
    }
  });

  test('the skip link moves focus to the content', async ({ page }) => {
    await skipWizard(page);
    await page.reload(); // keyboard navigation starts at the top of a fresh page
    await page.keyboard.press('Tab');
    await page.keyboard.press('Enter');
    await expect(page.locator('#main')).toBeFocused();
  });

  test('the command palette opens with Ctrl+K and closes with Escape', async ({ page }) => {
    await skipWizard(page);
    await page.keyboard.press('Control+k');
    const palette = page.getByRole('dialog');
    await expect(palette).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(palette).toHaveCount(0);
  });
});

test.describe('states', () => {
  test('empty views explain the next step', async ({ page }) => {
    await skipWizard(page);
    await page.goto('/#/gallery');
    await expect(page.getByText('Tu pojawią się Twoje wyniki')).toBeVisible();
    await page.goto('/#/tools');
    await expect(page.getByText('Nie masz jeszcze serwerów narzędzi.')).toBeVisible();
  });

  test('updates are explained in the settings', async ({ page }) => {
    await skipWizard(page);
    await page.goto('/#/settings');
    await expect(page.getByRole('checkbox', { name: 'Sprawdzaj nowe wersje przy starcie' })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Sprawdź teraz' })).toBeVisible();
  });
});

test.describe('MCP programs (ADR 0034)', () => {
  const rules = ['wcag2a', 'wcag2aa', 'wcag21aa', 'wcag22aa', 'best-practice'];

  test('a new program is asked about, the page behind is blocked, Escape refuses', async ({ page }) => {
    await skipWizard(page);
    await page.evaluate(() => localStorage.setItem('lokalsi.demo-consent', '1'));
    await page.reload();
    const dialog = page.getByRole('alertdialog', { name: /claude-code/ });
    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText('Laptop');
    await expect(page.locator('.shell')).toHaveAttribute('inert', '');
    await expect(dialog.getByRole('heading')).toBeFocused();
    const result = await new AxeBuilder({ page }).withTags(rules).analyze();
    expect(result.violations.map((v) => v.id)).toEqual([]);
    await page.keyboard.press('Escape');
    await expect(dialog).toHaveCount(0);
    await expect(page.locator('.shell')).not.toHaveAttribute('inert', '');
  });

  test('Allow closes the question', async ({ page }) => {
    await skipWizard(page);
    await page.evaluate(() => localStorage.setItem('lokalsi.demo-consent', '1'));
    await page.reload();
    await page.getByRole('alertdialog').getByRole('button', { name: 'Zezwól' }).click();
    await expect(page.getByRole('alertdialog')).toHaveCount(0);
  });

  test('the MCP tab lists programs and lets the user withdraw one', async ({ page }) => {
    await skipWizard(page);
    await page.getByRole('radio', { name: 'Expert' }).click();
    await page.goto('/#/server');
    await page.getByRole('tab', { name: 'MCP' }).click();
    await expect(page.getByRole('heading', { name: 'Dozwolone programy' })).toBeVisible();
    await expect(page.getByText('claude-code')).toBeVisible();
    const result = await new AxeBuilder({ page }).withTags(rules).analyze();
    expect(result.violations.map((v) => v.id)).toEqual([]);
    await page.getByRole('button', { name: 'Cofnij zgodę' }).click();
    await page.getByRole('button', { name: 'Na pewno cofnąć?' }).click();
    await expect(page.getByText('Żaden program jeszcze się nie połączył.')).toBeVisible();
  });
});

test.describe('accessibility (axe, WCAG 2.2 AA)', () => {
  for (const scheme of ['light', 'dark'] as const) {
    test(`no violations in any view, ${scheme} theme`, async ({ page }) => {
      await page.emulateMedia({ colorScheme: scheme });
      await skipWizard(page);
      await page.getByRole('radio', { name: 'Expert' }).click();
      for (const id of [...VIEWS, ...EXPERT_VIEWS]) {
        await page.goto(`/#/${id}`);
        await page.waitForTimeout(1000); // theme and view transitions must finish
        const result = await new AxeBuilder({ page })
          .withTags(['wcag2a', 'wcag2aa', 'wcag21aa', 'wcag22aa', 'best-practice'])
          .analyze();
        const summary = result.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(' ')).join(', ')}`);
        expect(summary, `${scheme}/${id}`).toEqual([]);
      }
    });
  }
});
