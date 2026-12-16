import { expect } from "@std/expect";

import {
  ClaudeAgentSdkDriver,
  type ClaudeSdkAdapter,
} from "../../src/drivers/claude-agent-sdk.ts";
import type { DriverEvent } from "../../src/types.ts";
import { describe, it } from "@commonfabric/test-support/test";

const SESSION_ID = "55555555-5555-4555-8555-555555555555";
const CWD = "/work/labs";

const SUCCESS = {
  type: "result",
  subtype: "success",
  is_error: false,
  uuid: "result-success",
  session_id: SESSION_ID,
};

function rateLimitEvent(info: Record<string, unknown>) {
  return {
    type: "rate_limit_event",
    uuid: "limit-1",
    session_id: SESSION_ID,
    rate_limit_info: info,
  };
}

/** A driver over an SDK whose query yields `messages`. */
function setup(messages: unknown[]) {
  const sdk = {
    listSessions: () => Promise.resolve([]),
    getSessionInfo: (id: string) =>
      Promise.resolve(
        id === SESSION_ID
          ? { sessionId: id, summary: "Task", cwd: CWD, lastModified: 2_000 }
          : undefined,
      ),
    getSessionMessages: () => Promise.resolve([]),
    renameSession: () => Promise.resolve(),
    query: () =>
      Object.assign(
        (async function* () {
          yield* messages;
        })(),
        {
          interrupt: () => Promise.resolve(),
          setPermissionMode: () => Promise.resolve(),
          setModel: () => Promise.resolve(),
          close: () => undefined,
        },
      ),
  } as unknown as ClaudeSdkAdapter;
  return new ClaudeAgentSdkDriver(
    { id: "claude:labs", driver: "claude-agent-sdk", enabled: true, cwd: CWD },
    sdk,
  );
}

async function eventsOf(driver: ClaudeAgentSdkDriver): Promise<DriverEvent[]> {
  const events: DriverEvent[] = [];
  await driver.prompt(SESSION_ID, { text: "go" }, {
    onEvent: (event) => {
      events.push(event);
    },
  });
  return events;
}

describe("ClaudeAgentSdkDriver", () => {
  describe("instance members", () => {
    describe("prompt()", () => {
      it("delivers a `rate_limit_event` to `onEvent` with its limit as `usage`: the share used as a percentage and the reset as an instant", async () => {
        const limit = rateLimitEvent({
          status: "allowed_warning",
          rateLimitType: "seven_day",
          utilization: 0.82,
          resetsAt: 1797811200,
        });
        const events = await eventsOf(setup([limit, SUCCESS]));
        expect(events[0].usage).toEqual({
          limits: [{
            window: "seven-day",
            usedPercent: 82,
            resetsAt: "2026-12-21T00:00:00.000Z",
            status: "warning",
          }],
          native: limit,
        });
        expect("message" in events[0]).toBe(false);
        expect("usage" in events[1]).toBe(false);
      });

      it("reports `null` for the share and the reset an event leaves out", async () => {
        const events = await eventsOf(
          setup([rateLimitEvent({ status: "rejected" }), SUCCESS]),
        );
        expect(events[0].usage?.limits).toEqual([{
          window: "unknown",
          usedPercent: null,
          resetsAt: null,
          status: "rejected",
        }]);
      });
    });

    describe("source", () => {
      it("reports that the driver reads subscription limits", () => {
        expect(setup([SUCCESS]).source.capabilities.usage).toBe(true);
      });
    });

    describe("readUsage()", () => {
      it("returns `null` before any query has reported a limit", async () => {
        const driver = setup([SUCCESS]);
        await eventsOf(driver);
        expect(await driver.readUsage()).toBeNull();
      });

      it("returns the last limit reported for each window, with each one's event, for a prompt without `onEvent` too", async () => {
        const reported = [
          rateLimitEvent({ status: "allowed", rateLimitType: "five_hour" }),
          rateLimitEvent({ status: "allowed", rateLimitType: "seven_day" }),
          rateLimitEvent({ status: "rejected", rateLimitType: "five_hour" }),
        ];
        const driver = setup([...reported, SUCCESS]);
        await driver.prompt(SESSION_ID, { text: "go" });
        const usage = await driver.readUsage();
        expect(
          usage?.limits.map((limit) => [limit.window, limit.status]),
        ).toEqual([["five-hour", "rejected"], ["seven-day", "allowed"]]);
        expect(usage?.native).toEqual([reported[2], reported[1]]);
      });
    });
  });
});
