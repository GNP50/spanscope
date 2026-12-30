import { test, expect, type Page } from '@playwright/test';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { gzipSync } from 'node:zlib';
import { pathToFileURL } from 'node:url';

const root = resolve(import.meta.dirname, '../..');
const cli = resolve(root, 'target/debug/cargo-spanscope');
const fixture = (name: string) => JSON.parse(readFileSync(resolve(root, `viewer/fixtures/${name}.json`), 'utf8'));
const HOSTILE = '<img src=x onerror="window.__pwned=1">';

/** Writes a delivery with two projects and one broken profile, and returns its page. */
function catalog(): string {
  const dir = mkdtempSync(join(tmpdir(), 'spanscope-catalog-'));
  const write = (path: string, contents: string | Buffer) => {
    mkdirSync(dirname(join(dir, path)), { recursive: true });
    writeFileSync(join(dir, path), contents);
  };
  const profile = (path: string, value: unknown) => write(path, gzipSync(JSON.stringify(value)));
  const slow = fixture('example');
  const fast = fixture('example');
  for (const run of fast.roots) run.duration_ns = Math.floor(run.duration_ns / 2);
  const idle = fixture('costs');
  idle.roots = [];
  write('in/uno/manifest.json', JSON.stringify({
    progetto: 'Primo', sistema: { cpu: 'A' },
    profili: [{ caso: 'veloce', prima: 'p/x-prima.json.gz', dopo: 'p/x-dopo.json.gz' }, { caso: HOSTILE, profilo: 'p/x-dopo.json.gz' }],
  }));
  profile('in/uno/p/x-prima.json.gz', slow);
  profile('in/uno/p/x-dopo.json.gz', fast);
  write('in/due/manifest.json', JSON.stringify({
    progetto: 'Secondo', sistema: { cpu: 'B' },
    profili: [{ caso: 'fermo', prima: 'idle.json.gz', dopo: 'costs.json.gz' }, { caso: 'rotto', profilo: 'broken.json' }],
  }));
  profile('in/due/idle.json.gz', idle);
  profile('in/due/costs.json.gz', fixture('costs'));
  write('in/due/broken.json', '{');
  execFileSync(cli, ['catalog', join(dir, 'in'), '--output', join(dir, 'out'), '--no-open'], { cwd: root, stdio: 'pipe' });
  return pathToFileURL(join(dir, 'out/index.html')).href;
}

let address: string;
let problems: string[];
test.beforeAll(() => { address = catalog(); });
test.beforeEach(async ({ page }) => {
  problems = [];
  page.on('pageerror', error => problems.push(error.message));
  page.on('console', message => { if (message.type() === 'error') problems.push(message.text()); });
  await page.route(/^https?:\/\//, route => { problems.push(route.request().url()); return route.abort(); });
});
test.afterEach(() => { expect(problems).toEqual([]); });

const rows = (page: Page) => page.locator('table.cases tbody tr');

test('the list opens offline, sorts, searches and filters', async ({ page }) => {
  await page.goto(address);
  await expect(page.getByText('2 projects, 4 cases')).toBeVisible();
  await expect(rows(page)).toHaveCount(4);
  await expect(rows(page).filter({ hasText: 'veloce' })).toContainText('−');
  // No runs before, so no time and no change.
  await expect(rows(page).filter({ hasText: 'fermo' }).getByText('n/d')).toHaveCount(2);
  await expect(page.locator('.problems')).toContainText('due/broken.json');
  // Names are text.
  await expect(rows(page).filter({ hasText: HOSTILE })).toHaveCount(1);
  expect(await page.evaluate(() => '__pwned' in window)).toBe(false);

  await page.getByRole('button', { name: 'Case', exact: true }).click();
  await expect(page.getByRole('columnheader', { name: 'Case' })).toHaveAttribute('aria-sort', 'ascending');
  await page.getByRole('searchbox').fill('fermo');
  await expect(rows(page)).toHaveCount(1);
  await expect(page.getByRole('status')).toHaveText('1 of 4 cases');
  await page.getByRole('searchbox').fill('');
  await page.getByRole('combobox', { name: 'Project' }).selectOption('Primo');
  await expect(rows(page)).toHaveCount(2);
});

test('a row leads to the report with its baseline, and Back to the same list', async ({ page }) => {
  await page.goto(address);
  await page.getByRole('searchbox').fill('veloce');
  await page.getByRole('link', { name: 'veloce' }).click();
  await expect(page).toHaveTitle('veloce · Primo — spanscope');
  await expect(page.getByRole('heading', { name: 'Compare', level: 1 })).toBeVisible();
  await expect(page.getByText('Elapsed time of all runs')).toBeVisible();
  // The report adds entries of its own.
  while (!page.url().includes('index.html')) await page.goBack();
  await expect(page.getByRole('searchbox')).toHaveValue('veloce');
  await expect(rows(page)).toHaveCount(1);
});

test('cases of different projects are compared side by side', async ({ page }) => {
  await page.goto(address);
  const button = page.getByRole('button', { name: /^Compare cases/ });
  await expect(button).toBeDisabled();
  await page.getByRole('checkbox', { name: 'Compare veloce of Primo' }).check();
  await expect(button).toBeDisabled();
  await page.getByRole('checkbox', { name: 'Compare fermo of Secondo' }).check();
  await button.click();
  await expect(page.getByRole('heading', { name: 'Compare cases' })).toBeVisible();
  const note = page.getByRole('note');
  await expect(note).toContainText('different projects');
  await expect(note).toContainText('sistema, cpu: A and B');
  const line = (name: string) => page.getByRole('row', { name });
  await expect(line('Change of the elapsed time').locator('td').nth(0)).toContainText('−');
  await expect(line('Change of the elapsed time').locator('td').nth(1)).toHaveText('n/d');
  await expect(line('Take care')).toContainText('runs before');
  await expect(line('Most self time').locator('td').nth(0)).toContainText('demo::transform');
  await expect(line('Insights').locator('td').nth(1).locator('summary').first()).toBeVisible();

  // The comparison has an address, and Back closes it.
  await page.reload();
  await expect(page.getByRole('heading', { name: 'Compare cases' })).toBeVisible();
  await page.goBack();
  await expect(rows(page)).toHaveCount(4);
  await expect(page.getByRole('checkbox', { name: 'Compare veloce of Primo' })).toBeChecked();
  await page.goForward();
  await page.getByRole('button', { name: 'Remove fermo of Secondo' }).click();
  await expect(page.getByRole('note')).not.toContainText('different projects');
});
