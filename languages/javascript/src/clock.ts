/** The clock of all events: monotonic nanoseconds, the same in every thread of the process. */

/** Set by the conformance suite: time passes only in `advance`. */
export const isFake = process.env.SPANSCOPE_FAKE_CLOCK === "1";

let time = 0;
const { hrtime } = process;

/**
 * Nanoseconds since the machine started. As a double it is exact for 104 days, then to two
 * nanoseconds. Of the clocks of Node this one is the fastest, and it makes no `BigInt`.
 */
function read(): number {
  const [seconds, nanoseconds] = hrtime();
  return seconds * 1e9 + nanoseconds;
}

export const now: () => number = isFake ? () => time : read;

/** Lets time pass on the fake clock. */
export function advance(nanoseconds: number): void {
  time += nanoseconds;
}
