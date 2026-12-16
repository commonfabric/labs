import { expect } from "@std/expect";

import type { DriverEvent } from "../../src/types.ts";
import { startFakeCodexDriver } from "./fake-codex-app-server.ts";
import { describe, it } from "@commonfabric/test-support/test";

const LIMITS = [{
  window: "five-hour",
  usedPercent: 42,
  resetsAt: "2027-01-15T08:00:00.000Z",
  status: "allowed",
}, {
  window: "seven-day",
  usedPercent: 7.5,
  resetsAt: "2027-01-21T02:53:20.000Z",
  status: "allowed",
}];

describe("CodexAppServerDriver", () => {
  describe("instance members", () => {
    describe("source", () => {
      it("reports that the driver reads subscription limits", async () => {
        const f = await startFakeCodexDriver();
        try {
          expect(f.driver.source.capabilities.usage).toBe(true);
        } finally {
          await f.stop();
        }
      });
    });

    describe("readUsage()", () => {
      it("returns the account's primary and secondary limits with the server's answer", async () => {
        const f = await startFakeCodexDriver();
        try {
          const usage = await f.driver.readUsage();
          expect(usage?.limits).toEqual(LIMITS);
          expect(
            (usage?.native as { rateLimits: { planType: string } }).rateLimits
              .planType,
          ).toBe("pro");
        } finally {
          await f.stop();
        }
      });

      it("returns `null` when the server reports no limits", async () => {
        const f = await startFakeCodexDriver(["--no-limits"]);
        try {
          expect(await f.driver.readUsage()).toBeNull();
        } finally {
          await f.stop();
        }
      });

      it("returns `null` when the server refuses to read the limits", async () => {
        const f = await startFakeCodexDriver(["--limits-refused"]);
        try {
          expect(await f.driver.readUsage()).toBeNull();
        } finally {
          await f.stop();
        }
      });
    });

    describe("prompt()", () => {
      it("delivers an `account/rateLimits/updated` notification to `onEvent` with the limits as `usage` and no message", async () => {
        const f = await startFakeCodexDriver();
        try {
          const events: DriverEvent[] = [];
          await f.driver.prompt("thread-1", { text: "report limits" }, {
            onEvent: (event) => {
              events.push(event);
            },
          });
          const reports = events.filter((event) => event.usage);
          expect(reports.length).toBe(1);
          expect(reports[0].usage?.limits).toEqual(LIMITS);
          expect((reports[0].native as { method: string }).method).toBe(
            "account/rateLimits/updated",
          );
          expect("message" in reports[0]).toBe(false);
          expect(events.map((event) => event.sequence)).toEqual(
            events.map((_, index) => index),
          );
        } finally {
          await f.stop();
        }
      });

      it("delivers an `account/rateLimits/updated` notification that arrives before Codex names the turn after the turn's notifications that arrived before it", async () => {
        const f = await startFakeCodexDriver();
        try {
          const events: DriverEvent[] = [];
          await f.driver.prompt("thread-1", { text: "report limits early" }, {
            onEvent: (event) => {
              events.push(event);
            },
          });
          expect(
            events.map((event) => (event.native as { method: string }).method),
          ).toEqual([
            "turn/started",
            "account/rateLimits/updated",
            "turn/completed",
          ]);
          expect(events[1].usage?.limits).toEqual(LIMITS);
        } finally {
          await f.stop();
        }
      });

      it("delivers no `usage` with a thread's own notifications", async () => {
        const f = await startFakeCodexDriver();
        try {
          const events: DriverEvent[] = [];
          await f.driver.prompt("thread-1", { text: "stream" }, {
            onEvent: (event) => {
              events.push(event);
            },
          });
          expect(events.length).toBe(5);
          expect(events.some((event) => "usage" in event)).toBe(false);
        } finally {
          await f.stop();
        }
      });
    });
  });
});
