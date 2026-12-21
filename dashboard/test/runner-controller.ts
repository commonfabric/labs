/**
 * A stand-in for the controller that sizes the `cf-spot` fleet, for the tests
 * of what the dashboard does with its status stream: it accepts connections,
 * writes each report to the connection open as the controller lays it out,
 * and ends or breaks the connection when asked. As a Deno TCP connection
 * does, a connection whose stream has ended or been cancelled throws when it
 * is closed.
 */

import type { RelayConnection } from "@commonfabric/github-webhooks/relay";
import type { ControllerReport } from "../runner-board.ts";
import { RunnerController } from "../runner-controller.ts";

const ENCODER = new TextEncoder();

/**
 * The numbers of a report's fixed section after the time the pass ended, in
 * the order the controller writes them.
 */
const NUMBERS = [
  "busy",
  "idle",
  "booting",
  "queued",
  "queuedCount",
  "handoff",
  "targetBefore",
  "targetAfter",
  "grown",
  "oldestQueuedSeconds",
  "githubRateRemaining",
  "passMs",
  "idlePool",
  "need",
  "have",
  "rogueRunnerCount",
  "pending",
] as const;

/** The lists of a report, in the order the controller writes them. */
const LISTS = ["reason", "deleted", "trimmed", "errors", "idleVms", "bootingVms", "otherVms"] as const;

/** What a report says, by the names the controller gives its fields. */
export type ReportFields =
  & { readonly kind?: number; readonly role?: number; readonly relay?: number; readonly atMs?: number }
  & { readonly [name in (typeof NUMBERS)[number]]?: number }
  & { readonly [name in (typeof LISTS)[number]]?: readonly string[] };

/**
 * Returns a report as the controller writes it: of kind 2, a pass that
 * succeeded, by a controller that acts and is connected to its relay, unless `fields`
 * says otherwise, with each number `fields` leaves out unknown. With
 * `fixed`, the fixed section is that many bytes long, cut short or padded
 * with bytes the dashboard does not know; with `lists`, only that many of its
 * lists are written, as an earlier controller writes; with `extra`, further
 * lists follow.
 */
export function encodeReport(
  fields: ReportFields = {},
  { fixed, lists: written = LISTS.length, extra = [] }: {
    readonly fixed?: number;
    readonly lists?: number;
    readonly extra?: readonly (readonly string[])[];
  } = {},
): Uint8Array {
  const whole = new Uint8Array(8 + 4 * NUMBERS.length);
  const view = new DataView(whole.buffer);
  view.setBigUint64(0, fields.atMs === undefined ? 0xffffffffffffffffn : BigInt(fields.atMs));
  NUMBERS.forEach((name, k) => view.setUint32(8 + 4 * k, fields[name] ?? 0xffffffff));
  const section = new Uint8Array(fixed ?? whole.length).fill(0xaa);
  section.set(whole.subarray(0, Math.min(whole.length, section.length)));
  const lists = [...LISTS.slice(0, written).map((name) => fields[name] ?? []), ...extra];
  const parts: number[] = [];
  const add = (bytes: Iterable<number>) => {
    for (const byte of bytes) parts.push(byte);
  };
  add([fields.kind ?? 2, fields.role ?? 0, fields.relay ?? 2, section.length >> 8, section.length & 0xff]);
  add(section);
  add([lists.length]);
  for (const list of lists) {
    add([list.length >> 8, list.length & 0xff]);
    for (const string of list) {
      const bytes = ENCODER.encode(string);
      add([bytes.length >> 8, bytes.length & 0xff]);
      add(bytes);
    }
  }
  return new Uint8Array(parts);
}

/**
 * Returns what the dashboard reads of a report of a pass that succeeded, by
 * a controller that acts and is connected to its relay, giving no numbers but those
 * `fields` gives.
 */
export function controllerReport(fields: Partial<ControllerReport> = {}): ControllerReport {
  return {
    at: null,
    failure: null,
    observing: false,
    relay: true,
    idleVms: null,
    bootingVms: null,
    otherVms: null,
    entered: {},
    requested: null,
    rogue: null,
    requestsLeft: null,
    notes: [],
    ...fields,
  };
}

/** One connection the stand-in accepted. */
interface Accepted {
  writer: WritableStreamDefaultWriter<Uint8Array>;
  closed: PromiseWithResolvers<void>;
}

/** The controller, as far as the dashboard sees it. */
export class FakeController {
  #accepted: Accepted[] = [];
  #refusing = false;
  #controller: RunnerController;

  /** Constructs an instance with a reader of its stream that connects to it. */
  constructor() {
    this.#controller = new RunnerController(() => this.#accept());
  }

  /** The reader of the stream connected to this controller. */
  get controller(): RunnerController {
    return this.#controller;
  }

  /** How many connections the reader has opened. */
  get connections(): number {
    return this.#accepted.length;
  }

  /** Sets whether a connection asked for is refused. */
  set refusing(refusing: boolean) {
    this.#refusing = refusing;
  }

  /**
   * Writes a report holding `fields` to the connection open, of a pass that
   * ended now unless `fields` says when, and resolves once the reader has
   * told its listeners of it.
   */
  report(fields: ReportFields = {}): Promise<void> {
    return this.write(encodeReport({ atMs: Date.now(), ...fields }));
  }

  /**
   * Writes `bytes` to the connection open, in pieces of `piece` bytes, and
   * resolves once the reader has next told its listeners of a change.
   */
  write(bytes: Uint8Array, piece = Infinity): Promise<void> {
    const open = this.#accepted.at(-1);
    if (open === undefined) throw new Error("no connection is open");
    const told = Promise.withResolvers<void>();
    const stop = this.#controller.listen(() => {
      stop();
      told.resolve();
    });
    for (let at = 0; at < bytes.length; at += piece) {
      void open.writer.write(bytes.slice(at, at + piece));
    }
    return told.promise;
  }

  /**
   * Resolves once the reader has closed the connection open when this is
   * called.
   */
  closed(): Promise<void> {
    const open = this.#accepted.at(-1);
    if (open === undefined) throw new Error("no connection is open");
    return open.closed.promise;
  }

  /**
   * Ends the connection open, and resolves once the reader has closed its
   * end.
   */
  async end(): Promise<void> {
    const open = this.#accepted.at(-1);
    if (open === undefined) throw new Error("no connection is open");
    void open.writer.close();
    await open.closed.promise;
  }

  /**
   * Breaks the connection open, so that reading it fails with `error`, and
   * resolves once the reader has closed its end.
   */
  async fail(error: Error): Promise<void> {
    const open = this.#accepted.at(-1);
    if (open === undefined) throw new Error("no connection is open");
    void open.writer.abort(error).catch(() => {});
    await open.closed.promise;
  }

  /** Helper for the reader's connect, which accepts a connection. */
  #accept(): Promise<RelayConnection> {
    if (this.#refusing) {
      return Promise.reject(new Error("connection refused"));
    }
    const closed = Promise.withResolvers<void>();
    const { readable, writable } = new TransformStream<Uint8Array>();
    this.#accepted.push({ writer: writable.getWriter(), closed });
    const source = readable.getReader();
    let ended = false;
    return Promise.resolve({
      readable: new ReadableStream<Uint8Array>({
        async pull(controller) {
          const { done, value } = await source.read();
          if (done) {
            ended = true;
            controller.close();
          } else {
            controller.enqueue(value);
          }
        },
        cancel(reason) {
          ended = true;
          return source.cancel(reason);
        },
      }),
      close: () => {
        closed.resolve();
        if (ended) throw new Deno.errors.BadResource("the connection is already closed");
      },
    });
  }
}
