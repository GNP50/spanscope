import { asNumber } from './format';

/** Defensive readers for analysis sections, whose data is draft JSON. */

export type Json = Record<string, unknown>;

export interface SectionInfo {
  status: string;
  explanation: string;
}

export const object = (value: unknown): Json => (value !== null && typeof value === 'object' && !Array.isArray(value) ? (value as Json) : {});
export const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
export const num = (value: unknown): number => (typeof value === 'number' || typeof value === 'bigint' ? asNumber(value) : 0);
export const str = (value: unknown): string => (typeof value === 'string' ? value : '');
