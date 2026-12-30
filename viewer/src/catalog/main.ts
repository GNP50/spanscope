import './catalog.css';
import { compareView } from './compare';
import { parseCatalog, select, type Case, type Key } from './data';
import { h } from './dom';
import { hashFromState, stateFromHash, type State } from './state';
import { table } from './table';

const catalog = parseCatalog(document.getElementById('spanscope-catalog')?.textContent ?? '{}');
const projects = [...new Set(catalog.cases.map(item => item.project))];
let state: State = stateFromHash(location.hash);

const count = (number: number, noun: string) => `${number.toLocaleString('en-US')} ${noun}${number === 1 ? '' : 's'}`;

// The reports use the same key.
function theme(): 'dark' | 'light' {
  try {
    const saved = localStorage.getItem('spanscope-theme');
    if (saved === 'dark' || saved === 'light') return saved;
  } catch {
    // Storage can be unavailable on file://.
  }
  return window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
}

function toggleTheme() {
  const next = document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark';
  document.documentElement.dataset.theme = next;
  try {
    localStorage.setItem('spanscope-theme', next);
  } catch {
    // It still applies to this page.
  }
}

const search = h('input', {
  type: 'search', placeholder: 'Search projects and cases', 'aria-label': 'Search projects and cases',
  input: () => update({ query: search.value }),
});
const picker = h('select', { 'aria-label': 'Project', change: () => update({ project: picker.value }) },
  h('option', { value: '' }, 'All projects'),
  ...projects.map(name => h('option', { value: name }, name)));
const shown = h('span', { class: 'shown', role: 'status' });
const compare = h('button', { type: 'button', class: 'plain strong', click: () => open(true) });
const clear = h('button', { type: 'button', class: 'plain', click: () => update({ picked: [] }) }, 'Clear choice');
const filters = h('div', { class: 'filters' }, search, picker, shown, compare, clear);
const content = h('div');

function update(changes: Partial<State>) {
  state = { ...state, ...changes };
  history.replaceState(null, '', hashFromState(state));
  render();
}

/** Another page for the reader, so Back closes it. */
function open(comparing: boolean) {
  state = { ...state, comparing };
  history.pushState(null, '', hashFromState(state));
  render();
  window.scrollTo(0, 0);
}

function pick(id: number) {
  const picked = state.picked.includes(id) ? state.picked.filter(other => other !== id) : [...state.picked, id];
  update({ picked });
  content.querySelector<HTMLElement>(`[data-pick="${id}"]`)?.focus();
}

/** The numbers that matter are the large ones, the names from A. */
function sortBy(key: Key) {
  const first = key !== 'project' && key !== 'name';
  const descending = state.sort === key ? !state.descending : first;
  update({ sort: key, descending });
  content.querySelector<HTMLElement>(`[data-sort="${key}"]`)?.focus();
}

function render() {
  if (search.value !== state.query) search.value = state.query;
  picker.value = state.project;
  const chosen = state.picked.map(id => catalog.cases[id]).filter((item): item is Case => item !== undefined);
  const comparing = state.comparing && chosen.length > 0;
  filters.hidden = comparing;
  if (issues) issues.hidden = comparing;
  if (comparing) {
    content.replaceChildren(compareView(chosen, { close: () => open(false), remove: pick }));
    return;
  }
  compare.textContent = chosen.length ? `Compare cases (${chosen.length})` : 'Compare cases';
  compare.title = chosen.length < 2 ? 'Choose two or more rows' : '';
  compare.disabled = chosen.length < 2;
  clear.hidden = chosen.length === 0;
  const rows = select(catalog.cases, state);
  shown.textContent = rows.length === catalog.cases.length ? '' : `${rows.length} of ${count(catalog.cases.length, 'case')}`;
  content.replaceChildren(table(rows, state, sortBy, pick));
}

function problems(): HTMLElement | null {
  if (!catalog.issues.length) return null;
  return h('details', { class: 'panel problems', open: catalog.issues.length <= 10 },
    h('summary', {}, count(catalog.issues.length, 'problem')),
    h('ul', {}, ...catalog.issues.map(issue => h('li', {}, h('code', {}, issue.place), ` ${issue.problem}`))));
}

const issues = problems();
document.documentElement.dataset.theme = theme();
document.title = `${catalog.source} — spanscope catalog`;
document.getElementById('root')?.append(
  h('header', {},
    h('div', {}, h('p', { class: 'eyebrow' }, 'spanscope catalog'), h('h1', {}, catalog.source),
      h('p', { class: 'subtitle' }, `${count(projects.length, 'project')}, ${count(catalog.cases.length, 'case')}`)),
    h('button', { type: 'button', class: 'plain', click: toggleTheme }, 'Light or dark')),
  h('main', {}, issues, filters, content),
);
window.addEventListener('popstate', () => {
  state = stateFromHash(location.hash);
  render();
});
render();
