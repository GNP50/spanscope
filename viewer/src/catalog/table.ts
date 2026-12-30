import { formatInteger, formatNs } from '../model/format';
import { change, missing, recorded, type Case, type Key, type Recording } from './data';
import { h, minute, none, pair, percent } from './dom';
import type { State } from './state';

const COLUMNS: { key: Key; label: string; number?: boolean; title?: string }[] = [
  { key: 'project', label: 'Project' },
  { key: 'name', label: 'Case' },
  { key: 'before', label: 'Before', number: true, title: 'Time during which at least one run was active' },
  { key: 'after', label: 'After', number: true, title: 'Time during which at least one run was active' },
  { key: 'change', label: 'Change', number: true, title: 'Change of the elapsed time' },
  { key: 'runs', label: 'Runs', number: true, title: 'Retained runs, before and after' },
  { key: 'functions', label: 'Functions', number: true, title: 'Functions with at least one call, before and after' },
  { key: 'date', label: 'Recorded (UTC)' },
];

export function elapsed(recording: Recording | null): HTMLElement {
  if (!recording) return none('This case has only one profile.');
  if (recording.broken) return none('The profile could not be read.');
  if (recording.wallNs === null) return none('The profile holds no runs.');
  return h('span', {}, formatNs(recording.wallNs));
}

function counts(item: Case, read: (recording: Recording) => number): string {
  const text = (recording: Recording | null) => (recording && !recording.broken ? formatInteger(read(recording)) : null);
  return pair(text(item.before), text(item.after));
}

/** The folder says something when it has another name, or when there are several. */
const where = (item: Case): boolean => item.repeated || (item.folder !== '' && item.folder.split('/').at(-1) !== item.project);

function row(item: Case, picked: boolean, pick: (id: number) => void): HTMLElement {
  const delta = change(item);
  return h('tr', {},
    h('td', { class: 'pick' }, h('input', { type: 'checkbox', checked: picked, 'aria-label': `Compare ${item.name} of ${item.project}`, 'data-pick': item.id, change: () => pick(item.id) })),
    h('td', {}, item.project, where(item) && h('small', {}, item.folder)),
    h('td', {}, item.href ? h('a', { href: item.href }, item.name) : item.name),
    h('td', { class: 'number' }, elapsed(item.before)),
    h('td', { class: 'number' }, elapsed(item.after)),
    h('td', { class: 'number' }, delta === null ? none(missing(item)) : percent(delta)),
    h('td', { class: 'number' }, counts(item, recording => recording.runs)),
    h('td', { class: 'number' }, counts(item, recording => recording.functions)),
    h('td', { class: 'date' }, minute(recorded(item)) || none('No profile could be read.')),
  );
}

export function table(rows: Case[], state: State, sortBy: (key: Key) => void, pick: (id: number) => void): HTMLElement {
  const heads = COLUMNS.map(({ key, label, number, title }) => {
    const sorted = state.sort === key ? (state.descending ? 'descending' : 'ascending') : null;
    const mark = sorted ? (state.descending ? ' ↓' : ' ↑') : '';
    return h('th', { scope: 'col', class: number && 'number', 'aria-sort': sorted },
      h('button', { type: 'button', title, 'data-sort': key, click: () => sortBy(key) }, label, h('span', { 'aria-hidden': 'true' }, mark)));
  });
  return h('div', { class: 'panel scroll' },
    h('table', { class: 'cases' }, h('thead', {}, h('tr', {}, h('td', {}), ...heads)), h('tbody', {}, ...rows.map(item => row(item, state.picked.includes(item.id), pick)))),
    rows.length === 0 && h('p', { class: 'empty' }, 'No case matches.'));
}
