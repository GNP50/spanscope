import type { Build } from '../generated/profile';
import { list, num, object, str, type Json } from '../model/json';

/** What `cargo spanscope catalog` writes into the page. */

export interface Recording {
  /** The profile exists but could not be read; the rest is empty. */
  broken: boolean;
  /** Time during which at least one retained run was active, `null` without runs. */
  wallNs: number | null;
  runs: number;
  functions: number;
  /** The recording limit removed runs, which are missing from the time. */
  evicted: boolean;
  startedAt: string;
  /** `null` when the program did not count bytes. */
  allocBytes: number | null;
  /** `null` in profiles that do not say how the program was compiled. */
  build: Build | null;
  host: string;
  /** Language and version, `null` for Rust. */
  runtime: string | null;
  insightCount: number;
  /** The most severe ones. */
  insights: Insight[];
}

export interface Insight {
  severity: string;
  title: string;
  explanation: string;
}

/** One of the functions with the most self time. */
export interface TopFunction {
  name: string;
  file: string;
  selfNs: number;
  /** Of the self time of all functions. */
  share: number;
  /** `null` when the function, or the whole profile, is not there before. */
  beforeSelfNs: number | null;
  allocBytes: number | null;
}

export interface Case {
  /** Position in the list, which stands for the case in links. */
  id: number;
  name: string;
  project: string;
  /** Where the delivery is in what was read; empty at the top. */
  folder: string;
  /** Another delivery has the same project. */
  repeated: boolean;
  /** Address of the report, `null` when no profile could be read. */
  href: string | null;
  /** `null` when the delivery has only one profile of the case. */
  before: Recording | null;
  after: Recording | null;
  /** Of the later profile, or of the only one. */
  top: TopFunction[];
  /** What the manifest says about the machine. */
  system: Json | null;
}

export interface Issue {
  place: string;
  problem: string;
}

export interface Catalog {
  source: string;
  cases: Case[];
  issues: Issue[];
}

const known = (value: unknown): number | null => (typeof value === 'number' ? value : null);

function recording(value: unknown): Recording | null {
  if (value === null || value === undefined) return null;
  const item = object(value);
  return {
    broken: item.broken === true,
    wallNs: known(item.wall_ns),
    runs: num(item.runs),
    functions: num(item.functions),
    evicted: item.evicted === true,
    startedAt: str(item.started_at),
    allocBytes: known(item.alloc_bytes),
    build: item.build ? (item.build as Build) : null,
    host: [str(object(item.host).os), str(object(item.host).arch)].filter(Boolean).join(' '),
    runtime: str(item.runtime) || null,
    insightCount: num(item.insight_count),
    insights: list(item.insights).map(object).map(insight => ({ severity: str(insight.severity), title: str(insight.title), explanation: str(insight.explanation) })),
  };
}

export function parseCatalog(text: string): Catalog {
  const data = object(JSON.parse(text));
  const projects = list(data.projects).map(object);
  const deliveries = new Map<string, number>();
  for (const project of projects) deliveries.set(str(project.name), (deliveries.get(str(project.name)) ?? 0) + 1);
  return {
    source: str(data.source),
    cases: list(data.cases).map((entry, id) => {
      const item = object(entry);
      const project = projects[num(item.project)] ?? {};
      const report = list(item.report).map(str);
      return {
        id,
        name: str(item.name),
        project: str(project.name),
        folder: str(project.folder),
        repeated: (deliveries.get(str(project.name)) ?? 0) > 1,
        href: report.length ? report.map(encodeURIComponent).join('/') : null,
        before: recording(item.before),
        after: recording(item.after),
        top: list(item.top).map(object).map(top => ({
          name: str(top.name),
          file: str(top.file),
          selfNs: num(top.self_ns),
          share: num(top.share),
          beforeSelfNs: known(top.before_self_ns),
          allocBytes: known(top.alloc_bytes),
        })),
        system: project.system === null || project.system === undefined ? null : typeof project.system === 'object' && !Array.isArray(project.system) ? (project.system as Json) : { system: project.system },
      };
    }),
    issues: list(data.issues).map(entry => ({ place: str(object(entry).place), problem: str(object(entry).problem) })),
  };
}

/** `null` when it cannot be told. */
export function relative(before: number | null | undefined, after: number | null | undefined): number | null {
  if (typeof before !== 'number' || typeof after !== 'number') return null;
  if (before === 0) return after === 0 ? 0 : null;
  return after / before - 1;
}

/** Relative change of the elapsed time. */
export const change = (item: Case): number | null => relative(item.before?.wallNs, item.after?.wallNs);

/** The later profile, or the only one that can be read. */
export const main = (item: Case): Recording | null => [item.after, item.before].find(side => side && !side.broken) ?? null;

/** Why there is no change to show. */
export function missing(item: Case): string {
  if (item.before?.broken || item.after?.broken) return 'A profile of this case could not be read.';
  if (!item.before || !item.after) return 'This case has only one profile.';
  if (item.before.wallNs === null || item.after.wallNs === null) return 'A profile holds no runs.';
  return 'The time before is zero.';
}

export const recorded = (item: Case): string => (item.after?.startedAt || item.before?.startedAt) ?? '';

export type Key = 'project' | 'name' | 'before' | 'after' | 'change' | 'runs' | 'functions' | 'date';

const values: Record<Key, (item: Case) => string | number | null> = {
  project: item => item.project,
  name: item => item.name,
  before: item => item.before?.wallNs ?? null,
  after: item => item.after?.wallNs ?? null,
  change,
  runs: item => (item.after ?? item.before)?.runs ?? null,
  functions: item => (item.after ?? item.before)?.functions ?? null,
  date: item => recorded(item) || null,
};

export const isKey = (value: string): value is Key => Object.hasOwn(values, value);

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

export interface Filter {
  query: string;
  /** Empty for all. */
  project: string;
  sort: Key | null;
  descending: boolean;
}

/** The rows to show. Without a sort they keep the order of the projects. */
export function select(cases: Case[], filter: Filter): Case[] {
  const words = filter.query.toLowerCase().split(/\s+/).filter(Boolean);
  const rows = cases.filter(item => {
    if (filter.project && item.project !== filter.project) return false;
    const text = `${item.project}\n${item.name}\n${item.folder}`.toLowerCase();
    return words.every(word => text.includes(word));
  });
  const { sort } = filter;
  if (!sort) return rows;
  const direction = filter.descending ? -1 : 1;
  return rows.sort((left, right) => {
    const [a, b] = [values[sort](left), values[sort](right)];
    // What is unknown stays at the end in both directions.
    if (a === null || b === null) return Number(a === null) - Number(b === null) || left.id - right.id;
    const order = typeof a === 'number' && typeof b === 'number' ? a - b : collator.compare(String(a), String(b));
    return order * direction || left.id - right.id;
  });
}
