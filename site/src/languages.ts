import languages from '../languages.json';
import features from '../../conformance/features.json';

export interface Language {
  id: string;
  name: string;
  /** Name of the language for the syntax colours. */
  code: string;
  /** Pattern of the example files, with `*` for the name of the example. */
  example: string;
  page: string;
}

export type Availability = 'yes' | { state: 'partial' | 'no'; note: string };

export const all: Language[] = languages;
export const featureNames: Record<string, string> = features;

const files = import.meta.glob<string>('../examples/**/*.*', {
  query: '?raw',
  import: 'default',
  eager: true,
});

/** The text of an example, or nothing when the language does not have it. */
export function example(language: Language, name: string): string | undefined {
  return files[`../examples/${language.example.replace('*', name)}`]?.trimEnd();
}

const about = import.meta.glob<{ features: Record<string, Availability> }>(
  '../../conformance/languages/*.json',
  { import: 'default', eager: true },
);

export function availability(language: Language): Record<string, Availability> {
  const found = about[`../../conformance/languages/${language.id}.json`];
  if (!found) throw new Error(`conformance/languages/${language.id}.json is missing`);
  return found.features;
}
