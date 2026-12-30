import languages from '../../../spanscope-core/src/languages.json';
import type { Runtime } from '../generated/profile';

/** How a language writes the annotations. The engine reads the same file for its advice. */
type Missing = keyof (typeof languages)['other']['missing'];
type Texts = Omit<(typeof languages)['other'], 'missing'>;
interface Entry extends Partial<Texts> {
  missing?: Partial<Record<Missing, string>>;
}

export interface Language extends Texts {
  /** Why something is not in the profile and how to record it. */
  missing: Record<Missing, string>;
}

interface Recorded {
  meta: { runtime?: Runtime | null };
}

/** Profiles written before other languages existed carry no runtime: they come from Rust. */
export function languageOf(profile: Recorded): Language {
  const entry: Entry | undefined = (languages as Record<string, Entry>)[profile.meta.runtime?.language ?? 'rust'];
  const texts = { ...languages.other, ...entry };
  const fill = (text: string) => text.replace(/\{(\w+)\}/g, (all, key: string) => String((texts as Record<string, unknown>)[key] ?? all));
  const missing = { ...languages.other.missing, ...entry?.missing };
  return { ...texts, missing: Object.fromEntries(Object.entries(missing).map(([key, text]) => [key, fill(text)])) as Record<Missing, string> };
}

/** Such as `Python 3.13.2`. The version of the compiler is not recorded for Rust. */
export function runtimeName(profile: Recorded): string {
  const version = profile.meta.runtime?.version;
  return version ? `${languageOf(profile).name} ${version}` : languageOf(profile).name;
}
