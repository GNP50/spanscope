import { list, num, object, str, type SectionInfo } from './json';
import type { ProfileIndex } from './types';

/** Typed, defensive view of the `parallelism` analysis section. */

export type PairClass = 'independent_observed' | 'likely_independent' | 'conflict' | 'unknown';

export interface SharedData {
  name: string;
  type: string;
  example: string;
  cases: number;
}

export interface ParallelRoot {
  uid: string;
  flowStatus: string;
  t1Ns: number;
  tInfNs: number;
  parallelism: number;
  /** By core count, in nanoseconds. */
  byCores: Map<number, { durationNs: number; speedup: number }>;
}

export interface ParallelMember {
  span: number;
  name: string;
  file: string;
  line: number;
  calls: number;
  activeNs: number;
  repeats: string;
}

export interface ParallelGroup {
  parentChain: number;
  parent: string;
  members: ParallelMember[];
  cases: number;
  conflictingCases: number;
  untracedCases: number;
  /** Pair cases that prove nothing, out of `doubtfulOf`; 0 when every case is proven. */
  doubtfulCases: number;
  doubtfulOf: number;
  savedNs: number;
  savedByCores: Map<number, number>;
  rootShare: number;
  shared: SharedData[];
  roots: string[];
  candidate: boolean;
}

export interface ParallelPair {
  parentChain: number;
  first: number;
  second: number;
  class: PairClass;
  cases: number;
  conflictingCases: number;
  uncertainCases: number;
  incompleteCases: number;
  unprovenCases: number;
  untracedCases: number;
  overlapNs: number;
  conflicts: (SharedData & { kind: string })[];
  through: number[];
  shared: SharedData[];
}

export interface Parallelism extends SectionInfo {
  blindSpots: string[];
  cores: number[];
  runs: { withFlow: number; analysed: number; truncated: number; released: number };
  roots: ParallelRoot[];
  rootsOmitted: number;
  groups: ParallelGroup[];
  groupsOmitted: number;
  pairs: ParallelPair[];
  pairsOmitted: number;
}

const shared = (value: unknown): SharedData[] =>
  list(value).map(entry => {
    const item = object(entry);
    return { name: str(item.name), type: str(item.type), example: str(item.example), cases: num(item.cases) };
  });

const KNOWN_CLASSES: PairClass[] = ['independent_observed', 'likely_independent', 'conflict'];

/** Anything but the known classes reads as unknown, never as independent. */
const pairClass = (value: unknown): PairClass => KNOWN_CLASSES.find(known => known === value) ?? 'unknown';

export function parseParallelism(index: ProfileIndex): Parallelism | null {
  const section = index.profile.analysis.sections.parallelism;
  if (!section) return null;
  const data = object(section.data);
  const runs = object(data.runs);
  return {
    status: section.status,
    explanation: section.explanation,
    blindSpots: list(data.blind_spots).map(str),
    cores: list(data.cores).map(num),
    runs: { withFlow: num(runs.with_flow), analysed: num(runs.analysed), truncated: num(runs.truncated), released: num(runs.released) },
    roots: list(data.roots).map(entry => {
      const root = object(entry);
      return {
        uid: str(root.uid),
        flowStatus: str(root.flow_status),
        t1Ns: num(root.t1_ns),
        tInfNs: num(root.t_inf_ns),
        parallelism: num(root.parallelism),
        byCores: new Map(
          list(root.by_cores).map(item => {
            const estimate = object(item);
            return [num(estimate.cores), { durationNs: num(estimate.duration_ns), speedup: num(estimate.speedup) }] as const;
          }),
        ),
      };
    }),
    rootsOmitted: num(data.roots_omitted),
    groups: list(data.groups).map(entry => {
      const group = object(entry);
      return {
        parentChain: num(group.parent_chain),
        parent: str(group.parent),
        members: list(group.members).map(item => {
          const member = object(item);
          return {
            span: num(member.span),
            name: str(member.name),
            file: str(member.file),
            line: num(member.line),
            calls: num(member.calls),
            activeNs: num(member.active_ns),
            repeats: str(member.repeats),
          };
        }),
        cases: num(group.cases),
        conflictingCases: num(group.conflicting_cases),
        untracedCases: num(group.untraced_cases),
        doubtfulCases: num(group.doubtful_cases),
        doubtfulOf: num(group.doubtful_of),
        savedNs: num(group.saved_ns),
        savedByCores: new Map(list(group.saved_by_cores).map(item => [num(object(item).cores), num(object(item).saved_ns)] as const)),
        rootShare: num(group.root_share),
        shared: shared(group.shared_data),
        roots: list(group.roots).map(str),
        candidate: group.candidate === true,
      };
    }),
    groupsOmitted: num(data.groups_omitted),
    pairs: list(data.pairs).map(entry => {
      const pair = object(entry);
      return {
        parentChain: num(pair.parent_chain),
        first: num(pair.first),
        second: num(pair.second),
        class: pairClass(pair.class),
        cases: num(pair.cases),
        conflictingCases: num(pair.conflicting_cases),
        uncertainCases: num(pair.uncertain_cases),
        incompleteCases: num(pair.incomplete_cases),
        unprovenCases: num(pair.unproven_cases),
        untracedCases: num(pair.untraced_cases),
        overlapNs: num(pair.overlap_ns),
        conflicts: list(pair.conflicts).map((item, at) => ({ ...shared([item])[0], kind: str(object(list(pair.conflicts)[at]).kind) })),
        through: list(pair.through).map(num),
        shared: shared(pair.shared_data),
      };
    }),
    pairsOmitted: num(data.pairs_omitted),
  };
}
