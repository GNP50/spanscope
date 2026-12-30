import { describe, expect, it } from 'vitest';
import { change, missing, parseCatalog, select, type Filter } from '../src/catalog/data';
import { caveats, differences, unknown } from '../src/catalog/differences';
import { hashFromState, stateFromHash, type State } from '../src/catalog/state';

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
    const state: State = { query: 'a&b #', project: 'Città', sort: 'after', descending: true, picked: [3, 1], comparing: true };
    expect(stateFromHash(hashFromState(state))).toEqual(state);
    expect(stateFromHash('#sort=constructor&cases=2,x,2,-1')).toEqual({ ...all, picked: [2], comparing: false });
  });
});

describe('comparison of cases', () => {
  const build = (level: string) => ({ debug_assertions: false, target_features: [], options: [{ values: { 'opt-level': level }, functions: 1 }] });
  const recorded = (changes: object) => ({ ...side(100), host: { os: 'linux', arch: 'x86_64' }, build: build('3'), ...changes });
  const { cases } = parseCatalog(JSON.stringify({
    projects: [{ name: 'A', system: { cpu: 'one', cores: 4 } }, { name: 'B', system: { cpu: 'two', cores: 4 } }, { name: 'C' }],
    cases: [
      { project: 0, name: 'a', before: recorded({}), after: recorded({}) },
      { project: 0, name: 'same', before: recorded({ build: build('0'), runs: 2 }), after: recorded({ evicted: true }) },
      { project: 1, name: 'b', after: recorded({ build: build('2'), host: { os: 'macos', arch: 'aarch64' }, runtime: 'Python 3.13' }) },
      { project: 2, name: 'c', after: recorded({ build: null }) },
    ],
  }));

  it('names what differs in build, host, language and sistema', () => {
    expect(differences([cases[0], cases[1]])).toEqual([]);
    expect(differences([cases[0], cases[2]])).toEqual([{
      between: 'A / a and B / b',
      lines: ['build, opt-level: 3 and 2', 'host: linux x86_64 and macos aarch64', 'language: Rust and Python 3.13', 'sistema, cpu: one and two'],
    }]);
  });

  it('says what is not known instead of calling it equal', () => {
    expect(differences([cases[0], cases[3]])).toEqual([]);
    expect(unknown([cases[0], cases[3]])).toEqual([
      'How the program was compiled (build) is not known for C / c.',
      'The machine (sistema) is not known for C / c.',
    ]);
  });

  it('says when before and after are not alike', () => {
    expect(caveats(cases[0])).toEqual([]);
    expect(caveats(cases[1])).toHaveLength(3);
    expect(caveats(cases[2])).toEqual([]);
  });
});
