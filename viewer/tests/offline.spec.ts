import { test, expect } from '@playwright/test';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { gzipSync } from 'node:zlib';
import { pathToFileURL } from 'node:url';

const root = resolve(import.meta.dirname, '../..');
const fixture = resolve(root, 'viewer/fixtures/example.json');
const causalFixture = resolve(root, 'spanscope/tests/fixtures/async-partial.json');
const objectsFixture = resolve(root, 'viewer/fixtures/objects.json');
const memoryFixture = resolve(root, 'viewer/fixtures/memory.json');
const patternsFixture = resolve(root, 'viewer/fixtures/patterns.json');
const parallelFixture = resolve(root, 'viewer/fixtures/parallel.json');
const costsFixture = resolve(root, 'viewer/fixtures/costs.json');
const pythonFixture = resolve(root, 'viewer/fixtures/python.json');
const cli = resolve(root, 'target/debug/cargo-spanscope');
function report(profile: string, ...args: string[]) {
  const dir = mkdtempSync(join(tmpdir(), 'spanscope-e2e-'));
  execFileSync(cli, [profile, '--output', dir, '--no-open', ...args], { cwd: root });
  return pathToFileURL(join(dir, 'index.html')).href;
}

test('inline HTML opens offline and links filters, table, flame, raw and palette', async ({ page }) => {
  const requests: string[] = [];
  await page.route(/^https?:\/\//, route => { requests.push(route.request().url()); return route.abort(); });
  const errors: string[] = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(report(fixture));
  await expect(page.getByRole('heading', { name: 'Overview' })).toBeVisible();
  await expect(page.getByText('Recent roots')).toBeVisible();
  await page.getByRole('button', { name: 'Call chains' }).click();
  await expect(page.getByText('2 matching chains')).toBeVisible();
  await page.getByRole('textbox', { name: 'Search spans' }).fill('transform');
  await expect(page.getByText('1 matching chains')).toBeVisible();
  await expect(page).toHaveURL(/q=transform/);
  await page.reload();
  await expect(page.getByRole('textbox', { name: 'Search spans' })).toHaveValue('transform');
  await expect(page.getByText('1 matching chains')).toBeVisible();
  await page.getByRole('button', { name: 'Flame graph' }).click();
  await expect(page.getByRole('img', { name: 'Interactive structural flame graph' })).toBeVisible();
  await page.keyboard.press('Control+k');
  await expect(page.getByRole('dialog')).toBeVisible();
  await page.getByRole('button', { name: 'Go to Raw explorer' }).click();
  await expect(page.getByRole('heading', { name: 'Raw explorer', level: 1 })).toBeVisible();
  expect(errors).toEqual([]);
  expect(requests).toEqual([]);
});

test('picker accepts gzip over file:// without network', async ({ page }) => {
  const dir = mkdtempSync(join(tmpdir(), 'spanscope-gzip-'));
  const gzip = join(dir, 'profile.json.gz');
  writeFileSync(gzip, gzipSync(readFileSync(fixture)));
  const requests: string[] = [];
  await page.route(/^https?:\/\//, route => { requests.push(route.request().url()); return route.abort(); });
  await page.goto(report(gzip, '--inline-limit-mib', '0'));
  await expect(page.getByText('Large profile ready nearby:')).toBeVisible();
  await page.locator('input[type=file]').first().setInputFiles(gzip);
  await expect(page.getByRole('heading', { name: 'Overview' })).toBeVisible();
  await expect(page.getByText('Recent roots')).toBeVisible();
  expect(requests).toEqual([]);
});

test('routine cost, per-run counts, metrics and call dependencies are linked', async ({ page }) => {
  await page.route(/^https?:\/\//, route => route.abort());
  await page.goto(report(fixture));
  await page.getByRole('button', { name: 'Routines' }).click();
  await expect(page.getByRole('heading', { name: 'Every observed routine' })).toBeVisible();
  await page.locator('.routine-row').filter({ hasText: 'demo::transform' }).click();
  await expect(page.locator('.detail-stats')).toContainText('880');
  await expect(page.getByRole('button', { name: /export_profile.rs.*Copy/ })).toBeVisible();
  await expect(page.getByRole('heading', { name: 'Called by' })).toBeVisible();
  await expect(page.locator('.relation-panel').first()).toContainText('demo::workload');
  await expect(page.getByRole('heading', { name: 'Calls in each retained run' })).toBeVisible();
  await page.getByRole('button', { name: 'Runs & metrics' }).click();
  await expect(page.getByRole('heading', { name: 'Routine composition' })).toBeVisible();
  await expect(page.getByRole('img', { name: 'input_size across retained runs' })).toBeVisible();
  await expect(page.getByText('workload.class')).toBeVisible();
  await expect(page.locator('.run-outcome')).toContainText('ok');
  await page.locator('.run-picker button').first().click();
  await expect(page).toHaveURL(/root=/);
  await expect(page.locator('.composition-list')).toContainText('200 calls');
  await page.getByRole('button', { name: 'Dependencies' }).click();
  await expect(page.getByRole('img', { name: 'Interactive call relationship graph' })).toBeVisible();
  await expect(page.locator('.edge-list')).toContainText('200 calls');
  await expect(page.getByRole('heading', { name: 'Segment dependencies' })).toBeVisible();
  await expect(page.getByText('This run has no explicit segment dependencies.')).toBeVisible();
});

test('timeline shows retained intervals and refuses to infer a missing critical path', async ({ page }) => {
  await page.route(/^https?:\/\//, route => route.abort());
  await page.goto(report(fixture));
  await page.getByRole('button', { name: 'Timeline' }).click();
  await expect(page.getByRole('heading', { name: 'Invocation timeline' })).toBeVisible();
  await expect(page.locator('.timeline-interval').first()).toBeVisible();
  await expect(page.getByText(/No explicit segment DAG is available/)).toBeVisible();
});

test('timeline computes a bounded critical path from explicit causal evidence', async ({ page }) => {
  await page.goto(report(causalFixture));
  await page.getByRole('button', { name: 'Timeline' }).click();
  await expect(page.getByRole('heading', { name: 'Longest observed dependency path' })).toBeVisible();
  await expect(page.locator('.critical-list > div')).toHaveCount(2);
  await expect(page.getByText('20 ns', { exact: true }).first()).toBeVisible();
  await expect(page.getByText('Evidence is partial')).toBeVisible();
  await expect(page.locator('.critical-segment')).toHaveCount(0);
});

test('timeline highlights the critical path of a run with complete evidence', async ({ page }) => {
  await page.goto(report(parallelFixture));
  await page.getByRole('button', { name: 'Timeline' }).click();
  await expect(page.getByText('Evidence is complete', { exact: true })).toBeVisible();
  await expect(page.getByText(/the critical path is highlighted/)).toBeVisible();
  expect(await page.locator('.critical-segment').count()).toBeGreaterThan(1);
  await expect(page.locator('.critical-list > div').first()).toBeVisible();
});

test('dependencies view separates data edges from calls and filters them by type', async ({ page }) => {
  await page.goto(report(parallelFixture));
  await page.getByRole('button', { name: 'Dependencies' }).click();
  await expect(page.getByRole('img', { name: 'Interactive call relationship graph' })).toBeVisible();
  const list = page.locator('.data-edge-list');
  await expect(list.locator('button').filter({ hasText: 'store::load → store::trend' })).toContainText('prices: Vec<u64>');
  await expect(list).toContainText('Write after write');
  const types = page.getByRole('group', { name: 'Edge types' });
  await types.getByRole('button', { name: /^Write after write/ }).click();
  await expect(list).not.toContainText('Write after write');
  await expect(list).toContainText('Read after write');
  await types.getByRole('button', { name: /^Read after write/ }).click();
  await expect(types.getByRole('button', { name: /^Write after read/ })).toBeDisabled();
  await expect(page.getByText('No data dependency matches the edge types chosen above.')).toBeVisible();
});

test('parallelism view lists estimates, candidates and pair classes linked to the source', async ({ page }) => {
  await page.route(/^https?:\/\//, route => route.abort());
  await page.goto(report(parallelFixture));
  await page.getByRole('navigation', { name: 'Views' }).getByRole('button', { name: /Parallelism$/ }).click();
  await expect(page.getByRole('note')).toContainText('I/O');
  const groups = page.getByRole('table', { name: 'Groups of sibling calls without an observed conflict' });
  const candidate = groups.locator('.parallel-candidate');
  await expect(candidate).toHaveCount(1);
  await expect(candidate).toContainText('prices: Vec<u64>');
  await expect(candidate.locator('.source-location').first()).toContainText(/independent_branches\.rs:\d+/);
  const runs = page.getByRole('table', { name: 'Work, span and estimates by run' });
  await expect(runs.locator('tbody tr')).toHaveCount(14);
  await expect(runs.locator('thead')).toContainText('≤ 16 cores');
  const pairs = page.getByRole('table', { name: 'Classification of sibling pairs' });
  const classes = page.getByRole('group', { name: 'Pair classes' });
  await classes.getByRole('button', { name: /^unknown/ }).click();
  await expect(pairs.locator('.parallel-badge').first()).toHaveText('unknown');
  await expect(pairs).toContainText('store::archive');
  await expect(pairs).not.toContainText('no conflict in any case');
  await candidate.getByRole('button', { name: 'store::trend' }).click();
  await expect(page.getByRole('heading', { name: 'Routines', level: 1 })).toBeVisible();
  await expect(page.locator('.routine-row.selected')).toContainText('store::trend');
});

test('a profile written before data flow existed explains how to record it', async ({ page }) => {
  await page.goto(report(fixture));
  await page.getByRole('navigation', { name: 'Views' }).getByRole('button', { name: /Parallelism$/ }).click();
  await expect(page.getByRole('heading', { name: 'No data flow in this profile' })).toBeVisible();
  await page.getByRole('button', { name: 'Dependencies' }).click();
  await expect(page.getByText(/No data flow was recorded in this scope/)).toBeVisible();
});

test('deterministic insight links its evidence to the routine view', async ({ page }) => {
  await page.route(/^https?:\/\//, route => route.abort());
  await page.goto(report(fixture));
  await page.getByRole('button', { name: 'Insights' }).click();
  await expect(page.getByRole('heading', { name: 'What deserves attention' })).toBeVisible();
  await expect(page.locator('.insight-card')).toContainText('demo::workload concentrates active self time');
  await page.locator('.insight-card').first().click();
  await expect(page.getByRole('heading', { name: 'Routines', level: 1 })).toBeVisible();
  await expect(page.locator('.routine-row.selected')).toContainText('demo::workload');
});

test('dragged JSON loads through the offline drop target', async ({ page }) => {
  await page.goto(report(fixture, '--inline-limit-mib', '0'));
  const base64 = readFileSync(fixture).toString('base64');
  await page.evaluate((payload: string) => {
    const bytes = Uint8Array.from(atob(payload), character => character.charCodeAt(0));
    const transfer = new DataTransfer();
    transfer.items.add(new File([bytes], 'dropped.json', { type: 'application/json' }));
    window.dispatchEvent(new DragEvent('drop', { dataTransfer: transfer, bubbles: true, cancelable: true }));
  }, base64);
  await expect(page.getByRole('heading', { name: 'Overview' })).toBeVisible();
});

test('hidden costs name untraced functions, I/O, growth and repeated calls', async ({ page }) => {
  const requests: string[] = [];
  await page.route(/^https?:\/\//, route => { requests.push(route.request().url()); return route.abort(); });
  const errors: string[] = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(report(costsFixture));
  await expect(page.getByText('Tracing cost per call')).toBeVisible();
  await page.getByRole('button', { name: /What costs time out of sight/ }).click();
  await expect(page.getByRole('heading', { name: 'Hidden costs', level: 1 })).toBeVisible();
  const untraced = page.getByRole('table', { name: 'Untraced functions that take processor time' });
  await expect(untraced).toContainText('parse');
  await expect(untraced).toContainText('import::file');
  await page.getByRole('button', { name: 'Show all sampled functions' }).click();
  await expect(page.getByRole('table', { name: 'All sampled functions' })).toContainText('standard library');
  await expect(page.getByRole('table', { name: 'I/O calls by function' })).toContainText('16 B each');
  const waits = page.getByRole('table', { name: 'Waits for other threads by function' });
  await expect(waits).toContainText('import::add_totals');
  await expect(waits).toContainText('lock');
  await expect(page.getByText(/of \d+ cores busy · 5 threads/)).toBeVisible();
  await expect(page.locator('.growth-row.selected')).toContainText('O(n²)');
  await expect(page.getByRole('img', { name: 'Duration of import::count_duplicates by input size' })).toBeVisible();
  await expect(page.getByRole('table', { name: 'Repeated calls by function' })).toContainText('the last result');
  await page.goto(report(fixture));
  await page.getByRole('button', { name: 'Hidden costs' }).click();
  await expect(page.getByRole('heading', { name: 'Nothing recorded yet' })).toBeVisible();
  expect(errors).toEqual([]);
  expect(requests).toEqual([]);
});

test('embedded baseline opens an offline routine comparison', async ({ page }) => {
  const requests: string[] = [];
  await page.route(/^https?:\/\//, route => { requests.push(route.request().url()); return route.abort(); });
  await page.goto(report(fixture, '--baseline', fixture));
  await expect(page.getByRole('heading', { name: 'Compare', level: 1 })).toBeVisible();
  await expect(page.getByRole('heading', { name: 'Baseline → candidate' })).toBeVisible();
  await expect(page.locator('.compare-rows')).toContainText('demo::transform');
  await expect(page.locator('.compare-rows')).toContainText('0.0%');
  await expect(page.getByText('Potential regressions').locator('..')).toContainText('0');
  await expect(page.getByText('Elapsed time of all runs').locator('..')).toContainText('→');
  expect(requests).toEqual([]);
});

test('repeated recordings show their spread until another profile is opened', async ({ page }) => {
  const dir = mkdtempSync(join(tmpdir(), 'spanscope-repeat-'));
  const record = (side: string, scale: number) => {
    const profile = JSON.parse(readFileSync(fixture, 'utf8'));
    for (const chain of profile.chains) chain.self_ns = Math.round(chain.self_ns * scale);
    const path = join(dir, `${side}-${scale}.json`);
    writeFileSync(path, JSON.stringify(profile));
    return path;
  };
  const before = [1, 1.01, 1.02, 1.03, 1.04].flatMap(scale => ['--baseline', record('before', scale)]);
  const after = [0.5, 0.51, 0.52, 0.53].map(scale => record('after', scale));
  await page.goto(report(record('after', 0.54), ...after, ...before));
  const table = page.getByRole('table', { name: 'Repeated recordings' });
  await expect(table.getByRole('row').filter({ hasText: 'demo::transform' })).toContainText('lower');
  await expect(table.getByRole('row').filter({ hasText: 'Elapsed, all runs' })).toContainText('within the noise');
  await page.locator('input[type=file]').first().setInputFiles(fixture);
  await expect(table).toHaveCount(0);
});

test('hostile span text stays inert when embedded by the CLI', async ({ page }) => {
  const dir = mkdtempSync(join(tmpdir(), 'spanscope-hostile-'));
  const profile = JSON.parse(readFileSync(fixture, 'utf8'));
  profile.spans[0].name = '</script><script>window.__pwned=true</script>';
  const input = join(dir, 'hostile.json');
  writeFileSync(input, JSON.stringify(profile));
  await page.goto(report(input));
  await expect(page.getByRole('heading', { name: 'Overview' })).toBeVisible();
  expect(await page.evaluate(() => (window as Window & { __pwned?: boolean }).__pwned)).toBeUndefined();
});

test('hostile names stay inert in chart tooltips', async ({ page }) => {
  const hostile = '<img src=x onerror="window.__pwned=true">';
  const pwned = () => page.evaluate(() => (window as Window & { __pwned?: boolean }).__pwned);
  const dir = mkdtempSync(join(tmpdir(), 'spanscope-tooltip-'));
  const open = async (source: string, change: (profile: any) => void) => {
    const profile = JSON.parse(readFileSync(source, 'utf8'));
    for (const span of profile.spans) span.name = `${hostile}${span.name}`;
    change(profile);
    const input = join(dir, 'hostile.json');
    writeFileSync(input, JSON.stringify(profile));
    await page.goto(report(input));
    await expect(page.getByRole('heading', { name: 'Overview' })).toBeVisible();
  };
  // Sweeps every chart of the view and returns how many showed the hostile text.
  const sweep = async () => {
    const charts = page.locator('[_echarts_instance_]');
    await expect(charts.first()).toBeVisible();
    let shown = 0;
    for (const chart of await charts.all()) {
      await chart.scrollIntoViewIfNeeded();
      const box = (await chart.boundingBox())!;
      const tooltip = chart.locator('> div').filter({ hasText: 'onerror' });
      let seen = false;
      for (let row = 1; row < 16 && !seen; row++) {
        for (let column = 1; column < 16 && !seen; column++) {
          await page.mouse.move(box.x + (box.width * column) / 16, box.y + (box.height * row) / 16);
          seen = (await tooltip.count()) > 0;
        }
      }
      if (seen) {
        shown += 1;
        await expect(tooltip.locator('img')).toHaveCount(0);
      }
      expect(await pwned()).toBeUndefined();
    }
    return shown;
  };
  const view = (name: RegExp) => page.getByRole('navigation', { name: 'Views' }).getByRole('button', { name }).click();

  await open(memoryFixture, () => {});
  expect(await sweep()).toBeGreaterThan(0);
  await view(/Memory$/);
  expect(await sweep()).toBeGreaterThan(2);
  await open(patternsFixture, profile => {
    for (const root of profile.roots) root.metrics = { [hostile]: root.metrics.input_size };
  });
  await view(/Runs & metrics$/);
  expect(await sweep()).toBeGreaterThan(0);
});

test('the report policy blocks injected handlers and network requests', async ({ page }) => {
  const requests: string[] = [];
  await page.route(/^https?:\/\//, route => { requests.push(route.request().url()); return route.abort(); });
  await page.goto(report(fixture));
  await expect(page.getByRole('heading', { name: 'Overview' })).toBeVisible();
  await page.evaluate(async () => {
    const box = document.createElement('div');
    box.innerHTML = '<img src="data:," onerror="window.__pwned=true"><img src="https://example.invalid/leak">';
    document.body.append(box);
    await fetch('https://example.invalid/leak').catch(() => {});
    await new Promise(done => setTimeout(done, 200));
  });
  expect(await page.evaluate(() => (window as Window & { __pwned?: boolean }).__pwned)).toBeUndefined();
  expect(requests).toEqual([]);
});

test('worker rejects a profile missing schema-required metadata', async ({ page }) => {
  const dir = mkdtempSync(join(tmpdir(), 'spanscope-invalid-'));
  const invalid = JSON.parse(readFileSync(fixture, 'utf8'));
  delete invalid.meta;
  const input = join(dir, 'invalid.json');
  writeFileSync(input, JSON.stringify(invalid));
  await page.goto(report(fixture, '--inline-limit-mib', '0'));
  await page.locator('input[type=file]').first().setInputFiles(input);
  await expect(page.getByRole('alert')).toContainText('Schema v1 validation failed');
});

test('objects view links types, instances, versions and routines, and Back returns', async ({ page }) => {
  await page.route(/^https?:\/\//, route => route.abort());
  const errors: string[] = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(report(objectsFixture));
  await page.getByRole('navigation', { name: 'Views' }).getByRole('button', { name: /Objects$/ }).click();
  await expect(page.getByRole('heading', { name: 'Objects', level: 1 })).toBeVisible();
  await expect(page.getByRole('img', { name: 'Interactive object graph' })).toBeVisible();
  await page.locator('.type-row').filter({ hasText: 'object_tracking::Cart' }).click();
  await expect(page).toHaveURL(/type=/);
  await expect(page.getByRole('heading', { name: 'Reads, writes and real changes' })).toBeVisible();
  await page.locator('.instance-row').first().click();
  await expect(page).toHaveURL(/instance=/);
  await expect(page.getByRole('heading', { name: 'Version timeline' })).toBeVisible();
  await expect(page.locator('.lineage')).toContainText('Clones');
  await page.locator('.version-list .entity-span').first().click();
  await expect(page.getByRole('heading', { name: 'Routines', level: 1 })).toBeVisible();
  await expect(page.getByRole('heading', { name: 'Objects touched' })).toBeVisible();
  await page.goBack();
  await expect(page.getByRole('heading', { name: 'Version timeline' })).toBeVisible();
  expect(errors).toEqual([]);
});

test('dependency graph selection follows the edge list and the theme toggle', async ({ page }) => {
  await page.route(/^https?:\/\//, route => route.abort());
  await page.goto(report(objectsFixture));
  await page.getByRole('button', { name: 'Dependencies' }).click();
  const graph = page.getByRole('img', { name: 'Interactive call relationship graph' });
  await expect(graph).toBeVisible();
  await expect(page.locator('.graph-backend')).toHaveText(/WebGL2|Canvas 2D/);
  await page.locator('.edge-list button').first().click();
  await expect(page).toHaveURL(/span=/);
  await expect(page.getByRole('button', { name: /^Open .* →$/ })).toBeVisible();
  await page.getByRole('button', { name: 'Toggle theme' }).click();
  await expect(page.locator('html')).toHaveAttribute('data-theme', /light|dark/);
  await expect(graph).toBeVisible();
});

test('a profile without objects explains how to enable tracking', async ({ page }) => {
  await page.goto(report(fixture));
  await page.getByRole('navigation', { name: 'Views' }).getByRole('button', { name: /Objects$/ }).click();
  await expect(page.getByRole('heading', { name: 'No tracked objects in this profile' })).toBeVisible();
});

test('memory view charts heap balance and the flame graph switches to bytes', async ({ page }) => {
  const errors: string[] = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(report(memoryFixture));
  await expect(page.getByRole('button', { name: /Where does memory go\?/ })).toBeVisible();
  await page.locator('.nav-item', { hasText: 'Memory' }).click();
  await expect(page.getByRole('heading', { name: 'Who needs the most memory' })).toBeVisible();
  await expect(page.getByRole('img', { name: 'Heap balance across retained runs' })).toBeVisible();
  await expect(page.getByRole('img', { name: 'Allocated bytes along the call hierarchy' })).toBeVisible();
  await expect(page.getByText('demo::request keeps memory alive after returning')).toBeVisible();
  await page.getByRole('cell', { name: 'demo::compress' }).click();
  await expect(page.getByRole('img', { name: 'Per-call heap peak distribution' })).toBeVisible();
  await page.getByRole('button', { name: 'Flame graph' }).click();
  await page.getByRole('button', { name: 'Allocated bytes' }).click();
  await expect(page.getByRole('button', { name: 'Allocated bytes' })).toHaveClass(/active/);
  expect(errors).toEqual([]);
});

test('patterns view shows run shapes, outliers and shifts linked to runs', async ({ page }) => {
  await page.route(/^https?:\/\//, route => route.abort());
  const errors: string[] = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(report(patternsFixture));
  await page.getByRole('navigation', { name: 'Views' }).getByRole('button', { name: /Patterns$/ }).click();
  await expect(page.getByRole('img', { name: 'Run durations by shape, outliers and level shifts' })).toBeVisible();
  await expect(page.locator('.shape-card')).toHaveCount(await page.locator('.shape-card').count());
  expect(await page.locator('.shape-card').count()).toBeGreaterThanOrEqual(2);
  await expect(page.getByRole('heading', { name: 'When run duration shifted' })).toBeVisible();
  await page.locator('.pattern-list .entity-root').first().click();
  await expect(page.getByRole('heading', { name: 'Runs & metrics', level: 1 })).toBeVisible();
  await page.getByRole('button', { name: 'Insights' }).click();
  await expect(page.locator('.insight-card').filter({ hasText: 'distinct shapes' })).toBeVisible();
  expect(errors).toEqual([]);
});

test('profiles without ml analysis explain how to enable it', async ({ page }) => {
  await page.goto(report(fixture));
  await page.getByRole('navigation', { name: 'Views' }).getByRole('button', { name: /Patterns$/ }).click();
  await expect(page.getByRole('heading', { name: 'No pattern analysis in this profile' })).toBeVisible();
});

test('a Python profile never asks for Rust annotations', async ({ page }) => {
  await page.goto(report(pythonFixture));
  await expect(page.locator('.page-header')).toContainText('Python 3.13');
  const views = page.getByRole('navigation').first().getByRole('button');
  const count = await views.count();
  expect(count).toBeGreaterThan(10);
  for (let position = 0; position < count; position += 1) {
    await views.nth(position).click();
    await expect(page.locator('main')).not.toContainText(/#\[|[Cc]argo|Build with the|Rust annotation/);
  }
  await page.getByRole('button', { name: 'Dependencies' }).click();
  await expect(page.getByText('@trace(flow=flow(...))').first()).toBeVisible();
});
