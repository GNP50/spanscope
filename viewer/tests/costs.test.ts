import { describe, expect, it } from 'vitest';
import costsFixture from '../fixtures/costs.json';
import fixture from '../fixtures/example.json';
import { spanName, validateAndIndex } from '../src/model';
import { growthCurve, hasCosts, isThreadWait, parseCosts } from '../src/model/costs';

const index = validateAndIndex(costsFixture);
const costs = parseCosts(index);
const name = (span: number) => spanName(index, span);

describe('hidden costs', () => {
  it('reads the untraced functions and where their time hides', () => {
    const { suggestions, functions, samples } = costs.sampling!;
    expect(suggestions[0]).toMatchObject({ name: 'parse', file: 'spanscope/examples/hidden_costs.rs' });
    expect(name(suggestions[0].under[0].span)).toBe('import::file');
    expect(functions.every(item => item.ownSamples <= item.inclusiveSamples && item.inclusiveSamples <= samples)).toBe(true);
  });
  it('reads the I/O calls of each function', () => {
    const reader = costs.io!.functions.find(item => name(item.span) === 'import::read_rows')!;
    const read = reader.operations.find(item => item.name === 'read')!;
    expect(read.bytes / read.calls).toBeLessThanOrEqual(16);
    const root = costs.io!.functions.find(item => name(item.span) === 'import::file')!;
    expect(root.inclusiveCalls).toBeGreaterThanOrEqual(reader.calls);
  });
  it('tells waits for other threads from I/O', () => {
    const worker = costs.io!.functions.find(item => name(item.span) === 'import::add_totals')!;
    expect(worker.operations.map(item => item.name)).toEqual(['lock']);
    expect(worker.operations.every(isThreadWait)).toBe(true);
    const reader = costs.io!.functions.find(item => name(item.span) === 'import::read_rows')!;
    expect(reader.operations.some(isThreadWait)).toBe(false);
    expect(costs.cores!.threads).toBe(5);
    expect(costs.cores!.average).toBeLessThan(2);
  });
  it('draws the chosen model through the observed durations', () => {
    const [growth] = costs.growth!.functions;
    expect(growth.model).toBe('O(n²)');
    const curve = growthCurve(growth);
    const last = growth.points[growth.points.length - 1];
    expect(curve[curve.length - 1][0]).toBe(last.size);
    expect(curve[curve.length - 1][1] / last.meanNs).toBeCloseTo(1, 0);
    expect(growthCurve({ ...growth, model: 'O(n!)' })).toEqual([]);
    expect(growthCurve({ ...growth, model: null })).toEqual([]);
  });
  it('lists the probed functions', () => {
    expect(costs.probes.map(probe => name(Number(probe.span)))).toEqual(['import::region_rate']);
    expect(costs.probes[0].top_args![0].value).toBe('3');
  });
  it('survives earlier and malformed profiles', () => {
    const old = validateAndIndex(fixture);
    expect(hasCosts(old)).toBe(false);
    expect(parseCosts(old)).toEqual({ cores: null, sampling: null, io: null, growth: null, probes: [] });
    const broken = structuredClone(costsFixture) as unknown as { analysis: { sections: Record<string, { data: unknown }> } };
    broken.analysis.sections.sampling.data = { suggestions: [null, 3] };
    broken.analysis.sections.io.data = 'x';
    broken.analysis.sections.growth.data = { functions: [{}] };
    const parsed = parseCosts(validateAndIndex(broken));
    expect(parsed.sampling!.suggestions).toHaveLength(2);
    expect(parsed.io!.functions).toEqual([]);
    expect(growthCurve(parsed.growth!.functions[0])).toEqual([]);
  });
});
