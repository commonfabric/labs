import { expect } from "@std/expect";

import {
  ClaudeAgentSdkDriver,
  type ClaudeSdkAdapter,
} from "../../src/drivers/claude-agent-sdk.ts";
import type { DriverEvent } from "../../src/types.ts";
import { describe, it } from "@commonfabric/test-support/test";

const SESSION_ID = "33333333-3333-4333-8333-333333333333";
const CWD = "/work/labs";

const ASSISTANT = {
  type: "assistant",
  uuid: "assistant-1",
  session_id: SESSION_ID,
  message: { role: "assistant", content: [{ type: "text", text: "hello" }] },
  parent_tool_use_id: null,
};
const DELTA = {
  type: "stream_event",
  uuid: "delta-1",
  session_id: SESSION_ID,
  event: {
    type: "content_block_delta",
    index: 0,
    delta: { type: "text_delta", text: "hel" },
  },
  parent_tool_use_id: null,
};
const RESULT = {
  type: "result",
  subtype: "success",
  is_error: false,
  uuid: "result-1",
  session_id: SESSION_ID,
};

/** A driver over an SDK whose every query yields `messages`. */
function setup(messages: unknown[]) {
  const queries: Array<Record<string, unknown> | undefined> = [];
  const stored: Array<Record<string, unknown>> = [];
  const sdk = {
    listSessions: () => Promise.resolve([]),
    getSessionInfo: (id: string) =>
      Promise.resolve(
        id === SESSION_ID
          ? { sessionId: id, summary: "Task", cwd: CWD, lastModified: 2_000 }
          : undefined,
      ),
    getSessionMessages: () => Promise.resolve(stored),
    renameSession: () => Promise.resolve(),
    query: (params: { options?: Record<string, unknown> }) => {
      queries.push(params.options);
      const generator = (async function* () {
        for (const message of messages) yield message;
      })();
      return Object.assign(generator, {
        interrupt: () => Promise.resolve(),
        setPermissionMode: () => Promise.resolve(),
        setModel: () => Promise.resolve(),
        close: () => undefined,
      });
    },
  } as unknown as ClaudeSdkAdapter;
  const driver = new ClaudeAgentSdkDriver(
    { id: "claude:labs", driver: "claude-agent-sdk", enabled: true, cwd: CWD },
    sdk,
  );
  return { driver, queries, stored };
}

describe("ClaudeAgentSdkDriver", () => {
  describe("instance members", () => {
    describe("prompt()", () => {
      it("delivers an SDK message that is not an object without a normalized view", async () => {
        const f = setup(["keepalive", RESULT]);
        const events: DriverEvent[] = [];
        const result = await f.driver.prompt(SESSION_ID, { text: "go" }, {
          onEvent: (event) => {
            events.push(event);
          },
        });
        expect(result.status).toBe("succeeded");
        expect(events.map((event) => [event.native, event.message])).toEqual([
          ["keepalive", undefined],
          [RESULT, undefined],
        ]);
      });

      it("delivers each SDK message to `onEvent` unmodified and in order, the result last, before it resolves", async () => {
        const f = setup([ASSISTANT, RESULT]);
        const events: DriverEvent[] = [];
        const result = await f.driver.prompt(SESSION_ID, { text: "go" }, {
          onEvent: (event) => {
            events.push(event);
          },
        });
        expect(result.status).toBe("succeeded");
        expect(events.map((event) => event.sequence)).toEqual([0, 1]);
        expect(events[0].native).toBe(ASSISTANT);
        expect(events[1].native).toBe(RESULT);
        expect(events[0].nativeSessionId).toBe(SESSION_ID);
      });

      it("gives a live message the normalized view `readSession()` gives it once stored", async () => {
        const f = setup([ASSISTANT, RESULT]);
        const events: DriverEvent[] = [];
        await f.driver.prompt(SESSION_ID, { text: "go" }, {
          onEvent: (event) => {
            events.push(event);
          },
        });
        f.stored.push({ ...ASSISTANT, parent_agent_id: null });
        const snapshot = await f.driver.readSession(SESSION_ID);
        const { rawIndex: _rawIndex, ...storedView } =
          snapshot.normalizedMessages[0];
        expect(events[0].message).toEqual(storedView);
        expect(events[0].message).toEqual({
          id: "assistant-1",
          role: "assistant",
          kind: "assistant",
          createdAt: null,
          textPreview: "hello",
        });
      });

      it("delivers a result with no normalized view", async () => {
        const f = setup([RESULT]);
        const events: DriverEvent[] = [];
        await f.driver.prompt(SESSION_ID, { text: "go" }, {
          onEvent: (event) => {
            events.push(event);
          },
        });
        expect(events).toEqual([
          { nativeSessionId: SESSION_ID, sequence: 0, native: RESULT },
        ]);
      });

      it("asks the SDK for partial messages only when `partialMessages` is set, and marks each one partial", async () => {
        const f = setup([DELTA, ASSISTANT, RESULT]);
        const events: DriverEvent[] = [];
        const onEvent = (event: DriverEvent) => {
          events.push(event);
        };
        await f.driver.prompt(SESSION_ID, { text: "go" }, { onEvent });
        expect(f.queries[0]?.includePartialMessages).toBeUndefined();
        await f.driver.prompt(SESSION_ID, { text: "go" }, {
          onEvent,
          partialMessages: true,
        });
        expect(f.queries[1]?.includePartialMessages).toBe(true);
        expect(events[0].message).toEqual({
          id: "delta-1",
          role: "assistant",
          kind: "stream_event",
          createdAt: null,
          textPreview: "hel",
          partial: true,
        });
      });

      it("passes the SDK no streaming option when no `onEvent` is given", async () => {
        const f = setup([RESULT]);
        const result = await f.driver.prompt(SESSION_ID, { text: "go" }, {
          partialMessages: true,
        });
        expect(result.status).toBe("succeeded");
        expect(f.queries[0]?.includePartialMessages).toBeUndefined();
        expect(f.queries[0]?.canUseTool).toBeUndefined();
      });

      it("returns the SDK's outcome when `onEvent` throws on every event", async () => {
        const f = setup([ASSISTANT, RESULT]);
        let calls = 0;
        const result = await f.driver.prompt(SESSION_ID, { text: "go" }, {
          onEvent: () => {
            calls++;
            throw new Error("consumer failed");
          },
        });
        expect(result).toEqual({
          status: "succeeded",
          result: { completed: true },
        });
        expect(calls).toBe(2);
      });

      it("returns the SDK's outcome while an `onEvent` promise never settles", async () => {
        const f = setup([ASSISTANT, RESULT]);
        const never = Promise.withResolvers<void>();
        const result = await f.driver.prompt(SESSION_ID, { text: "go" }, {
          onEvent: () => never.promise,
        });
        expect(result.status).toBe("succeeded");
      });
    });

    describe("startSession()", () => {
      it("delivers the first turn's SDK messages to `onEvent`", async () => {
        const f = setup([ASSISTANT, RESULT]);
        const events: DriverEvent[] = [];
        const startId = "44444444-4444-4444-8444-444444444444";
        const result = await f.driver.startSession(startId, { text: "go" }, {
          onEvent: (event) => {
            events.push(event);
          },
        });
        expect(result.status).toBe("succeeded");
        expect(events.map((event) => event.native)).toEqual([
          ASSISTANT,
          RESULT,
        ]);
        expect(events[0].nativeSessionId).toBe(startId);
      });
    });
  });
});
