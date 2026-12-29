#!/usr/bin/env node
/** The command `spanscope`. */

import { spawn } from "node:child_process";
import { parseArgs } from "node:util";
import { engine, Unavailable, warn } from "./record.js";
import { VERSION } from "./version.js";

const USAGE = `\
usage: spanscope run [options] program.js [arguments]
       spanscope report PROFILE [options]

run     Measures the functions of a program without a change to it.
report  Makes a report from a profile. See \`spanscope report --help\`.
`;

const RUN = `\
usage: spanscope run [options] program.js [arguments]

Measures the functions of a program without a change to it. Without --include these are the
named functions in the folder of the program, without node_modules.

  -o, --output FILE   the profile, spanscope.json if left out
  --include NAME      measure this package or folder instead; can be repeated
  --exclude NAME      leave out this package or folder; can be repeated
  -h, --help          show this help
`;

function run(given: string[]): void {
  // Everything behind the program belongs to it.
  const withValue = ["-o", "--output", "--include", "--exclude"];
  let count = 0;
  while (count < given.length && given[count]?.startsWith("-")) {
    count += withValue.includes(given[count] as string) ? 2 : 1;
  }
  let options: { output?: string; include?: string[]; exclude?: string[]; help?: boolean };
  try {
    options = parseArgs({
      args: given.slice(0, count),
      options: {
        output: { type: "string", short: "o" },
        include: { type: "string", multiple: true },
        exclude: { type: "string", multiple: true },
        help: { type: "boolean", short: "h" },
      },
    }).values;
  } catch (error) {
    warn((error as Error).message);
    process.exitCode = 2;
    return;
  }
  if (options.help || count >= given.length) {
    (options.help ? process.stdout : process.stderr).write(RUN);
    process.exitCode = options.help ? 0 : 2;
    return;
  }
  const env = { ...process.env };
  if (options.output) {
    env.SPANSCOPE_OUTPUT = options.output;
  }
  if (options.include) {
    env.SPANSCOPE_INCLUDE = options.include.join();
  }
  if (options.exclude) {
    env.SPANSCOPE_EXCLUDE = options.exclude.join();
  }
  const register = new URL("./register.js", import.meta.url).href;
  const child = spawn(
    process.execPath,
    [...process.execArgv, "--import", register, ...given.slice(count)],
    { stdio: "inherit", env },
  );
  // The program gets these as well and decides what happens.
  for (const signal of ["SIGINT", "SIGTERM"] as const) {
    process.on(signal, () => {
      if (signal === "SIGTERM") {
        child.kill(signal);
      }
    });
  }
  child.on("exit", (code, signal) => {
    if (signal) {
      process.removeAllListeners(signal);
      process.kill(process.pid, signal);
    } else {
      process.exitCode = code ?? 1;
    }
  });
}

function report(given: string[]): void {
  try {
    const found = engine().report(given);
    process.stdout.write(found.output);
    process.stderr.write(found.errors);
    process.exitCode = found.success ? 0 : 1;
  } catch (error) {
    if (!(error instanceof Unavailable)) {
      throw error;
    }
    warn(error.message);
    process.exitCode = 1;
  }
}

const [command = "--help", ...given] = process.argv.slice(2);
if (command === "run") {
  run(given);
} else if (command === "report") {
  report(given);
} else if (command === "--version" || command === "-V") {
  process.stdout.write(`spanscope-javascript ${VERSION}\n`);
} else {
  const isHelp = ["--help", "-h", "help"].includes(command);
  (isHelp ? process.stdout : process.stderr).write(USAGE);
  process.exitCode = isHelp ? 0 : 2;
}
