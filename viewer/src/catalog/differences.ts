import { buildDifferences } from '../model/comparison';
import { main, type Case } from './data';

export const title = (item: Case, all: Case[]): string => (all.some(other => other.project !== item.project) ? `${item.project} / ${item.name}` : item.name);

const text = (value: unknown): string => (value === undefined ? 'not given' : typeof value === 'string' ? value : JSON.stringify(value));

/** What differs between the machines and programs of two cases, one line each. */
function between(first: Case, second: Case): string[] {
  const [a, b] = [main(first), main(second)];
  const lines: string[] = [];
  if (a && b) {
    lines.push(...buildDifferences(a.build, b.build).map(line => `build, ${line}`));
    if (a.host !== b.host) lines.push(`host: ${a.host || 'unknown'} and ${b.host || 'unknown'}`);
    if (a.runtime !== b.runtime) lines.push(`language: ${a.runtime ?? 'Rust'} and ${b.runtime ?? 'Rust'}`);
  }
  if (first.system && second.system) {
    for (const key of new Set([...Object.keys(first.system), ...Object.keys(second.system)])) {
      const [left, right] = [text(first.system[key]), text(second.system[key])];
      if (left !== right) lines.push(`sistema, ${key}: ${left} and ${right}`);
    }
  }
  return lines;
}

export interface Difference {
  between: string;
  lines: string[];
}

/** Every case against the first. */
export function differences(cases: Case[]): Difference[] {
  const [first, ...others] = cases;
  return others
    .map(other => ({ between: `${title(first, cases)} and ${title(other, cases)}`, lines: between(first, other) }))
    .filter(difference => difference.lines.length > 0);
}

/** What cannot be compared, because a case does not say it and may differ. */
export function unknown(cases: Case[]): string[] {
  const lines: string[] = [];
  const add = (what: string, silent: Case[]) => {
    if (silent.length) lines.push(`${what} is not known for ${silent.length === cases.length ? 'any of these cases' : silent.map(item => title(item, cases)).join(', ')}.`);
  };
  add('How the program was compiled (build)', cases.filter(item => !main(item)?.build));
  add('The machine (sistema)', cases.filter(item => !item.system));
  return lines;
}

/** What makes the change within one case say more than the code. */
export function caveats({ before, after }: Case): string[] {
  const lines: string[] = [];
  if (!before || !after || before.broken || after.broken) return lines;
  const builds = buildDifferences(before.build, after.build);
  if (builds.length) lines.push(`Before and after were compiled differently: ${builds.join('; ')}.`);
  if (before.host !== after.host) lines.push(`Before ran on ${before.host}, after on ${after.host}.`);
  if (before.runtime !== after.runtime) lines.push(`Before ran on ${before.runtime ?? 'Rust'}, after on ${after.runtime ?? 'Rust'}.`);
  if (before.runs !== after.runs) lines.push(`${before.runs} runs before and ${after.runs} after, so the times may cover different work.`);
  if (before.evicted || after.evicted) lines.push('The recording limit removed runs, which are missing from the times.');
  return lines;
}
