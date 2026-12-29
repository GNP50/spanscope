import { asNumber } from './format';
import { list, num, object, str, type Json, type SectionInfo } from './json';
import type { ExactProfile, ProfileIndex } from './types';

/** Typed, defensive views of the `sampling`, `io`, `cores` and `growth` analysis sections. */

export type ExactProbe = NonNullable<ExactProfile['memo']>['probes'][number];

export interface UntracedFunction {
  name: string;
  file: string;
  line: number;
  samples: number;
  share: number;
  ownSamples: number;
  under: { span: number; samples: number }[];
}

export interface SampledFunction {
  name: string;
  file: string;
  line: number;
  origin: string;
  span: number | null;
  ownSamples: number;
  inclusiveSamples: number;
}

export interface Sampling extends SectionInfo {
  rateHz: number;
  samples: number;
  lostSamples: number;
  outsideSpans: number;
  incompleteStacks: number;
  suggestions: UntracedFunction[];
  functions: SampledFunction[];
  functionsOmitted: number;
}

export interface IoOperation {
  name: string;
  kind: string;
  calls: number;
  errors: number;
  bytes: number;
  totalNs: number;
}

export interface IoFunction {
  span: number;
  calls: number;
  bytes: number;
  totalNs: number;
  inclusiveCalls: number;
  inclusiveBytes: number;
  inclusiveNs: number;
  operations: IoOperation[];
}

export interface SizeGrowth {
  span: number;
  calls: number;
  enoughData: boolean;
  /** `null` when no model describes the points. */
  model: string | null;
  error: number;
  baseNs: number;
  slopeNs: number;
  fits: { model: string; error: number }[];
  points: { size: number; meanNs: number; minNs: number; calls: number }[];
}

/** How many processors the whole process kept busy while runs were open. */
export interface Cores extends SectionInfo {
  average: number;
  available: number;
  threads: number;
  elapsedNs: number;
  cpuNs: number;
}

export interface Costs {
  cores: Cores | null;
  sampling: Sampling | null;
  io: (SectionInfo & { functions: IoFunction[] }) | null;
  growth: (SectionInfo & { functions: SizeGrowth[] }) | null;
  /** Probed functions, the most time in repeated calls first. */
  probes: ExactProbe[];
}

/** Waits for threads of the same program; every other operation is I/O or a timer. */
export const isThreadWait = (operation: IoOperation): boolean => ['lock', 'park', 'futex', 'pthread_join'].includes(operation.name);

export const hasCosts = (index: ProfileIndex): boolean =>
  ['sampling', 'io', 'growth'].some(key => index.profile.analysis.sections[key]) || Boolean(index.profile.memo?.probes.length);

/** The size-dependent part of each model that the runtime fits. */
const BASIS: Record<string, (size: number) => number> = {
  'O(1)': () => 0,
  'O(log n)': size => Math.log2(Math.max(1, size)),
  'O(n)': size => size,
  'O(n log n)': size => size * Math.log2(Math.max(1, size)),
  'O(n²)': size => size ** 2,
  'O(n³)': size => size ** 3,
};

/** Points of the chosen model over the observed sizes; empty without a model. */
export function growthCurve(growth: SizeGrowth, steps = 60): [number, number][] {
  const basis = growth.model === null ? undefined : BASIS[growth.model];
  if (!basis || growth.points.length === 0) return [];
  const sizes = growth.points.map(point => point.size);
  const first = Math.min(...sizes);
  const width = Math.max(...sizes) - first;
  return Array.from({ length: steps + 1 }, (_, step) => {
    const size = first + (width * step) / steps;
    return [size, growth.baseNs + growth.slopeNs * basis(size)];
  });
}

export function parseCosts(index: ProfileIndex): Costs {
  const section = (key: string): { info: SectionInfo; data: Json } | null => {
    const found = index.profile.analysis.sections[key];
    return found ? { info: { status: found.status, explanation: found.explanation }, data: object(found.data) } : null;
  };
  const sampling = section('sampling');
  const io = section('io');
  const growth = section('growth');
  const cores = section('cores');
  return {
    // Without a completed run the section holds no measurement.
    cores:
      cores && num(cores.data.elapsed_ns) > 0
        ? {
            ...cores.info,
            average: num(cores.data.average_cores),
            available: num(cores.data.available_cores),
            threads: num(cores.data.threads),
            elapsedNs: num(cores.data.elapsed_ns),
            cpuNs: num(cores.data.cpu_ns),
          }
        : null,
    sampling: sampling && {
      ...sampling.info,
      rateHz: num(sampling.data.rate_hz),
      samples: num(sampling.data.samples),
      lostSamples: num(sampling.data.lost_samples),
      outsideSpans: num(sampling.data.outside_spans),
      incompleteStacks: num(sampling.data.incomplete_stacks),
      suggestions: list(sampling.data.suggestions).map(entry => {
        const item = object(entry);
        return {
          name: str(item.name),
          file: str(item.file),
          line: num(item.line),
          samples: num(item.samples),
          share: num(item.share),
          ownSamples: num(item.own_samples),
          under: list(item.under)
            .map(object)
            .map(at => ({ span: num(at.span), samples: num(at.samples) }))
            .sort((left, right) => right.samples - left.samples),
        };
      }),
      functions: list(sampling.data.functions).map(entry => {
        const item = object(entry);
        return {
          name: str(item.name),
          file: str(item.file),
          line: num(item.line),
          origin: str(item.origin),
          span: item.span === null || item.span === undefined ? null : num(item.span),
          ownSamples: num(item.own_samples),
          inclusiveSamples: num(item.inclusive_samples),
        };
      }),
      functionsOmitted: num(sampling.data.functions_omitted),
    },
    io: io && {
      ...io.info,
      functions: list(io.data.functions).map(entry => {
        const item = object(entry);
        return {
          span: num(item.span),
          calls: num(item.calls),
          bytes: num(item.bytes),
          totalNs: num(item.total_ns),
          inclusiveCalls: num(item.inclusive_calls),
          inclusiveBytes: num(item.inclusive_bytes),
          inclusiveNs: num(item.inclusive_ns),
          operations: list(item.operations).map(operation => {
            const at = object(operation);
            return { name: str(at.name), kind: str(at.kind), calls: num(at.calls), errors: num(at.errors), bytes: num(at.bytes), totalNs: num(at.total_ns) };
          }),
        };
      }),
    },
    growth: growth && {
      ...growth.info,
      functions: list(growth.data.functions).map(entry => {
        const item = object(entry);
        return {
          span: num(item.span),
          calls: num(item.calls),
          enoughData: item.enough_data === true,
          model: typeof item.model === 'string' ? item.model : null,
          error: num(item.error),
          baseNs: num(item.base_ns),
          slopeNs: num(item.slope_ns),
          fits: list(item.fits).map(fit => ({ model: str(object(fit).model), error: num(object(fit).error) })),
          points: list(item.points).map(point => {
            const at = object(point);
            return { size: num(at.size), meanNs: num(at.mean_ns), minNs: num(at.min_ns), calls: num(at.calls) };
          }),
        };
      }),
    },
    probes: [...(index.profile.memo?.probes ?? [])].sort((left, right) => asNumber(right.repeated_ns) - asNumber(left.repeated_ns)),
  };
}
