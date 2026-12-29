import { asBigInt, asNumber } from './format';
import type { ExactChain, ExactSpan, ProfileIndex } from './types';
import { runtimeName } from './language';

export interface RoutineMeasurement {
  key: string;
  name: string;
  file: string;
  line: number;
  calls: bigint;
  totalNs: bigint;
  /** Mean inclusive duration of one call. */
  meanNs: bigint;
  selfNs: bigint;
  p99Ns: bigint;
  /** `null` where the runtime of the program did not count it. */
  allocBytes: bigint | null;
}

export interface RoutineComparison {
  key: string;
  name: string;
  file: string;
  line: number;
  baseline: RoutineMeasurement | null;
  candidate: RoutineMeasurement | null;
}

export interface ProfileComparison {
  rows: RoutineComparison[];
  /** Time during which at least one retained run was active; 0 without runs. */
  baselineWallNs: bigint;
  candidateWallNs: bigint;
  baselineRuns: number;
  candidateRuns: number;
  baselineSelfNs: bigint;
  candidateSelfNs: bigint;
  baselineCalls: bigint;
  candidateCalls: bigint;
  regressions: number;
  improvements: number;
  added: number;
  removed: number;
  warnings: string[];
}

interface MutableMeasurement extends Omit<RoutineMeasurement, 'p99Ns' | 'meanNs'> {
  buckets: Map<bigint, bigint>;
}

function routineKey(span: ExactSpan): string {
  // Profile IDs and source lines can change between builds. Fully qualified names plus
  // source files remain useful across ordinary edits while still separating modules.
  return `${span.name}\u0000${span.file}`;
}

function mergeHistogram(target: Map<bigint, bigint>, chain: ExactChain) {
  for (const bucket of chain.histogram.buckets) {
    const upper = asBigInt(bucket.upper_ns);
    target.set(upper, (target.get(upper) ?? 0n) + asBigInt(bucket.count));
  }
}

function percentile(buckets: Map<bigint, bigint>, count: bigint, numerator: bigint): bigint {
  if (count === 0n) return 0n;
  const target = (count * numerator + 99n) / 100n;
  let seen = 0n;
  for (const [upper, bucketCount] of [...buckets].sort(([left], [right]) => left < right ? -1 : left > right ? 1 : 0)) {
    seen += bucketCount;
    if (seen >= target) return upper;
  }
  return 0n;
}

export function aggregateRoutines(index: ProfileIndex): Map<string, RoutineMeasurement> {
  const measurements = new Map<string, MutableMeasurement>();
  // A program of another language says 0 where it counted nothing. That is not a measurement.
  const { runtime, capture } = index.profile.meta;
  const counted = !runtime || Boolean(capture.heap_tracked || capture.alloc_bytes_tracked);
  for (const chain of index.profile.chains) {
    const span = index.spans.get(asNumber(chain.path[chain.path.length - 1]));
    if (!span) continue;
    const key = routineKey(span);
    let row = measurements.get(key);
    if (!row) {
      row = {
        key,
        name: span.name,
        file: span.file,
        line: asNumber(span.line),
        calls: 0n,
        totalNs: 0n,
        selfNs: 0n,
        allocBytes: 0n,
        buckets: new Map(),
      };
      measurements.set(key, row);
    }
    row.line = Math.min(row.line, asNumber(span.line));
    row.calls += asBigInt(chain.count);
    row.totalNs += asBigInt(chain.total_ns);
    row.selfNs += asBigInt(chain.self_ns);
    row.allocBytes = !counted || chain.alloc_unknown || row.allocBytes === null ? null : row.allocBytes + asBigInt(chain.alloc_bytes);
    mergeHistogram(row.buckets, chain);
  }
  return new Map([...measurements].map(([key, row]) => [key, {
    key: row.key,
    name: row.name,
    file: row.file,
    line: row.line,
    calls: row.calls,
    totalNs: row.totalNs,
    meanNs: row.calls === 0n ? 0n : row.totalNs / row.calls,
    selfNs: row.selfNs,
    p99Ns: percentile(row.buckets, row.calls, 99n),
    allocBytes: row.allocBytes,
  }]));
}

/**
 * Time during which at least one retained run was active. Self times of threads
 * that work at once add up, so they hide what running in parallel gained.
 */
export function wallNs(index: ProfileIndex): bigint {
  const intervals = index.profile.roots
    .map(root => {
      const start = asBigInt(root.t_start_ns);
      return [start, start + asBigInt(root.duration_ns)] as const;
    })
    .sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0));
  let total = 0n;
  let reached = 0n;
  for (const [start, end] of intervals) {
    const from = start > reached ? start : reached;
    if (end <= from) continue;
    total += end - from;
    reached = end;
  }
  return total;
}

export function relativeDelta(baseline: bigint, candidate: bigint): number | null {
  if (baseline === 0n) return candidate === 0n ? 0 : null;
  return Number(candidate) / Number(baseline) - 1;
}

type Build = NonNullable<ProfileIndex['profile']['meta']['build']>;

/** One line for each compiler setting that differs; the runtime crate has the same rules. */
export function buildDifferences(baseline: Build | null | undefined, candidate: Build | null | undefined): string[] {
  if (!baseline || !candidate) return [];
  const differences: string[] = [];
  const add = (what: string, read: (build: Build) => string) => {
    const [before, after] = [read(baseline), read(candidate)];
    if (before !== after) differences.push(`${what}: ${before} and ${after}`);
  };
  add('debug assertions', build => (build.debug_assertions ? 'on' : 'off'));
  add('processor features', build => build.target_features.join(', ') || 'none');
  // Without traced functions the options are unknown, not equal to the defaults.
  if (!baseline.options.length || !candidate.options.length) return differences;
  const names = new Set([...baseline.options, ...candidate.options].flatMap(options => Object.keys(options.values)));
  for (const name of [...names].sort()) {
    add(name, build => [...new Set(build.options.map(options => options.values[name] ?? 'default'))].sort().join(' or '));
  }
  return differences;
}

export function compareProfiles(baseline: ProfileIndex, candidate: ProfileIndex): ProfileComparison {
  const before = aggregateRoutines(baseline);
  const after = aggregateRoutines(candidate);
  const rows = [...new Set([...before.keys(), ...after.keys()])].map(key => {
    const left = before.get(key) ?? null;
    const right = after.get(key) ?? null;
    const source = right ?? left!;
    return { key, name: source.name, file: source.file, line: source.line, baseline: left, candidate: right };
  });
  rows.sort((left, right) => {
    const leftDelta = (left.candidate?.selfNs ?? 0n) - (left.baseline?.selfNs ?? 0n);
    const rightDelta = (right.candidate?.selfNs ?? 0n) - (right.baseline?.selfNs ?? 0n);
    return rightDelta > leftDelta ? 1 : rightDelta < leftDelta ? -1 : left.name.localeCompare(right.name);
  });
  let regressions = 0;
  let improvements = 0;
  for (const row of rows) {
    if (!row.baseline || !row.candidate) continue;
    const delta = relativeDelta(row.baseline.selfNs, row.candidate.selfNs);
    if (delta !== null && delta >= 0.05) regressions += 1;
    if (delta !== null && delta <= -0.05) improvements += 1;
  }
  const warnings: string[] = [];
  if (baseline.profile.meta.program !== candidate.profile.meta.program) warnings.push(`Programs differ: ${baseline.profile.meta.program} vs ${candidate.profile.meta.program}.`);
  const builds = buildDifferences(baseline.profile.meta.build, candidate.profile.meta.build);
  const runtimes = [runtimeName(baseline.profile), runtimeName(candidate.profile)];
  if (runtimes[0] !== runtimes[1]) warnings.push(`The programs ran on ${runtimes.join(' and ')}, so this compares more than the code.`);
  if (builds.length) warnings.push(`The programs were compiled differently, so this compares more than the code: ${builds.join('; ')}.`);
  if (asNumber(baseline.profile.meta.capture.sample_rate) !== asNumber(candidate.profile.meta.capture.sample_rate)) warnings.push('Sampling rates differ; call counts and aggregate costs may not be directly comparable.');
  if (!baseline.profile.meta.capture.snapshot_complete || !candidate.profile.meta.capture.snapshot_complete) warnings.push('At least one snapshot is incomplete. Interpret aggregate deltas with care.');
  if (baseline.profile.roots.length !== candidate.profile.roots.length) warnings.push(`The profiles hold ${baseline.profile.roots.length} and ${candidate.profile.roots.length} runs, so their elapsed times may cover different work.`);
  if (asNumber(baseline.profile.meta.capture.evicted_roots) || asNumber(candidate.profile.meta.capture.evicted_roots)) warnings.push('The recording limit evicted runs; elapsed time covers only the retained ones.');
  return {
    rows,
    baselineWallNs: wallNs(baseline),
    candidateWallNs: wallNs(candidate),
    baselineRuns: baseline.profile.roots.length,
    candidateRuns: candidate.profile.roots.length,
    baselineSelfNs: baseline.totalSelfNs,
    candidateSelfNs: candidate.totalSelfNs,
    baselineCalls: baseline.totalCalls,
    candidateCalls: candidate.totalCalls,
    regressions,
    improvements,
    added: rows.filter(row => !row.baseline).length,
    removed: rows.filter(row => !row.candidate).length,
    warnings,
  };
}
