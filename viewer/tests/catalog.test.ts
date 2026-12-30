import { describe, expect, it } from 'vitest';
import { change, missing, parseCatalog, select, type Filter } from '../src/catalog/data';
import { hashFromState, stateFromHash } from '../src/catalog/state';

const side = (wall_ns: number | null, runs = 1) => ({ wall_ns, runs, functions: 2, started_at: '2026-01-02T03:04:05Z' });
const catalog = parseCatalog(JSON.stringify({
  source: 'all',
  projects: [{ name: 'Alfa', folder: 'one/Alfa' }, { name: 'Beta', folder: 'b' }, { name: 'Alfa', folder: 'two' }],
  cases: [
    { project: 0, name: 'case 10', report: ['casi', 'Alfa', 'a#b.html'], before: side(100), after: side(50) },
    { project: 1, name: 'case 9', report: null, before: side(null, 0), after: side(70) },
    { project: 2, name: 'only', report: ['x'], before: null, after: side(10) },
    { project: 1, name: 'broken', report: ['x'], before: { broken: true }, after: side(200) },
    { project: 1, name: 'slower', report: ['x'], before: side(100), after: side(150) },
  ],
  issues: [{ place: 'p', problem: 'q' }],
}));
const all: Filter = { query: '', project: '', sort: null, descending: false };
const ids = (filter: Partial<Filter>) => select(catalog.cases, { ...all, ...filter }).map(item => item.id);

describe('catalog', () => {
  it('reads what the command wrote', () => {
    expect(catalog.cases[0]).toMatchObject({ project: 'Alfa', folder: 'one/Alfa', repeated: true, href: 'casi/Alfa/a%23b.html' });
    expect(catalog.cases[1]).toMatchObject({ repeated: false, href: null });
  });

  it('gives a change only when both times are known', () => {
    expect(catalog.cases.map(change)).toEqual([-0.5, null, null, null, 0.5]);
    expect(missing(catalog.cases[1])).toContain('no runs');
    expect(missing(catalog.cases[2])).toContain('only one profile');
    expect(missing(catalog.cases[3])).toContain('could not be read');
  });

  it('filters by words and project', () => {
    expect(ids({ query: 'ALFA case' })).toEqual([0]);
    expect(ids({ query: 'two' })).toEqual([2]);
    expect(ids({ project: 'Alfa' })).toEqual([0, 2]);
  });

  it('sorts with the unknown at the end in both directions', () => {
    expect(ids({ sort: 'change' })).toEqual([0, 4, 1, 2, 3]);
    expect(ids({ sort: 'change', descending: true })).toEqual([4, 0, 1, 2, 3]);
    expect(ids({ sort: 'name' })).toEqual([3, 1, 0, 2, 4]);
  });

  it('keeps the list in the address', () => {
    const state: Filter = { query: 'a&b #', project: 'Città', sort: 'after', descending: true };
    expect(stateFromHash(hashFromState(state))).toEqual(state);
    expect(stateFromHash('#sort=constructor')).toEqual(all);
  });
});
