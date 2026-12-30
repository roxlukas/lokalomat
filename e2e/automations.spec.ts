import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';

// The Expert canvas of automations (ADR 0057): the same graph as the list,
// drawn as nodes and wires. Runs against the mock backend.

async function openTemplate(page: Page, name: string) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.goto('/');
  await page.getByRole('button', { name: 'Pomiń kreator' }).click();
  await page.getByRole('radio', { name: 'Expert' }).click();
  await page.goto('/#/pipelines');
  await page.getByRole('button', { name: new RegExp(name) }).click();
}

const nodes = (page: Page) => page.locator('.svelte-flow__node');
const edges = (page: Page) => page.locator('.svelte-flow__edge');

test.describe('automation canvas', () => {
  test('shows the template as nodes and wires, and the list shows the same steps', async ({ page }) => {
    await openTemplate(page, 'Tekst → ilustracja');
    await expect(page.getByRole('button', { name: 'Schemat' })).toHaveAttribute('aria-pressed', 'true');
    await expect(nodes(page)).toHaveCount(5);
    await expect(edges(page)).toHaveCount(4);
    await page.getByRole('button', { name: 'Lista' }).click();
    await expect(nodes(page)).toHaveCount(0);
    await expect(page.locator('.steps > li')).toHaveCount(5);
  });

  test('a clicked node opens its settings, a new node is added and wired, Delete removes it', async ({ page }) => {
    await openTemplate(page, 'Tekst → ilustracja');
    const panel = page.getByRole('complementary', { name: 'Ustawienia kroku' });
    await expect(panel).toContainText('Kliknij krok');
    await page.locator('.svelte-flow__node[data-id="s2"]').click();
    await expect(panel.locator('select').first()).toBeVisible();

    // add a speech node from the toolbar; it is selected and unwired
    await page.locator('#canvas-kind').selectOption({ label: 'Głos' });
    await page.getByRole('button', { name: 'Dodaj krok' }).click();
    await expect(nodes(page)).toHaveCount(6);
    const added = page.locator('.svelte-flow__node[data-id="n1"]');
    await expect(added).toBeVisible();
    await expect(added).toContainText('Wybierz, skąd');

    // wire the first chat's output into the new node's text input
    const from = page.locator('.svelte-flow__node[data-id="s1"] .svelte-flow__handle.source');
    const into = added.locator('.svelte-flow__handle.target').first();
    await from.dragTo(into);
    await expect(edges(page)).toHaveCount(5);
    await expect(added).not.toContainText('Wybierz, skąd');

    // an image output does not fit a text input: no wire
    const image = page.locator('.svelte-flow__node[data-id="s2"]').locator('.svelte-flow__handle.source');
    await image.dragTo(into);
    await expect(edges(page)).toHaveCount(5);

    await added.click();
    await page.keyboard.press('Delete');
    await expect(nodes(page)).toHaveCount(5);
    await expect(edges(page)).toHaveCount(4);
  });

  test('right-click on the canvas offers new steps', async ({ page }) => {
    await openTemplate(page, 'Tekst → ilustracja');
    await page.locator('.svelte-flow__pane').click({ button: 'right', position: { x: 60, y: 40 } });
    const menu = page.getByRole('menu');
    await expect(menu).toBeVisible();
    await menu.getByRole('menuitem', { name: 'Decyzja' }).click();
    await expect(menu).toHaveCount(0);
    await expect(nodes(page)).toHaveCount(6);
  });

  test('the menu stays inside the canvas near its corner, and a new step is in view', async ({ page }) => {
    await openTemplate(page, 'Tekst → ilustracja');
    const pane = page.locator('.svelte-flow__pane');
    const box = (await page.locator('.canvas').boundingBox())!;
    await pane.click({ button: 'right', position: { x: box.width - 20, y: box.height - 20 } });
    const menu = (await page.getByRole('menu').boundingBox())!;
    expect(menu.x + menu.width).toBeLessThanOrEqual(box.x + box.width + 1);
    expect(menu.y + menu.height).toBeLessThanOrEqual(box.y + box.height + 1);
    await page.keyboard.press('Escape');
    // added from the toolbar three times: free spots go down, the canvas follows
    for (let i = 0; i < 3; i++) await page.getByRole('button', { name: 'Dodaj krok' }).click();
    const added = (await page.locator('.svelte-flow__node[data-id="n3"]').boundingBox())!;
    expect(added.y).toBeGreaterThanOrEqual(box.y - 1);
    expect(added.y + added.height).toBeLessThanOrEqual(box.y + box.height + 1);
  });

  test('the open canvas has no accessibility problems', async ({ page }) => {
    await openTemplate(page, 'Tekst → ilustracja');
    await page.locator('.svelte-flow__node[data-id="s1"]').click();
    await page.waitForTimeout(500);
    const result = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21aa', 'wcag22aa', 'best-practice']).analyze();
    expect(result.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(' ')).join(', ')}`)).toEqual([]);
  });
});
