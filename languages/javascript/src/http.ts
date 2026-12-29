/** Makes each request of a server a run. */

import type { IncomingMessage, RequestListener, ServerResponse } from "node:http";
import { AsyncCall, current, end, hook, processorTime, ROOT, resume, storage, suspend } from "./call.js";
import { attribute, outcome } from "./index.js";
import { newId, put } from "./record.js";
import { isReady, Site } from "./trace.js";
import { callerOf } from "./source.js";
import { now } from "./clock.js";
import * as wire from "./wire.js";

export interface RequestOptions<Request extends IncomingMessage = IncomingMessage> {
  /** The name of the runs, `request` if left out. */
  name?: string;
  /**
   * Returns the text for the attribute `path`. Give one that replaces numbers and names, so
   * that similar requests are compared. If left out, the path without the query.
   */
  route?: (request: Request) => string;
}

const START = wire.KIND_START | ROOT | (wire.FLAG_ASYNC << 8);

type Next = (error?: unknown) => void;

/**
 * A middleware for Express, Connect, and others that call `(request, response, next)`.
 *
 *     app.use(requests());
 *
 * A run has the attributes `method` and `path` and the status as outcome. It ends when the
 * response is sent, or when the connection closes.
 */
export function requests<
  Request extends IncomingMessage = IncomingMessage,
  Response extends ServerResponse = ServerResponse,
>(options: RequestOptions<Request> = {}) {
  const site = new Site(options.name ?? "request", callerOf(requests), { root: true });
  return (request: Request, response: Response, next: Next): void => {
    if (!isReady(site)) {
      next();
      return;
    }
    hook();
    const before = current;
    const call = new AsyncCall(newId(), undefined);
    processorTime();
    put(START, site.id, call.id, 0, now());
    resume(call);
    // Express changes `url` while it looks for the handler.
    const url = request.url ?? "";
    attribute("method", request.method ?? "");
    const finish = () => {
      if (call.hasEnded) {
        return;
      }
      const outside = current;
      const isRunning = outside?.owner === call;
      if (!isRunning) {
        resume(call);
      }
      attribute("path", options.route ? options.route(request) : (url.split("?")[0] ?? ""));
      outcome(response.statusCode);
      call.isSettled = true;
      suspend(call, isRunning ? undefined : outside);
      end(call, true, !response.writableFinished);
    };
    response.once("finish", finish);
    response.once("close", finish);
    try {
      storage.run(call, next);
    } finally {
      if (!call.hasEnded) {
        suspend(call, before);
      }
    }
  };
}

/**
 * The same for a server without a framework.
 *
 *     createServer(handler((request, response) => { ... }));
 */
export function handler(listener: RequestListener, options: RequestOptions = {}): RequestListener {
  const middleware = requests(options);
  return (request, response) =>
    middleware(request, response, () => {
      listener(request, response);
    });
}
