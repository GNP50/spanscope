import { list, num, object, str } from '../model/json';

/** What `cargo spanscope catalog` writes into the page. */

export interface Recording {
  /** The profile exists but could not be read; the rest is empty. */
  broken: boolean;
  /** Time during which at least one retained run was active, `null` without runs. */
  wallNs: number | null;
  runs: number;
  functions: number;
  startedAt: string;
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

function recording(value: unknown): Recording | null {
  if (value === null || value === undefined) return null;
  const item = object(value);
  return {
    broken: item.broken === true,
    wallNs: typeof item.wall_ns === 'number' ? item.wall_ns : null,
    runs: num(item.runs),
    functions: num(item.functions),
    startedAt: str(item.started_at),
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
      };
    }),
    issues: list(data.issues).map(entry => ({ place: str(object(entry).place), problem: str(object(entry).problem) })),
  };
}

/** Relative change of the elapsed time, `null` when it cannot be told. */
export function change(item: Case): number | null {
  const [before, after] = [item.before?.wallNs ?? null, item.after?.wallNs ?? null];
  if (before === null || after === null) return null;
  if (before === 0) return after === 0 ? 0 : null;
  return after / before - 1;
}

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
