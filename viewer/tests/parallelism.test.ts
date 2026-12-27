import { describe, expect, it } from 'vitest';
import asyncFixture from '../../spanscope/tests/fixtures/async-partial.json';
import fixture from '../fixtures/example.json';
import parallelFixture from '../fixtures/parallel.json';
import { dependencyModel, EDGE } from '../src/graph/models';
import { buildCriticalPath, spanName, validateAndIndex } from '../src/model';
import { edgeEvidence, isWeak, shortType, summarizeDataFlow, type DataEdge } from '../src/model/flow';
import { parseParallelism } from '../src/model/parallelism';

const index = validateAndIndex(parallelFixture);
const old = validateAndIndex(fixture);

describe('parallelism section', () => {
  const data = parseParallelism(index)!;
  it('reads runs, groups and pairs', () => {
    expect(data.roots).toHaveLength(index.profile.roots.length);
    for (const root of data.roots) {
      expect(root.t1Ns).toBeGreaterThanOrEqual(root.tInfNs);
      expect([...root.byCores.keys()]).toEqual(data.cores);
      for (const { durationNs } of root.byCores.values()) expect(durationNs).toBeGreaterThanOrEqual(root.tInfNs);
    }
    const candidates = data.groups.filter(group => group.candidate);
    expect(candidates).toHaveLength(1);
    expect(candidates[0].members.map(member => member.name)).toEqual(expect.arrayContaining(['store::spread', 'store::trend']));
    expect(candidates[0].members.every(member => member.file.endsWith('.rs') && member.line > 0)).toBe(true);
    expect(candidates[0].shared[0].name).toBe('prices');
    expect(data.pairs.filter(pair => pair.class === 'conflict').every(pair => pair.conflicts.length > 0)).toBe(true);
  });
  it('never reads an unfamiliar class as independent', () => {
    const profile = structuredClone(parallelFixture) as unknown as { analysis: { sections: { parallelism: { data: { pairs: { class: string }[] } } } } };
    profile.analysis.sections.parallelism.data.pairs[0].class = 'something_else';
    expect(parseParallelism(validateAndIndex(profile))!.pairs[0].class).toBe('unknown');
  });
  it('keeps the doubts of a probable group', () => {
    const profile = structuredClone(parallelFixture) as unknown as { analysis: { sections: { parallelism: { data: { pairs: { class: string }[]; groups: Record<string, unknown>[] } } } } };
    const section = profile.analysis.sections.parallelism.data;
    section.pairs[0].class = 'likely_independent';
    Object.assign(section.groups[0], { class: 'likely_independent', doubtful_cases: 1, doubtful_of: 432 });
    const parsed = parseParallelism(validateAndIndex(profile))!;
    expect(parsed.pairs[0].class).toBe('likely_independent');
    expect(parsed.groups[0]).toMatchObject({ doubtfulCases: 1, doubtfulOf: 432 });
    expect(data.groups[0].doubtfulCases).toBe(0);
  });
  it('survives malformed section data', () => {
    const profile = structuredClone(parallelFixture) as unknown as { analysis: { sections: { parallelism: { data: unknown } } } };
    profile.analysis.sections.parallelism.data = { roots: [null], groups: 'x', pairs: [{}] };
    const parsed = parseParallelism(validateAndIndex(profile))!;
    expect(parsed.groups).toEqual([]);
    expect(parsed.pairs[0].class).toBe('unknown');
  });
  it('is absent in earlier profiles', () => {
    expect(parseParallelism(old)).toBeNull();
    expect(summarizeDataFlow(old, null)).toMatchObject({ recorded: 0, edges: [] });
  });
});

describe('data edges', () => {
  const flow = summarizeDataFlow(index, null);
  const find = (from: string, to: string) => flow.edges.filter(edge => spanName(index, edge.from) === from && spanName(index, edge.to) === to);
  it('sums the dependencies of all runs by routine and kind', () => {
    const total = index.profile.roots.reduce((sum, root) => sum + root.execution.flow!.dependencies.length, 0);
    expect(flow.edges.reduce((sum, edge) => sum + edge.count, 0)).toBe(total);
    expect(find('store::load', 'store::trend')).toMatchObject([{ kind: 'read_after_write', runs: 14, values: ['prices: Vec<u64>'] }]);
    expect(find('store::spread', 'store::trend')).toEqual([]);
    const ledger = find('ledger::record_sales', 'ledger::apply_fees').map(edge => edge.kind);
    expect(ledger).toContain('write_after_write');
  });
  it('limits the summary to the selected run', () => {
    const uid = index.profile.roots[0].uid;
    const one = summarizeDataFlow(index, uid);
    expect(one.runs).toBe(1);
    expect(one.edges.every(edge => edge.runs === 1)).toBe(true);
  });
  it('tells weak and approximate evidence apart', () => {
    const edge: DataEdge = { from: 0, to: 1, kind: 'read_after_write', count: 2, weak: 1, approximate: 2, runs: 1, values: [] };
    expect(isWeak(edge)).toBe(false);
    expect(edgeEvidence(edge)).toBe('approximate, by address');
    expect(edgeEvidence({ ...edge, weak: 2 })).toBe('weak match only');
  });
  it('shortens types inside generics', () => {
    expect(shortType('alloc::vec::Vec<app::Row>')).toBe('Vec<Row>');
    expect(shortType('&[u8]')).toBe('&[u8]');
  });
  it('draws data edges apart from calls without moving the nodes', () => {
    const calls = dependencyModel(index, index.routines, flow.edges, { calls: true, data: [] });
    const both = dependencyModel(index, index.routines, flow.edges);
    const data = dependencyModel(index, index.routines, flow.edges, { calls: false, data: flow.edges });
    expect(new Set(calls.edgeKind)).toEqual(new Set([EDGE.call]));
    expect(both.edgeKind.length).toBe(calls.edgeKind.length + data.edgeKind.length);
    expect([...data.edgeKind]).not.toContain(EDGE.call);
    expect([...data.edgeKind]).toContain(EDGE.writeAfterWrite);
    expect(data.scene.nodeX).toEqual(calls.scene.nodeX);
    const y = (name: string) => both.scene.nodeY[index.routines.findIndex(row => spanName(index, row.spanId) === name)];
    expect(y('store::load')).toBeLessThan(y('store::trend'));
    expect(y('store::trend')).toBe(y('store::spread'));
    expect(y('store::trend')).toBeLessThan(y('store::summary'));
  });
});

describe('critical path evidence', () => {
  it('is complete only for complete runs', () => {
    expect(buildCriticalPath(index.profile.roots[0])!.complete).toBe(true);
    expect(buildCriticalPath(validateAndIndex(asyncFixture).profile.roots[0])!.complete).toBe(false);
  });
  it('matches the longest path and stays fast on long runs', () => {
    const count = 40_000;
    const run = structuredClone(index.profile.roots[0]);
    run.execution.segments = Array.from({ length: count }, (_, id) => ({ id, invocation: 0, thread: 0, t_start_ns: id * 10, t_end_ns: id * 10 + 10 }));
    run.execution.dependencies = Array.from({ length: count - 1 }, (_, id) => ({ from: 0, to: id + 1, kind: 'spawn' as const }));
    const started = performance.now();
    expect(buildCriticalPath(run)!.segmentIds).toEqual([0, 1]);
    expect(performance.now() - started).toBeLessThan(2_000);
  });
});
