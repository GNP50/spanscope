import { list, num, object, str, type Json } from './json';

/** What `cargo spanscope` found over several recordings of each version. */

export type Verdict = 'lower' | 'higher' | 'noise' | 'unknown';

export interface Spread {
  medianNs: number;
  minNs: number;
  maxNs: number;
}

export interface RepeatedTime {
  baseline: Spread;
  candidate: Spread;
  verdict: Verdict;
}

export interface Repetitions {
  baseline: number;
  candidate: number;
  /** Recordings per version below which nothing can be told. */
  minRecordings: number;
  wall: RepeatedTime;
  /** Self time of every routine, the largest change first. */
  routines: (RepeatedTime & { name: string; file: string })[];
}

function spread(value: unknown): Spread {
  const [medianNs, minNs, maxNs] = list(value).map(num);
  return { medianNs: medianNs ?? 0, minNs: minNs ?? 0, maxNs: maxNs ?? 0 };
}

function repeatedTime(value: unknown): RepeatedTime {
  const item = object(value);
  const verdict = str(item.verdict);
  return {
    baseline: spread(item.baseline),
    candidate: spread(item.candidate),
    verdict: verdict === 'lower' || verdict === 'higher' || verdict === 'noise' ? verdict : 'unknown',
  };
}

/** `null` for a report about one recording of each version. */
export function parseRepetitions(text: string | null | undefined): Repetitions | null {
  if (!text) return null;
  let data: Json;
  try {
    data = object(JSON.parse(text));
  } catch {
    return null;
  }
  return {
    baseline: num(data.baseline),
    candidate: num(data.candidate),
    minRecordings: num(data.min_recordings),
    wall: repeatedTime(data.wall),
    routines: list(data.routines).map(entry => ({ ...repeatedTime(entry), name: str(object(entry).name), file: str(object(entry).file) })),
  };
}
