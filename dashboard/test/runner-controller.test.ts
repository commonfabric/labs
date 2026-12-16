import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";
import { FrameReader } from "@commonfabric/github-webhooks/relay";
import { afterEach, beforeEach, describe, it } from "@commonfabric/test-support/test";
import type { ControllerReport } from "../runner-board.ts";
import {
  CONTROLLER_QUIET_MS,
  dashboardRunnerController,
  MAX_REPORT_BYTES,
  OBSERVER_QUIET_MS,
  readReport,
  RunnerController,
} from "../runner-controller.ts";
import { controllerReport, encodeReport, FakeController } from "./runner-controller.ts";

/** When each case starts the clock. */
const NOW = Date.UTC(2026, 11, 16, 4);

/** A report of a pass that succeeded with every number given. */
const FULL = {
  atMs: NOW - 1_000,
  busy: 270,
  idle: 3,
  booting: 27,
  queued: 54,
  queuedCount: 50,
  handoff: 4,
  targetBefore: 290,
  targetAfter: 300,
  grown: 10,
  oldestQueuedSeconds: 600,
  githubRateRemaining: 13_286,
  passMs: 840,
  idlePool: 2,
  need: 330,
  have: 300,
  rogueRunnerCount: 1,
  reason: ["webhook:queued"],
  deleted: ["vm-1", "vm-2"],
  trimmed: ["vm-3"],
  errors: ["a note"],
};

/** What the controller's own encoder writes for `FULL`. */
const CONTROLLER_BYTES = [
  2, 0, 2, 0, 72, 0, 0, 1, 162, 125, 1, 202, 24, 0, 0, 1, 14, 0, 0, 0, 3, 0, 0, 0, 27, 0, 0, 0, 54, 0, 0, 0, 50,
  0, 0, 0, 4, 0, 0, 1, 34, 0, 0, 1, 44, 0, 0, 0, 10, 0, 0, 2, 88, 0, 0, 51, 230, 0, 0, 3, 72, 0, 0, 0, 2, 0, 0,
  1, 74, 0, 0, 1, 44, 0, 0, 0, 1, 4, 0, 1, 0, 14, 119, 101, 98, 104, 111, 111, 107, 58, 113, 117, 101, 117, 101,
  100, 0, 2, 0, 4, 118, 109, 45, 49, 0, 4, 118, 109, 45, 50, 0, 1, 0, 4, 118, 109, 45, 51, 0, 1, 0, 6, 97, 32,
  110, 111, 116, 101,
];

/** The report the dashboard reads from `FULL`. */
const FULL_REPORT: ControllerReport = {
  at: NOW - 1_000,
  began: NOW - 1_840,
  failure: null,
  observing: false,
  relay: true,
  busy: 270,
  idle: 3,
  // `have`, less those busy, idle and booting, and with those grown.
  requested: 300 - 270 - 3 - 27 + 10,
  handoff: 4,
  trimmed: 1,
  target: 300,
  rogue: 1,
  requestsLeft: 13_286,
  notes: ["a note"],
};

/** A report in which every number is unknown. */
const UNKNOWN = controllerReport();

/** Returns what reading `bytes` one report at a time yields, until it ends. */
async function reports(bytes: Uint8Array): Promise<(ControllerReport | null)[]> {
  const frames = new FrameReader(ReadableStream.from([bytes]));
  const read: (ControllerReport | null)[] = [];
  for (;;) {
    const report = await readReport(frames);
    if (report === undefined) return read;
    read.push(report);
  }
}

/** Returns `parts` one after another. */
function joined(...parts: Uint8Array[]): Uint8Array {
  const bytes = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let at = 0;
  for (const part of parts) {
    bytes.set(part, at);
    at += part.length;
  }
  return bytes;
}

describe("runner-controller", () => {
  let time: FakeTime;
  let errors: string[];
  const realError = console.error;

  beforeEach(() => {
    time = new FakeTime(NOW);
    errors = [];
    console.error = (...args: unknown[]) => {
      errors.push(args.map(String).join(" "));
    };
  });

  afterEach(() => {
    time.restore();
    console.error = realError;
  });

  describe("readReport()", () => {
    it("returns what a pass that succeeded reported, by the dashboard's names", async () => {
      expect(await reports(encodeReport(FULL))).toEqual([FULL_REPORT]);
    });

    it("reads what the controller's own encoder writes", async () => {
      // `encodeStatus()` in `tofu/ci-runners/controller/src/status.js` in the
      // infra repository wrote these bytes for `FULL`.
      const written = new Uint8Array(CONTROLLER_BYTES);

      expect(encodeReport(FULL)).toEqual(written);
      expect(await reports(written)).toEqual([FULL_REPORT]);
    });

    it("returns the snapshot a new connection opens with as a pass that succeeded", async () => {
      expect(await reports(encodeReport({ ...FULL, kind: 1 }))).toEqual([FULL_REPORT]);
    });

    it("returns why a pass failed, with no notes", async () => {
      const failed = encodeReport({ kind: 3, atMs: NOW, errors: ["reclaim runners: reconcile(timer) exceeded 90000 ms"] });

      expect(await reports(failed)).toEqual([{
        ...UNKNOWN,
        at: NOW,
        began: NOW,
        failure: "reclaim runners: reconcile(timer) exceeded 90000 ms",
      }]);
    });

    it("returns a failure that gives no reason as a failure all the same", async () => {
      const [report] = await reports(encodeReport({ kind: 3 }));

      expect(report?.failure).toBe("the pass failed for a reason it did not give");
    });

    it("returns `null` for a report of a kind it does not know, and reads the report after it", async () => {
      expect(await reports(joined(encodeReport({ ...FULL, kind: 4 }), encodeReport(FULL))))
        .toEqual([null, FULL_REPORT]);
    });

    it("reads the controller's role and the state of its relay, a value it does not know as neither", async () => {
      const read = await reports(joined(
        encodeReport({ role: 1, relay: 1 }),
        encodeReport({ role: 0, relay: 0 }),
        encodeReport({ role: 7, relay: 7 }),
      ));

      expect(read.map((report) => [report?.observing, report?.relay])).toEqual([
        [true, false],
        [false, null],
        [false, null],
      ]);
    });

    it("returns every number written as all ones as unknown", async () => {
      expect(await reports(encodeReport())).toEqual([UNKNOWN]);
    });

    it("returns as unknown every number a fixed section cut short does not wholly hold", async () => {
      // Ten bytes hold the time and half of the first number.
      const read = await reports(joined(
        encodeReport(FULL, { fixed: 10 }),
        encodeReport(FULL, { fixed: 0 }),
        encodeReport(FULL, { fixed: 8 + 4 * 8 }),
      ));

      expect(read).toEqual([
        { ...UNKNOWN, at: NOW - 1_000, began: NOW - 1_000, trimmed: 1, notes: ["a note"] },
        { ...UNKNOWN, trimmed: 1, notes: ["a note"] },
        {
          ...UNKNOWN,
          at: NOW - 1_000,
          began: NOW - 1_000,
          busy: 270,
          idle: 3,
          handoff: 4,
          target: 300,
          trimmed: 1,
          notes: ["a note"],
        },
      ]);
    });

    it("skips the numbers and lists it does not know, and reads the report after them", async () => {
      const longer = encodeReport(FULL, { fixed: 8 + 4 * 16 + 6, extra: [["more"], []] });

      expect(await reports(joined(longer, encodeReport()))).toEqual([FULL_REPORT, UNKNOWN]);
    });

    it("throws for a report longer than `MAX_REPORT_BYTES`, which shows that the stream is not the controller's", async () => {
      const strings = Array.from({ length: Math.ceil(MAX_REPORT_BYTES / 0xffff) }, () => "x".repeat(0xffff));

      await expect(reports(encodeReport({ errors: strings }))).rejects.toThrow(
        `a report of more than ${MAX_REPORT_BYTES} bytes is longer than the controller writes`,
      );
      expect(await reports(encodeReport({ errors: strings.slice(2) }))).toHaveLength(1);
    });

    it("returns `undefined` when the stream ends partway through a report", async () => {
      const whole = encodeReport(FULL);

      // Lengths that end in the head, in the fixed section, just after the
      // count of lists, inside a list's count, and inside the last string.
      for (const length of [0, 3, 5, 40, 78, 79, whole.length - 1]) {
        expect(await reports(whole.subarray(0, length))).toEqual([]);
      }
    });
  });

  describe("RunnerController", () => {
    describe("constructor()", () => {
      it("follows no controller when given no way to connect", async () => {
        const controller = new RunnerController();

        await controller.connect();
        expect(controller.state).toBeNull();
      });
    });

    describe("instance members", () => {
      describe("state", () => {
        it("says the controller is not heard before it reports, even with a connection open", async () => {
          const fake = new FakeController();

          expect(fake.controller.state).toEqual({ heard: false, latest: null });
          await fake.controller.connect();
          expect(fake.controller.state).toEqual({ heard: false, latest: null });
        });

        it("holds the latest report", async () => {
          const fake = new FakeController();
          await fake.controller.connect();

          await fake.report(FULL);

          expect(fake.controller.state).toEqual({ heard: true, latest: FULL_REPORT });
        });

        it("holds a failure that follows a pass", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);

          await fake.report({ kind: 3, errors: ["list runners: timed out"] });

          expect(fake.controller.state).toEqual({
            heard: true,
            latest: { ...UNKNOWN, at: NOW, began: NOW, failure: "list runners: timed out" },
          });
        });

        it("keeps the report held over the one a new connection opens with when either does not say when its pass ended", async () => {
          for (const [held, opening] of [[undefined, NOW], [NOW, undefined]]) {
            const fake = new FakeController();
            await fake.controller.connect();
            await fake.write(encodeReport({ kind: 3, atMs: held, errors: ["x"] }));
            await fake.end();
            await fake.controller.connect();
            let calls = 0;
            fake.controller.listen(() => calls++);

            await fake.write(joined(encodeReport({ ...FULL, kind: 1, atMs: opening }), encodeReport({ kind: 3, errors: ["y"] })));

            expect([calls, fake.controller.state?.latest?.failure]).toEqual([1, "y"]);
          }
        });

        it("keeps a failure over the earlier pass a new connection opens with", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report({ kind: 3, errors: ["list runners: timed out"] });
          await fake.end();
          await fake.controller.connect();
          let calls = 0;
          fake.controller.listen(() => calls++);

          await fake.write(joined(encodeReport({ ...FULL, kind: 1 }), encodeReport({ ...FULL, atMs: NOW + 1 })));

          expect(calls).toBe(1);
          expect(fake.controller.state?.latest).toEqual({ ...FULL_REPORT, at: NOW + 1, began: NOW - 839 });
        });

        it("holds a later report of a pass that ended before the one held, as when the controller's clock is set back", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);

          await fake.report({ ...FULL, atMs: NOW - 5_000 });

          expect(fake.controller.state?.latest?.at).toBe(NOW - 5_000);
        });

        it("reads a report that arrives a byte at a time", async () => {
          const fake = new FakeController();
          await fake.controller.connect();

          await fake.write(encodeReport(FULL), 1);

          expect(fake.controller.state?.latest).toEqual(FULL_REPORT);
        });

        it("says the controller is not heard once its latest pass ended `CONTROLLER_QUIET_MS` ago", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);

          time.tick(CONTROLLER_QUIET_MS - 1_001);
          expect(fake.controller.state?.heard).toBe(true);
          time.tick(1);
          expect(fake.controller.state).toEqual({ heard: false, latest: FULL_REPORT });
        });

        it("says the controller is not heard when it opens a connection with a pass that ended long ago", async () => {
          const fake = new FakeController();
          await fake.controller.connect();

          await fake.report({ ...FULL, kind: 1, atMs: NOW - CONTROLLER_QUIET_MS });

          expect(fake.controller.state?.heard).toBe(false);
        });

        it("says the controller is not heard when its latest pass gives no time", async () => {
          const fake = new FakeController();
          await fake.controller.connect();

          await fake.write(encodeReport({ idle: 1 }));

          expect(fake.controller.state).toEqual({ heard: false, latest: { ...UNKNOWN, idle: 1 } });
        });

        it("hears a controller that only observes for `OBSERVER_QUIET_MS`, keeping its connection open", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report({ role: 1 });

          // The server's tick calls `connect()` every fifteen seconds.
          for (let left = OBSERVER_QUIET_MS - 1; left > 0; left -= 15_000) {
            time.tick(Math.min(15_000, left));
            await fake.controller.connect();
          }
          expect([fake.controller.state?.heard, fake.connections]).toEqual([true, 1]);
          time.tick(1);
          expect(fake.controller.state?.heard).toBe(false);
        });

        it("says the controller is not heard once its connection ends", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);

          await fake.end();

          expect(fake.controller.state).toEqual({ heard: false, latest: FULL_REPORT });
        });
      });

      describe("listen()", () => {
        it("calls each listener on each report, and when the connection ends, until it stops listening", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          let calls = 0;
          const stop = fake.controller.listen(() => calls++);

          await fake.report(FULL);
          await fake.report(FULL);
          expect(calls).toBe(2);
          await fake.end();
          expect(calls).toBe(3);
          stop();
          await fake.controller.connect();
          await fake.report(FULL);
          expect(calls).toBe(3);
        });

        it("calls no listener for a report of a kind it does not know", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          let calls = 0;
          fake.controller.listen(() => calls++);

          await fake.write(joined(encodeReport({ kind: 9 }), encodeReport({ kind: 3, errors: ["x"] })));

          expect(calls).toBe(1);
          expect(fake.controller.state?.latest?.failure).toBe("x");
        });
      });

      describe("connect()", () => {
        it("opens one connection however often it is called while one is open", async () => {
          const fake = new FakeController();

          await Promise.all([fake.controller.connect(), fake.controller.connect()]);
          await fake.controller.connect();

          expect(fake.connections).toBe(1);
        });

        it("ends a connection that has carried nothing for `CONTROLLER_QUIET_MS`, and opens another on the next call", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);
          time.tick(CONTROLLER_QUIET_MS - 1);
          await fake.controller.connect();
          await fake.report();
          expect(fake.controller.state?.heard).toBe(true);
          time.tick(CONTROLLER_QUIET_MS);
          const closed = fake.closed();

          await fake.controller.connect();
          await closed;
          expect(fake.connections).toBe(1);
          await fake.controller.connect();
          expect(fake.connections).toBe(2);
        });

        it("leaves a connection that ends for the next call to replace", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);

          await fake.end();
          expect(fake.connections).toBe(1);
          await fake.controller.connect();
          expect(fake.connections).toBe(2);
        });

        it("logs a connection that fails, and leaves it for the next call to replace", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);

          await fake.fail(new Error("connection reset"));

          expect(errors).toEqual(["CI runner controller: the connection failed: connection reset"]);
          expect(fake.connections).toBe(1);
          expect(fake.controller.state).toEqual({ heard: false, latest: FULL_REPORT });
        });

        it("logs a connection refused, and not again until one has opened", async () => {
          const fake = new FakeController();
          fake.refusing = true;

          await fake.controller.connect();
          await fake.controller.connect();
          expect(errors).toEqual(["CI runner controller: could not connect: connection refused"]);
          fake.refusing = false;
          await fake.controller.connect();
          await fake.end();
          fake.refusing = true;
          await fake.controller.connect();
          expect(errors.length).toBe(2);
        });
      });
    });
  });

  describe("dashboardRunnerController()", () => {
    it("follows no controller when `CI_RUNNER_CONTROLLER_STATUS` is empty", () => {
      const before = Deno.env.get("CI_RUNNER_CONTROLLER_STATUS");
      Deno.env.set("CI_RUNNER_CONTROLLER_STATUS", "");
      try {
        expect(dashboardRunnerController().state).toBeNull();
      } finally {
        if (before === undefined) Deno.env.delete("CI_RUNNER_CONTROLLER_STATUS");
        else Deno.env.set("CI_RUNNER_CONTROLLER_STATUS", before);
      }
    });

    it("follows a controller, by default the stage cluster's", () => {
      const before = Deno.env.get("CI_RUNNER_CONTROLLER_STATUS");
      Deno.env.delete("CI_RUNNER_CONTROLLER_STATUS");
      try {
        expect(dashboardRunnerController().state).toEqual({ heard: false, latest: null });
      } finally {
        if (before !== undefined) Deno.env.set("CI_RUNNER_CONTROLLER_STATUS", before);
      }
    });
  });
});
