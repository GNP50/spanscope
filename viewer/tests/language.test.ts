import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { languageOf, runtimeName } from '../src/model/language';
import type { Runtime } from '../src/generated/profile';

const profile = (runtime?: Partial<Runtime>) => ({ meta: { runtime: runtime as Runtime | undefined } });
const table = JSON.parse(readFileSync(resolve(import.meta.dirname, '../../spanscope-core/src/languages.json'), 'utf8')) as Record<string, object>;

describe('texts for each language', () => {
  it('reads a profile without a runtime as Rust', () => {
    expect(languageOf(profile()).flow).toBe('#[trace(flow)]');
    expect(runtimeName(profile())).toBe('Rust');
  });

  it('never tells the user of another language to write Rust', () => {
    for (const language of Object.keys(table).filter(name => name !== 'rust')) {
      const texts = JSON.stringify(languageOf(profile({ language, version: '3.13.2' })));
      expect(texts).not.toMatch(/#\[|cargo|feature`|\{\w+\}/);
    }
  });

  it('keeps working for a language it does not know', () => {
    expect(languageOf(profile({ language: 'cobol', version: '1' })).missing.flow).toBe('Declare the data of each function with `flow`.');
  });
});
