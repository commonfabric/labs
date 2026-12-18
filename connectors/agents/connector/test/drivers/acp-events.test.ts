import { expect } from "@std/expect";
import type {
  LoadSessionResponse,
  PromptResponse,
  SessionNotification,
} from "@agentclientprotocol/sdk";

import { AcpDriver, type AcpTransport } from "../../src/drivers/acp.ts";
import type { DriverEvent, NativeSessionSnapshot } from "../../src/types.ts";
import { describe, it } from "@commonfabric/test-support/test";

const CHUNK: SessionNotification = {
  sessionId: "session-1",
  update: {
    sessionUpdate: "agent_message_chunk",
    content: { type: "text", text: "hello" },
  },
};
const TOOL: SessionNotification = {
  sessionId: "session-1",
  update: { sessionUpdate: "tool_call", toolCallId: "tool-1", title: "Run ls" },
};

/**
 * A started driver over a transport whose prompt sends `updates` and whose
 * load replays `replay`, with the transport's `calls` in order. With `held`,
 * a prompt sends nothing and stays open until the test settles `prompt`, and
 * a load stays open, once it has replayed, until the test settles `load`;
 * `loading` resolves when a load begins. With `loads` false, the agent
 * advertises no load.
 */
async function setup(
  updates: SessionNotification[],
  replay: SessionNotification[] = [],
  { resumes = false, held = false, loads = true } = {},
) {
  let notify: (notification: SessionNotification) => void = () => {};
  const calls: string[] = [];
  const prompt = Promise.withResolvers<PromptResponse>();
  const load = Promise.withResolvers<LoadSessionResponse>();
  const loading = Promise.withResolvers<void>();
  const transport: AcpTransport = {
    setSessionUpdateSink(sink) {
      notify = sink;
    },
    initialize: () =>
      Promise.resolve({
        protocolVersion: 1,
        agentCapabilities: {
          loadSession: loads,
          sessionCapabilities: { list: {}, ...(resumes ? { resume: {} } : {}) },
        },
      }),
    newSession: () => Promise.resolve({ sessionId: "minted" }),
    listSessions: () =>
      Promise.resolve({
        sessions: [{ sessionId: "session-1", cwd: "/work/labs" }],
      }),
    loadSession: () => {
      calls.push("load");
      loading.resolve();
      for (const notification of replay) notify(notification);
      return held ? load.promise : Promise.resolve({});
    },
    resumeSession: () => {
      calls.push("resume");
      return Promise.resolve({});
    },
    prompt: () => {
      calls.push("prompt");
      if (held) return prompt.promise;
      for (const notification of updates) notify(notification);
      return Promise.resolve({ stopReason: "end_turn" });
    },
    cancel: () => Promise.resolve(),
    setSessionMode: () => Promise.resolve({}),
    setSessionConfigOption: () => Promise.resolve({ configOptions: [] }),
    stop: () => Promise.resolve(),
  };
  const driver = new AcpDriver(
    {
      id: "acp:fake",
      driver: "acp",
      enabled: true,
      command: ["fake"],
      cwd: "/work/labs",
    },
    transport,
  );
  await driver.start();
  await driver.listSessions();
  return {
    driver,
    calls,
    prompt,
    load,
    loading: loading.promise,
    notify: (value: SessionNotification) => notify(value),
  };
}

describe("AcpDriver", () => {
  describe("instance members", () => {
    describe("startSession()", () => {
      it("delivers the updates of a started session under the agent's session ID, each with the message ID a `readSession()` gives it", async () => {
        const update = { ...CHUNK, sessionId: "minted" };
        const f = await setup([update]);
        const events: DriverEvent[] = [];
        const read: NativeSessionSnapshot[] = [];
        const onEvent = (event: DriverEvent) => {
          events.push(event);
        };
        await f.driver.startSession("chosen-id", { text: "hello" }, {
          onEvent,
        });
        await f.driver.prompt("minted", { text: "again" }, {
          onEvent,
          onSessionActive: async () => {
            read.push(await f.driver.readSession("minted"));
          },
        });
        expect(events.map((event) => event.nativeSessionId)).toEqual([
          "minted",
          "minted",
        ]);
        expect(events.map((event) => event.native)).toEqual([update, update]);
        expect(events.map((event) => event.message?.id)).toEqual([
          "update-1",
          "update-3",
        ]);
        expect(read[0].normalizedMessages.map((message) => message.id))
          .toEqual(["update-0", "update-1", "update-2", "update-3"]);
      });
    });

    describe("prompt()", () => {
      it("delivers the prompt's session updates to `onEvent` unmodified and in order", async () => {
        const f = await setup([CHUNK, TOOL]);
        const events: DriverEvent[] = [];
        const result = await f.driver.prompt("session-1", { text: "go" }, {
          onEvent: (event) => {
            events.push(event);
          },
        });
        expect(result.status).toBe("succeeded");
        expect(events.map((event) => event.sequence)).toEqual([0, 1]);
        expect(events[0].native).toBe(CHUNK);
        expect(events[1].native).toBe(TOOL);
        expect(events[0].nativeSessionId).toBe("session-1");
      });

      it("delivers every update that arrives before and after a `readSession()` during the prompt, which returns the session as loaded for the prompt, the prompt, and the updates so far", async () => {
        const f = await setup([], [CHUNK], { held: true });
        f.load.resolve({});
        const events: DriverEvent[] = [];
        const read: NativeSessionSnapshot[] = [];
        const result = await f.driver.prompt("session-1", { text: "go" }, {
          onEvent: (event) => {
            events.push(event);
          },
          onSessionActive: async () => {
            f.notify(TOOL);
            read.push(await f.driver.readSession("session-1"));
            f.notify(CHUNK);
            f.prompt.resolve({ stopReason: "end_turn" });
          },
        });
        expect(result.status).toBe("succeeded");
        expect(events.map((event) => event.native)).toEqual([TOOL, CHUNK]);
        expect(read[0].complete).toBe(true);
        expect(read[0].events).toEqual([
          CHUNK.update,
          {
            sessionUpdate: "user_message_chunk",
            content: { type: "text", text: "go" },
          },
          TOOL.update,
        ]);
        expect(f.calls).toEqual(["load", "prompt"]);
      });

      it("gives a live update the normalized view a `readSession()` during the prompt gives the same update", async () => {
        const f = await setup([], [CHUNK], { held: true });
        f.load.resolve({});
        const events: DriverEvent[] = [];
        const read: NativeSessionSnapshot[] = [];
        await f.driver.prompt("session-1", { text: "go" }, {
          onEvent: (event) => {
            events.push(event);
          },
          onSessionActive: async () => {
            f.notify(TOOL);
            f.notify(CHUNK);
            read.push(await f.driver.readSession("session-1"));
            f.prompt.resolve({ stopReason: "end_turn" });
          },
        });
        expect(events.map((event) => event.message)).toEqual(
          read[0].normalizedMessages.slice(2).map((
            { rawIndex: _rawIndex, ...view },
          ) => view),
        );
        expect(events[1].message).toEqual({
          id: "update-3",
          role: "assistant",
          kind: "agent_message_chunk",
          createdAt: null,
          textPreview: "hello",
        });
      });

      it("loads a session the agent could resume for a prompt that reports its events, and resumes it for one that reports none", async () => {
        const f = await setup([], [], { resumes: true });
        await f.driver.prompt("session-1", { text: "go" }, {
          onEvent: () => {},
        });
        await f.driver.prompt("session-1", { text: "go" });
        expect(f.calls).toEqual(["load", "prompt", "resume", "prompt"]);
      });

      it("delivers the updates of a prompt for a session resumed in an agent that cannot load it, from sequence 0", async () => {
        const f = await setup([CHUNK, TOOL], [], {
          resumes: true,
          loads: false,
        });
        const events: DriverEvent[] = [];
        await f.driver.prompt("session-1", { text: "go" }, {
          onEvent: (event) => {
            events.push(event);
          },
        });
        expect(f.calls).toEqual(["resume", "prompt"]);
        expect(events.map((event) => [event.sequence, event.native])).toEqual([
          [0, CHUNK],
          [1, TOOL],
        ]);
      });

      it("sends a prompt only once a `readSession()` load of its session has ended", async () => {
        const f = await setup([], [], { held: true });
        const read = f.driver.readSession("session-1");
        await f.loading;
        const running = f.driver.prompt("session-1", { text: "go" }, {
          onEvent() {},
        });
        expect(f.calls).toEqual(["load"]);
        f.load.resolve({});
        await read;
        f.prompt.resolve({ stopReason: "end_turn" });
        await running;
        expect(f.calls).toEqual(["load", "load", "prompt"]);
      });

      it("delivers no update replayed by the load that precedes the prompt", async () => {
        const f = await setup([TOOL], [CHUNK]);
        const events: DriverEvent[] = [];
        await f.driver.prompt("session-1", { text: "go" }, {
          onEvent: (event) => {
            events.push(event);
          },
        });
        expect(events.map((event) => event.native)).toEqual([TOOL]);
      });

      it("delivers no update of another session, and none once the prompt has ended", async () => {
        const f = await setup([
          { ...CHUNK, sessionId: "session-2" },
          CHUNK,
        ]);
        const events: DriverEvent[] = [];
        await f.driver.prompt("session-1", { text: "go" }, {
          onEvent: (event) => {
            events.push(event);
          },
        });
        f.notify(TOOL);
        expect(events.map((event) => event.native)).toEqual([CHUNK]);
      });

      it("returns the prompt's outcome when `onEvent` throws on every event", async () => {
        const f = await setup([CHUNK, TOOL]);
        let calls = 0;
        const result = await f.driver.prompt("session-1", { text: "go" }, {
          onEvent: () => {
            calls++;
            throw new Error("consumer failed");
          },
        });
        expect(result).toEqual({
          status: "succeeded",
          result: { stopReason: "end_turn" },
        });
        expect(calls).toBe(2);
      });

      it("returns the prompt's outcome while an `onEvent` promise never settles", async () => {
        const f = await setup([CHUNK]);
        const never = Promise.withResolvers<void>();
        const result = await f.driver.prompt("session-1", { text: "go" }, {
          onEvent: () => never.promise,
        });
        expect(result.status).toBe("succeeded");
      });
    });
  });
});
