/**
 * Traces the functions of a program without a change to it:
 *
 *     node --import spanscope-javascript/register app.js
 *
 * These are the named functions and methods in the folder of the program, where its
 * `package.json` is, without `node_modules`. `SPANSCOPE_INCLUDE` names packages or folders to
 * trace instead, `SPANSCOPE_EXCLUDE` some to leave out, both separated by commas.
 */

import { existsSync } from "node:fs";
import * as nodeModule from "node:module";
import { basename, dirname, join, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { isMainThread } from "node:worker_threads";
import { startProgram } from "./call.js";
import { HELPER, instrument } from "./instrument.js";
import { beforeLastFlush, begin, warn } from "./record.js";
import { original } from "./source.js";
import { type AnyFunction, isReady, Site, wrapAt } from "./trace.js";

const program = process.argv[1] ? resolve(process.argv[1]) : undefined;

function folderOf(file: string): string {
  const own = dirname(file);
  for (let folder = own; ; folder = dirname(folder)) {
    if (existsSync(join(folder, "package.json"))) {
      return folder;
    }
    if (folder === dirname(folder)) {
      return own;
    }
  }
}

type Rule = (path: string) => boolean;
const LIBRARIES = `${sep}node_modules${sep}`;

function rules(variable: string): Rule[] {
  const names = (process.env[variable] ?? "").split(",").map((name) => name.trim());
  return names.filter(Boolean).map((name) => {
    const path = resolve(name);
    if (existsSync(path)) {
      return (file) => file === path || file.startsWith(path + sep);
    }
    // The innermost package decides: `a/node_modules/b` is `b`.
    const part = `${LIBRARIES}${name.replaceAll("/", sep)}${sep}`;
    return (file) => file.lastIndexOf(part) >= 0 && file.lastIndexOf(part) === file.lastIndexOf(LIBRARIES);
  });
}

const included = rules("SPANSCOPE_INCLUDE");
const excluded = rules("SPANSCOPE_EXCLUDE");
const folder = program ? folderOf(program) : process.cwd();
const own = dirname(fileURLToPath(import.meta.url));

function isChosen(file: string): boolean {
  if (file.startsWith(own + sep) || excluded.some((rule) => rule(file))) {
    return false;
  }
  return included.length
    ? included.some((rule) => rule(file))
    : file.startsWith(folder + sep) && !file.includes(LIBRARIES);
}

const sites: Site[] = [];

const helper = {
  /** A function. */
  f(number: number, fn: unknown, name?: string): unknown {
    if (typeof fn !== "function") {
      return fn;
    }
    if (name !== undefined && fn.name === "") {
      // The variable no longer gives the function its name.
      Object.defineProperty(fn, "name", { value: name, configurable: true });
    }
    return wrapAt(sites[number] as Site, fn as AnyFunction);
  },
  /** The methods of a class. */
  c(cls: { prototype: object }, methods: [number, string, boolean][]): void {
    for (const [number, name, isStatic] of methods) {
      replace(isStatic ? cls : cls.prototype, number, name);
    }
  },
  /** The methods of an object. */
  o(object: object, methods: [number, string][]): object {
    for (const [number, name] of methods) {
      replace(object, number, name);
    }
    return object;
  },
};

function replace(owner: object, number: number, name: string): void {
  const property = Object.getOwnPropertyDescriptor(owner, name);
  if (typeof property?.value === "function" && property.configurable) {
    const value = wrapAt(sites[number] as Site, property.value as AnyFunction);
    Object.defineProperty(owner, name, { ...property, value });
  }
}

function rewrite(file: string, source: string, isModule: boolean): string | undefined {
  try {
    return instrument(source, isModule, ({ name, line }) => {
      return sites.push(new Site(name, original(file, line, 1), {})) - 1;
    });
  } catch (error) {
    warn(`${file} is not traced: ${error instanceof Error ? error.message : String(error)}`);
    return undefined;
  }
}

function withoutTypes(source: string): string {
  // Node warns that this function is new, which is no news for the program.
  const { emitWarning } = process;
  process.emitWarning = () => {};
  try {
    return nodeModule.stripTypeScriptTypes(source);
  } finally {
    process.emitWarning = emitWarning;
  }
}

function install(): void {
  Object.defineProperty(globalThis, HELPER, { value: helper });
  nodeModule.registerHooks({
    load(url, context, nextLoad) {
      const loaded = nextLoad(url, context) as nodeModule.LoadFnOutput;
      if (!url.startsWith("file:") || !loaded.source) {
        return loaded;
      }
      const file = fileURLToPath(url);
      const format = loaded.format ?? "commonjs";
      const isScript = /^(module|commonjs)(-typescript)?$/.test(format);
      if (!isScript || !isChosen(file)) {
        return loaded;
      }
      let source =
        typeof loaded.source === "string" ? loaded.source : Buffer.from(loaded.source as Uint8Array).toString();
      const isTyped = format.endsWith("-typescript");
      if (isTyped) {
        // Types become spaces, so everything stays in its place.
        source = withoutTypes(source);
      }
      const plain = isTyped ? format.slice(0, -"-typescript".length) : format;
      const text = rewrite(file, source, plain === "module");
      return text === undefined
        ? loaded
        : { ...loaded, format: plain as nodeModule.ModuleFormat, source: text };
    },
  });
  if (isMainThread) {
    // Everything belongs to one run, until the process ends.
    const name = program ? basename(program) : "node";
    const site = new Site(name, { file: program ?? "", line: 1 }, { root: true });
    if (isReady(site)) {
      beforeLastFlush(startProgram(site.id));
    }
  }
}

if (begin()) {
  if (typeof nodeModule.registerHooks === "function") {
    install();
  } else {
    warn("tracing without a change to the program needs Node 22.15 or later");
  }
}
