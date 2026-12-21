/** Duplex private channel between one job runner and its browsing policy. */
import { isObjectNotArray } from "@commonfabric/js-values/types";

import { ConsoleBrowser, consoleTool } from "./console.ts";
import {
  browserHostRequestProblem,
  isBrowserHostResult,
} from "./contracts/browser-host.ts";
import { catalog, endpointResult } from "./endpoint.ts";
import { BrowsingJob, type JobHost } from "./job.ts";
import { type Call, ModelFailure } from "./runs.ts";

function name(value: unknown) {
  if (typeof value !== "string" || !value.trim()) {
    throw new Error("Missing identifier");
  }
  return value;
}

/** Frames carrying a callback result are never dispatched as requests. */
export class Channel {
  readonly #send: (frame: unknown) => void;
  readonly #calls = new Map<string, Call>();
  readonly #waiting = new Map<string, PromiseWithResolvers<unknown>>();
  readonly #seen = new Set<string>();
  readonly #active = new Map<string, string>();
  #job?: BrowsingJob;
  #console?: ConsoleBrowser;
  #closed = false;
  #person = "";

  constructor(send: (frame: unknown) => void) {
    this.#send = send;
  }

  async #request(method: string, params: unknown, signal?: AbortSignal) {
    signal?.throwIfAborted();
    if (this.#closed) throw new Error("Closed channel");
    const id = crypto.randomUUID();
    const reply = Promise.withResolvers<unknown>();
    this.#waiting.set(id, reply);
    const cancel = () => {
      if (!this.#waiting.delete(id)) return;
      reply.reject(signal?.reason);
      this.#send({ withdraw: id });
    };
    signal?.addEventListener("abort", cancel, { once: true });
    try {
      this.#send({ id, method, params });
      return await reply.promise;
    } finally {
      signal?.removeEventListener("abort", cancel);
      this.#waiting.delete(id);
    }
  }

  #open(params: Record<string, unknown>, single: boolean) {
    if (this.#job || this.#console) throw new Error("Already open");
    const checkerModels = params.checkerModels ?? [];
    if (!Array.isArray(checkerModels)) throw new Error("Bad model list");
    const host: JobHost = {
      checkerModels: checkerModels.map(name),
      browser: {
        perform: async (request, signal) => {
          if (browserHostRequestProblem(request)) {
            throw new Error(
              "Invalid browser request",
            );
          }
          const result = await this.#request("browser", request, signal);
          if (!isBrowserHostResult(result, request)) {
            throw new Error(
              "Invalid browser response",
            );
          }
          return result;
        },
      },
      receipt: async (receipt) => {
        if (await this.#request("receipt", receipt) !== true) {
          throw new Error("Receipt not recorded");
        }
      },
      search: params.search === true
        ? (args, signal) => this.#request("search", args, signal)
        : undefined,
      run: async (spec, call, signal) => {
        this.#calls.set(spec.run, call);
        try {
          const result = await this.#request("run", {
            ...spec,
            tools: catalog(spec.tools),
          }, signal);
          if (
            isObjectNotArray(result) && result.labelAssumed === false &&
            result.status === "failed"
          ) {
            throw new ModelFailure("The model run failed");
          }
          if (
            !isObjectNotArray(result) || result.labelAssumed !== false ||
            result.status !== "completed"
          ) throw new Error("Model run failed");
          return typeof result.answer === "string" ? result.answer : undefined;
        } finally {
          this.#calls.delete(spec.run);
        }
      },
    };
    this.#person = name(params.person);
    if (single) {
      this.#console = new ConsoleBrowser(host.browser);
      return { tools: catalog([consoleTool]) };
    }
    this.#job = new BrowsingJob(params, host);
    const opening = this.#job.opening;
    return { ...opening, tools: catalog(opening.tools) };
  }

  async #handle(method: string, params: Record<string, unknown>) {
    if (this.#closed) throw new Error("Closed channel");
    if (method === "open" || method === "openConsole") {
      return this.#open(params, method === "openConsole");
    }
    if (this.#console) {
      if (method === "close") {
        this.close();
        return null;
      }
      if (method !== "browser") throw new Error("Unavailable console method");
      return endpointResult(this.#person, await this.#console.call(params));
    }
    const job = this.#job;
    if (!job) throw new Error("Open the job first");
    switch (method) {
      case "start": {
        const result = await job.start(params);
        return {
          ...endpointResult(this.#person, {
            view: result.view,
            label: result.label,
            done: false,
          }),
          checkpoint: result.checkpoint,
        };
      }
      case "tool": {
        const call = this.#calls.get(name(params.run));
        if (!call) throw new Error("Inactive run");
        if (params.labelAssumed !== false) {
          this.close();
          throw new Error("Unverified context");
        }
        const position = params.responsePosition;
        if (position !== undefined && typeof position !== "number") {
          throw new Error("Invalid model message position");
        }
        return endpointResult(
          this.#person,
          await call(name(params.tool), params.input, position),
        );
      }
      case "mask":
        return job.mask(name(params.words));
      case "message":
        return job.message(
          name(params.words),
          params.authorizedBy === undefined
            ? undefined
            : name(params.authorizedBy),
        );
      case "revoke":
        if (typeof params.endScope !== "boolean") {
          throw new Error("Missing scope disposition");
        }
        job.revoke(params.endScope);
        return true;
      case "passages":
        return job.passages(name(params.answer));
      case "checkpoint":
        return job.checkpoint();
      case "close":
        this.close();
        return job.checkpoint();
      default:
        throw new Error("Unknown method");
    }
  }

  /** Read the next frame without blocking a nested tool or withdrawal. */
  receive(frame: unknown): void {
    if (!isObjectNotArray(frame)) throw new Error("Invalid frame");
    if (Object.hasOwn(frame, "withdraw")) {
      if (Object.keys(frame).length !== 1) {
        throw new Error("Invalid withdrawal");
      }
      const id = name(frame.withdraw);
      const method = this.#active.get(id);
      if (!this.#active.delete(id)) return;
      if (method === "start" || method === "tool") this.#job?.interrupt();
      if (method === "browser") this.#console?.close();
      return;
    }
    const id = name(frame.id);
    if (!Object.hasOwn(frame, "method")) {
      const pending = this.#waiting.get(id);
      if (!pending) return;
      this.#waiting.delete(id);
      if (Object.hasOwn(frame, "result") && !Object.hasOwn(frame, "error")) {
        pending.resolve(frame.result);
      } else pending.reject(new Error("Callback failed"));
      return;
    }
    if (this.#seen.has(id)) throw new Error("Duplicate request");
    this.#seen.add(id);
    const method = name(frame.method);
    const params = frame.params ?? {};
    if (!isObjectNotArray(params)) throw new Error("Invalid parameters");
    this.#active.set(id, method);
    const reply = (frame: unknown) => {
      if (this.#active.delete(id)) this.#send(frame);
    };
    this.#handle(method, params).then(
      (result) => reply({ id, result }),
      () => reply({ id, error: "refused" }),
    );
  }

  /** EOF withdraws outstanding callbacks and retires all run capabilities. */
  close(): void {
    this.#closed = true;
    this.#job?.close();
    this.#console?.close();
    this.#calls.clear();
    for (const reply of this.#waiting.values()) {
      reply.reject(new Error("Disconnected"));
    }
    this.#waiting.clear();
  }
}
