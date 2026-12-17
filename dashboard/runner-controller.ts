/**
 * Follows the status stream of the controller that sizes the `cf-spot` fleet
 * of CI runners. The controller writes a report of each of its passes to
 * every TCP connection open to its status port: first one of its last pass
 * that succeeded, then one for each pass as it ends. A pass starts a minute
 * after the last at most, or four minutes for a controller that only
 * observes, and takes 90 seconds at most. It reads nothing from a
 * connection. The controller is described in `tofu/ci-runners/README.md`
 * in the infra repository, and its stream in
 * `tofu/ci-runners/controller/status.md` there.
 *
 * A report is a head of five bytes (its kind, the controller's role, the
 * state of its relay, and the length of the fixed section), the fixed
 * section of numbers, a count of lists, and the lists of strings. Every
 * number is big-endian. A number is unknown when it is all ones, or when the
 * fixed section does not wholly hold it, so that either side can add fields
 * without the other knowing them.
 */

import {
  FrameReader,
  type RelayConnect,
  type RelayConnection,
  relayAddress,
} from "@commonfabric/github-webhooks/relay";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import type { ControllerReport, ControllerState } from "./runner-board.ts";

/**
 * How long ago the latest pass of a controller that acts may have ended for the
 * dashboard to count as connected to it, and how long a connection to it may
 * carry nothing before it is ended: twice the longest two passes can end apart.
 * A pass starts a minute after the last at most, and takes 90 seconds at most.
 */
export const CONTROLLER_QUIET_MS = 2 * (60_000 + 90_000);

/** As `CONTROLLER_QUIET_MS`, for a controller that only observes, whose passes start four minutes apart at most. */
export const OBSERVER_QUIET_MS = 2 * (4 * 60_000 + 90_000);

/**
 * The longest report a reader accepts. The controller cuts each string it
 * writes to 16,383 code points, and writes a handful of them, so a longer
 * report shows that the stream is not the controller's.
 */
export const MAX_REPORT_BYTES = 1024 * 1024;

const DECODER = new TextDecoder();

/**
 * Reads the controller's next report from `frames`, and returns it, `null`
 * for a report of a kind the dashboard does not know, or `undefined` when the
 * stream ends before a whole report has arrived. Throws for a report longer
 * than `MAX_REPORT_BYTES`.
 */
export async function readReport(
  frames: FrameReader,
): Promise<ControllerReport | null | undefined> {
  let left = MAX_REPORT_BYTES;
  const read = (length: number) => {
    left -= length;
    if (left < 0) throw new Error(`a report of more than ${MAX_REPORT_BYTES} bytes is longer than the controller writes`);
    return frames.read(length);
  };
  // A count or a length of two bytes.
  const short = async () => {
    const bytes = await read(2);
    return bytes === undefined ? undefined : (bytes[0] << 8) | bytes[1];
  };
  const head = await read(5);
  if (head === undefined) return undefined;
  const [kind, role, relay] = head;
  const length = (head[3] << 8) | head[4];
  // The fixed section, and the count of the lists after it.
  const rest = await read(length + 1);
  if (rest === undefined) return undefined;
  const lists: string[][] = [];
  for (let count = rest[length]; count > 0; count--) {
    const strings: string[] = [];
    const size = await short();
    if (size === undefined) return undefined;
    for (let i = 0; i < size; i++) {
      const bytes = await short().then((n) => n === undefined ? undefined : read(n));
      if (bytes === undefined) return undefined;
      strings.push(DECODER.decode(bytes));
    }
    lists.push(strings);
  }
  // A report of a pass that failed is of kind 3, and of one that succeeded,
  // of kind 1 when it is the last before the connection opened, and of kind 2
  // otherwise.
  if (kind < 1 || kind > 3) return null;
  const fixed = new DataView(rest.buffer, rest.byteOffset, length);
  // The fixed section holds the time the pass ended, in eight bytes, then
  // numbers of four bytes each, the `index`th of them here.
  const number = (index: number): number | null => {
    const at = 8 + 4 * index;
    if (at + 4 > length) return null;
    const value = fixed.getUint32(at);
    return value === 0xffffffff ? null : value;
  };
  const time = length >= 8 ? fixed.getBigUint64(0) : 0xffffffffffffffffn;
  const at = time === 0xffffffffffffffffn ? null : Number(time);
  const [, , , errors = [], idleVms = null, bootingVms = null, otherVms = null] = lists;
  // The VMs requested are those the instance group had yet to make as the
  // pass began, and those the pass added. A controller that does not say how
  // many the group had yet to make counts them among the VMs it counts
  // against what the jobs need, with those busy, idle or starting, and those
  // in a state it does not know.
  const [busy, idle, booting, have, grown, pending] = [number(0), number(1), number(2), number(14), number(8), number(16)];
  const requested = grown === null
    ? null
    : pending !== null
    ? pending + grown
    : busy === null || idle === null || booting === null || have === null
    ? null
    : Math.max(0, have - busy - idle - booting + grown);
  return {
    at,
    failure: kind === 3 ? errors[0] ?? "failed, with no reason given" : null,
    observing: role === 1,
    relay: relay === 2 ? true : relay === 1 ? false : null,
    idleVms,
    bootingVms,
    otherVms,
    requested,
    rogue: number(15),
    requestsLeft: number(10),
    notes: kind === 3 ? [] : errors,
  };
}

/** The controller's status stream, and what it reported last. */
export class RunnerController {
  #connect: RelayConnect | undefined;
  #listeners = new Set<() => void>();
  #frames: FrameReader | undefined;
  #opening: Promise<void> | undefined;
  #refused = false;
  #readAt = -Infinity;
  #latest: ControllerReport | null = null;
  #pass: ControllerReport | null = null;

  /**
   * Constructs an instance which opens its connections through `connect`, or
   * which follows no controller when `connect` is undefined.
   */
  constructor(connect?: RelayConnect) {
    this.#connect = connect;
  }

  /**
   * What the dashboard knows of the controller, or `null` when it follows none.
   * The dashboard is connected while a connection to the controller is open and
   * its latest pass ended, by its own clock, less than `CONTROLLER_QUIET_MS`
   * ago, or `OBSERVER_QUIET_MS` for a controller that only observes. The
   * controller opens each connection with its last pass that succeeded, which
   * may be long past, so it is when the pass ended that counts, not when the
   * report arrived. The latest pass that succeeded is given only while it ended
   * as recently as that.
   */
  get state(): ControllerState | null {
    if (this.#connect === undefined) return null;
    const recent = (report: ControllerReport | null) => {
      const at = report?.at ?? null;
      return at !== null && Date.now() - at < this.#quietMs;
    };
    return {
      connected: this.#frames !== undefined && recent(this.#latest),
      latest: this.#latest,
      pass: recent(this.#pass) ? this.#pass : null,
    };
  }

  /**
   * Calls `listener` whenever what the dashboard knows of the controller
   * changes, other than by time passing, until the function this returns is
   * called.
   */
  listen(listener: () => void): () => void {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  /**
   * Opens a connection to the controller unless one is open or opening, and
   * resolves once the attempt has opened one or failed. A connection that
   * cannot be opened is left for the next call, and logged unless the attempt
   * before it failed too. An open connection that has carried nothing for
   * `CONTROLLER_QUIET_MS`, or `OBSERVER_QUIET_MS` for a controller that only
   * observes, is ended, for the next call to replace. Its latest pass is no
   * newer, so the dashboard no longer counts as connected by then.
   */
  connect(): Promise<void> {
    const frames = this.#frames;
    if (frames !== undefined) {
      if (Date.now() - this.#readAt >= this.#quietMs) frames.cancel();
      return Promise.resolve();
    }
    const connect = this.#connect;
    if (connect === undefined) return Promise.resolve();
    this.#opening ??= connect().then(
      (connection) => {
        this.#refused = false;
        void this.#read(connection);
      },
      (error) => {
        if (this.#refused) return;
        this.#refused = true;
        console.error("CI runner controller: could not connect:", describeFailure(error));
      },
    ).finally(() => {
      this.#opening = undefined;
    });
    return this.#opening;
  }

  /**
   * Helper for `state` and `connect()`, which returns how long the controller
   * may go quiet: `CONTROLLER_QUIET_MS`, or `OBSERVER_QUIET_MS` for one that
   * only observes.
   */
  get #quietMs(): number {
    return this.#latest?.observing ? OBSERVER_QUIET_MS : CONTROLLER_QUIET_MS;
  }

  /**
   * Helper for `connect()`, which reads `connection` until it ends, holds
   * each report, and tells the listeners of each, and of the connection's
   * end. The report a connection opens with, the controller's last pass that
   * succeeded, is held only if that pass ended after the one held, so that a
   * failure since is kept; when either does not say when it ended, the one
   * held is kept. The latest report of a pass that succeeded is held as well.
   */
  async #read(connection: RelayConnection): Promise<void> {
    const frames = new FrameReader(connection.readable);
    this.#frames = frames;
    this.#readAt = Date.now();
    let first = true;
    try {
      for (;;) {
        const report = await readReport(frames);
        if (report === undefined) break;
        this.#readAt = Date.now();
        const held = this.#latest;
        const at = report?.at ?? null;
        const older = first && held !== null && (at === null || held.at === null || at < held.at);
        first = false;
        if (report === null || older) continue;
        this.#latest = report;
        if (report.failure === null) this.#pass = report;
        this.#tell();
      }
    } catch (error) {
      console.error("CI runner controller: the connection failed:", describeFailure(error));
    } finally {
      this.#frames = undefined;
      frames.release();
      try {
        connection.close();
      } catch {
        // A connection whose stream has ended is already closed.
      }
    }
    this.#tell();
  }

  /** Helper for `#read()`, which calls every listener. */
  #tell(): void {
    for (const listener of this.#listeners) listener();
  }
}

/**
 * Returns the controller's status stream for the running dashboard, at the
 * `host:port` the `CI_RUNNER_CONTROLLER_STATUS` environment variable names, by
 * default the address of its Service in the stage cluster, which only the
 * dashboard's pod there may reach. An empty `CI_RUNNER_CONTROLLER_STATUS`
 * follows no controller. Nothing connects until the server calls
 * `connect()`.
 */
export function dashboardRunnerController(): RunnerController {
  return new RunnerController(relayAddress(
    Deno.env.get("CI_RUNNER_CONTROLLER_STATUS") ??
      "ci-runner-controller-status.ci-runner-controller.svc.cluster.local:8090",
  ));
}
