import { isKey, type Filter } from './data';

/** Kept in the address, so that Back from a report finds the same list. */
export type State = Filter;

export function stateFromHash(hash: string): State {
  const values = new URLSearchParams(hash.replace(/^#/, ''));
  const sort = values.get('sort') ?? '';
  return {
    query: values.get('q') ?? '',
    project: values.get('project') ?? '',
    sort: isKey(sort) ? sort : null,
    descending: values.get('order') === 'desc',
  };
}

export function hashFromState(state: State): string {
  const values = new URLSearchParams();
  if (state.query) values.set('q', state.query);
  if (state.project) values.set('project', state.project);
  if (state.sort) values.set('sort', state.sort);
  if (state.sort && state.descending) values.set('order', 'desc');
  return `#${values}`;
}
