/** Where a call in the source code is, also when a compiler wrote the code that runs. */

import { readFileSync } from "node:fs";
import { SourceMap, type SourceMapPayload } from "node:module";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export interface Place {
  file: string;
  line: number;
}

const UNKNOWN: Place = { file: "unknown", line: 0 };

/** The place that called `inside`, a function of this package. */
export function callerOf(inside: (...args: never[]) => unknown): Place {
  const { prepareStackTrace, stackTraceLimit } = Error;
  const holder: { stack?: unknown } = {};
  try {
    Error.stackTraceLimit = 5;
    Error.prepareStackTrace = (_, sites) => sites;
    Error.captureStackTrace(holder, inside);
    const places = (holder.stack as NodeJS.CallSite[]).flatMap((site) => {
      const file = site.getFileName();
      return file ? [[pathOf(file), site.getLineNumber() ?? 0, site.getColumnNumber() ?? 1]] : [];
    }) as [string, number, number][];
    const [first] = places;
    if (!first) {
      return UNKNOWN;
    }
    // What a compiler adds, such as the code that calls a decorator, has no place of its own.
    for (const [file, line, column] of places) {
      const found = file === first[0] ? mapped(file, line, column) : undefined;
      if (found) {
        return found;
      }
    }
    return { file: first[0], line: first[1] };
  } catch {
    return UNKNOWN;
  } finally {
    Error.prepareStackTrace = prepareStackTrace;
    Error.stackTraceLimit = stackTraceLimit;
  }
}

function pathOf(file: string): string {
  return file.startsWith("file:") ? fileURLToPath(file) : file;
}

const maps = new Map<string, SourceMap | undefined>();

/** Follows the source map of a file, if it has one. */
export function original(file: string, line: number, column: number): Place {
  return mapped(file, line, column) ?? { file, line };
}

function mapped(file: string, line: number, column: number): Place | undefined {
  if (!maps.has(file)) {
    maps.set(file, load(file));
  }
  const entry = maps.get(file)?.findEntry(line - 1, column - 1);
  if (!entry || !("originalSource" in entry)) {
    return undefined;
  }
  const source = entry.originalSource;
  return {
    file: source.startsWith("file:") ? fileURLToPath(source) : resolve(dirname(file), source),
    line: entry.originalLine + 1,
  };
}

function load(file: string): SourceMap | undefined {
  try {
    const text = readFileSync(file, "utf8");
    const at = text.lastIndexOf("//# sourceMappingURL=");
    if (at < 0) {
      return undefined;
    }
    const url = text.slice(at + "//# sourceMappingURL=".length).trim();
    const embedded = /^data:application\/json[^,]*?(;base64)?,(.*)$/s.exec(url);
    const json = embedded
      ? Buffer.from(
          decodeURIComponent(embedded[2] as string),
          embedded[1] ? "base64" : "utf8",
        ).toString()
      : readFileSync(resolve(dirname(file), decodeURIComponent(url)), "utf8");
    const payload = JSON.parse(json) as SourceMapPayload;
    const root = payload.sourceRoot ?? "";
    payload.sources = payload.sources.map((source) => root + source);
    payload.sourceRoot = "";
    return new SourceMap(payload);
  } catch {
    return undefined;
  }
}
