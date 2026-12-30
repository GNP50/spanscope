import { formatBytes, formatInteger, formatNs, shortName } from '../model/format';
import { change, main, missing, relative, type Case, type TopFunction } from './data';
import { caveats, differences, unknown } from './differences';
import { h, none, pair, percent } from './dom';
import { elapsed } from './table';

type Cell = (item: Case) => HTMLElement | string;

function functionLine(item: Case, top: TopFunction): HTMLElement {
  const delta = relative(top.beforeSelfNs, top.selfNs);
  return h('li', {},
    h('span', { class: 'name', title: `${top.name}\n${top.file}` }, shortName(top.name)),
    h('span', { class: 'facts' },
      h('strong', {}, `${(top.share * 100).toFixed(1)}%`),
      delta !== null ? percent(delta) : item.before && !item.before.broken && item.after && !item.after.broken && top.beforeSelfNs === null ? h('span', { class: 'neutral' }, 'new') : null,
      h('span', { class: 'absolute' }, formatNs(top.selfNs)),
      top.allocBytes !== null && h('span', { class: 'absolute' }, formatBytes(top.allocBytes))));
}

function functions(item: Case): HTMLElement {
  if (!item.top.length) return none('No profile with functions could be read.');
  return h('ol', { class: 'functions' }, ...item.top.map(top => functionLine(item, top)));
}

function allocated(item: Case): HTMLElement {
  const text = (bytes: number | null | undefined) => (typeof bytes === 'number' ? formatBytes(bytes) : null);
  const [before, after] = [text(item.before?.allocBytes), text(item.after?.allocBytes)];
  if (before === null && after === null) return none('The program did not count the bytes that it allocated.');
  const delta = relative(item.before?.allocBytes, item.after?.allocBytes);
  return h('span', { class: 'facts' }, delta !== null && percent(delta), h('span', { class: 'absolute' }, pair(before, after)));
}

function insights(item: Case): HTMLElement {
  const recording = main(item);
  if (!recording) return none('No profile could be read.');
  if (!recording.insights.length) return h('span', { class: 'neutral' }, 'None');
  const more = recording.insightCount - recording.insights.length;
  return h('div', {},
    h('ul', { class: 'insights' }, ...recording.insights.map(insight =>
      h('li', {}, h('details', {}, h('summary', {}, h('span', { class: `severity ${['critical', 'warning'].includes(insight.severity) ? insight.severity : 'info'}` }, insight.severity), ` ${insight.title}`), h('p', {}, insight.explanation))))),
    more > 0 && h('p', { class: 'neutral' }, `${formatInteger(more)} more in the report`));
}

function notes(cases: Case[], several: boolean): HTMLElement | null {
  const different = differences(cases);
  const silent = unknown(cases);
  if (!several && !different.length && !silent.length) return null;
  return h('div', { class: 'panel notes', role: 'note' },
    several && h('p', {}, 'These cases are from different projects and do different work. Compare how much each one changed, not the times.'),
    different.length > 0 && h('p', { class: 'warning' }, 'These cases were not recorded in the same conditions, so their times are not comparable:'),
    different.length > 0 && h('ul', {}, ...different.map(({ between, lines }) => h('li', {}, between, h('ul', {}, ...lines.map(line => h('li', {}, line)))))),
    ...silent.map(line => h('p', { class: 'neutral' }, line)));
}

/** The chosen cases side by side. Nothing is added up over them. */
export function compareView(cases: Case[], { close, remove }: { close: () => void; remove: (id: number) => void }): HTMLElement {
  const several = cases.some(item => item.project !== cases[0].project);
  const row = (label: string, cell: Cell, kind = '') => h('tr', { class: kind || null }, h('th', { scope: 'row' }, label), ...cases.map(item => h('td', {}, cell(item))));
  const remarks = new Map(cases.map(item => [item.id, caveats(item)]));
  return h('section', { 'aria-label': 'Compare cases' },
    h('div', { class: 'filters' }, h('button', { type: 'button', class: 'plain', click: close }, '← All cases'), h('h2', {}, 'Compare cases')),
    notes(cases, several),
    h('div', { class: 'panel scroll' }, h('table', { class: several ? 'compare several' : 'compare' },
      h('thead', {}, h('tr', {}, h('td', {}), ...cases.map(item => h('th', { scope: 'col' },
        item.href ? h('a', { href: item.href }, item.name) : item.name,
        h('small', {}, item.project),
        h('button', { type: 'button', class: 'remove', 'aria-label': `Remove ${item.name} of ${item.project}`, click: () => remove(item.id) }, '×'))))),
      h('tbody', {},
        row('Change of the elapsed time', item => {
          const delta = change(item);
          return delta === null ? none(missing(item)) : percent(delta);
        }, 'change'),
        row('Elapsed before', item => elapsed(item.before), 'time'),
        row('Elapsed after', item => elapsed(item.after), 'time'),
        row('Runs', item => pair(item.before && !item.before.broken ? formatInteger(item.before.runs) : null, item.after && !item.after.broken ? formatInteger(item.after.runs) : null)),
        [...remarks.values()].some(lines => lines.length > 0) && row('Take care', item => h('div', { class: 'warning' }, ...(remarks.get(item.id) ?? []).map(line => h('p', {}, line)))),
        row('Allocated', allocated),
        row('Most self time: share, change, time', functions),
        row('Insights', insights)))));
}
