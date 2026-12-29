/** The names of the parameters of a function, read from its source text. */

const OPEN = "([{";
const CLOSE = ")]}";

/** Where the string, template, comment, or regular expression at `at` ends, or `at`. */
function skip(text: string, at: number): number {
  const char = text[at] as string;
  if (text.startsWith("//", at)) {
    const end = text.indexOf("\n", at);
    return end < 0 ? text.length : end;
  }
  if (text.startsWith("/*", at)) {
    return text.indexOf("*/", at) + 2;
  }
  if (!"\"'`".includes(char)) {
    return at;
  }
  for (let end = at + 1; end < text.length; end++) {
    if (text[end] === "\\") {
      end++;
    } else if (text[end] === char) {
      return end + 1;
    }
  }
  return text.length;
}

/**
 * One name for each parameter. Parts of a pattern such as `{ a, b }` have no single name:
 * its place is an empty text. That of a rest parameter is `...`.
 */
export function parametersOf(fn: (...args: never[]) => unknown): string[] {
  const text = Function.prototype.toString.call(fn);
  const single = /^(?:async\s+)?([\p{ID_Start}$_][\p{ID_Continue}$]*)\s*=>/u.exec(text);
  if (single) {
    return [single[1] as string];
  }
  let at = 0;
  // A computed name may contain brackets: `["a(b"](x) {}`.
  for (let depth = 0; at < text.length && (text[at] !== "(" || depth > 0); at++) {
    const next = skip(text, at);
    if (next > at) {
      at = next - 1;
    } else if (text[at] === "[" || (depth && OPEN.includes(text[at] as string))) {
      depth++;
    } else if (depth && CLOSE.includes(text[at] as string)) {
      depth--;
    }
  }
  const parts: string[] = [];
  let part = "";
  let depth = 0;
  for (at++; at < text.length; at++) {
    const char = text[at] as string;
    const next = skip(text, at);
    if (next > at) {
      at = next - 1;
      continue;
    }
    if (CLOSE.includes(char) && depth-- === 0) {
      break;
    }
    if (OPEN.includes(char)) {
      depth++;
    }
    if (char === "," && depth === 0) {
      parts.push(part);
      part = "";
    } else {
      part += char;
    }
  }
  if (part.trim()) {
    parts.push(part);
  }
  return parts.map((one) => /^\s*(\.{3}|[\p{ID_Start}$_][\p{ID_Continue}$]*)/u.exec(one)?.[1] ?? "");
}

/**
 * How many arguments a function looks at. `rows.map(square)` also passes a position and the
 * list, which say nothing about the result of `square`.
 */
export function argumentsOf(fn: (...args: never[]) => unknown): number {
  const text = Function.prototype.toString.call(fn);
  const names = parametersOf(fn);
  // Built-in and bound functions do not show their parameters.
  const isHidden = text.endsWith("{ [native code] }");
  return isHidden || names.includes("...") || /\barguments\b/.test(text)
    ? Number.POSITIVE_INFINITY
    : names.length;
}
