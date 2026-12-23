import { asNumber } from './format';
import { leafSpan } from './queries';
import type { ExactRoot, ProfileIndex } from './types';

/** Data dependencies between calls, summed over pairs of routines. */

export const DATA_EDGE_KINDS = ['read_after_write', 'write_after_read', 'write_after_write'] as const;
export type DataEdgeKind = (typeof DATA_EDGE_KINDS)[number];

export const DATA_EDGE_LABEL: Record<DataEdgeKind, string> = {
  read_after_write: 'Read after write',
  write_after_read: 'Write after read',
  write_after_write: 'Write after write',
};

export interface DataEdge {
  from: number;
  to: number;
  kind: DataEdgeKind;
  /** Pairs of calls with this dependency. */
  count: number;
  /** Of those, the ones carried only by a small or uniform value. */
  weak: number;
  /** Of those, the ones found only through a memory address. */
  approximate: number;
  runs: number;
  values: string[];
}

export interface DataFlowSummary {
  /** Runs in scope, and how many of them recorded data flow. */
  runs: number;
  recorded: number;
  complete: number;
  truncated: number;
  edges: DataEdge[];
}

/** An edge is weak when no dependency behind it is supported by more than a weak match. */
export const isWeak = (edge: DataEdge): boolean => edge.weak === edge.count;

export function edgeEvidence(edge: DataEdge): string {
  if (isWeak(edge)) return 'weak match only';
  return edge.approximate === edge.count ? 'approximate, by address' : 'recorded identity';
}

/** `alloc::vec::Vec<app::Row>` as `Vec<Row>`. */
export const shortType = (name: string): string => name.replace(/(?:\w+::)+(?=\w)/g, '');

const VALUES_PER_EDGE = 4;

export function summarizeDataFlow(index: ProfileIndex, rootUid: string | null): DataFlowSummary {
  const selected = rootUid ? index.roots.get(rootUid) : undefined;
  const roots: ExactRoot[] = selected ? [selected] : index.profile.roots;
  const summary: DataFlowSummary = { runs: roots.length, recorded: 0, complete: 0, truncated: 0, edges: [] };
  const edges = new Map<string, DataEdge & { lastRun: number }>();
  roots.forEach((root, run) => {
    const flow = root.execution.flow;
    if (!flow) return;
    summary.recorded += 1;
    if (flow.status === 'complete') summary.complete += 1;
    if (flow.status === 'truncated') summary.truncated += 1;
    const spans = new Map<number, number>();
    for (const invocation of root.execution.invocations) {
      const chain = index.chains.get(asNumber(invocation.chain));
      if (chain) spans.set(asNumber(invocation.id), leafSpan(chain));
    }
    const labels = new Map(flow.values.map(value => [asNumber(value.id), shortType(value.label)]));
    // The receiving call's own name for the data says more than its type.
    const names = new Map(flow.accesses.map(access => [`${access.invocation}:${access.value}`, access.name]));
    for (const dependency of flow.dependencies) {
      const from = spans.get(asNumber(dependency.from));
      const to = spans.get(asNumber(dependency.to));
      if (from === undefined || to === undefined) continue;
      const key = `${from}:${to}:${dependency.kind}`;
      let edge = edges.get(key);
      if (!edge) {
        edge = { from, to, kind: dependency.kind, count: 0, weak: 0, approximate: 0, runs: 0, values: [], lastRun: -1 };
        edges.set(key, edge);
      }
      edge.count += 1;
      if (dependency.weak) edge.weak += 1;
      if (dependency.approximate) edge.approximate += 1;
      if (edge.lastRun !== run) edge.runs += 1;
      edge.lastRun = run;
      const type = labels.get(asNumber(dependency.value)) ?? '';
      const name = names.get(`${dependency.to}:${dependency.value}`);
      const label = name && name !== type ? `${name}: ${type}` : type;
      if (label && edge.values.length < VALUES_PER_EDGE && !edge.values.includes(label)) edge.values.push(label);
    }
  });
  summary.edges = [...edges.values()]
    .map(({ lastRun: _lastRun, ...edge }) => edge)
    .sort((a, b) => b.count - a.count || a.from - b.from || a.to - b.to || a.kind.localeCompare(b.kind));
  return summary;
}
