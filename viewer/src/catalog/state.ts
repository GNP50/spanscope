import { isKey, type Filter } from './data';

/** Kept in the address, so that Back from a report finds the same list. */
export interface State extends Filter {
  /** Cases chosen for the comparison, in the order of choice. */
  picked: number[];
  comparing: boolean;
}

export function stateFromHash(hash: string): State {
  const values = new URLSearchParams(hash.replace(/^#/, ''));
  const sort = values.get('sort') ?? '';
  return {
    query: values.get('q') ?? '',
    project: values.get('project') ?? '',
    sort: isKey(sort) ? sort : null,
    descending: values.get('order') === 'desc',
    picked: [...new Set((values.get('cases') ?? '').split(',').filter(id => /^\d+$/.test(id)).map(Number))],
    comparing: values.get('view') === 'compare',
  };
}

export function hashFromState(state: State): string {
  const values = new URLSearchParams();
  if (state.query) values.set('q', state.query);
  if (state.project) values.set('project', state.project);
  if (state.sort) values.set('sort', state.sort);
  if (state.sort && state.descending) values.set('order', 'desc');
  if (state.picked.length) values.set('cases', state.picked.join(','));
  if (state.comparing) values.set('view', 'compare');
  return `#${values}`;
}
