import { expect } from "@std/expect";

import type { DriverEvent } from "../../src/types.ts";
import { startFakeCodexDriver } from "./fake-codex-app-server.ts";
import { describe, it } from "@commonfabric/test-support/test";

const method = (event: DriverEvent) =>
  (event.native as { method: string }).method;

describe("CodexAppServerDriver", () => {
  describe("instance members", () => {
    describe("prompt()", () => {
      it("delivers the thread's notifications to `onEvent` unmodified and in order, `turn/completed` last, before it resolves", async () => {
        const f = await startFakeCodexDriver();
        try {
          const events: DriverEvent[] = [];
          let eventsAtResolution = -1;
          const result = await f.driver.prompt("thread-1", { text: "stream" }, {
            onEvent: (event) => {
              events.push(event);
            },
          }).finally(() => {
            eventsAtResolution = events.length;
          });
          expect(result).toEqual({
            status: "succeeded",
            providerOperationId: "turn-1",
          });
          expect(events.map(method)).toEqual([
            "turn/started",
            "item/started",
            "item/agentMessage/delta",
            "item/completed",
            "turn/completed",
          ]);
          expect(events.map((event) => event.sequence)).toEqual([
            0,
            1,
            2,
            3,
            4,
          ]);
          expect(eventsAtResolution).toBe(5);
          expect(events[2].native).toEqual({
            method: "item/agentMessage/delta",
            params: {
              threadId: "thread-1",
              turnId: "turn-1",
              itemId: "item-agent",
              delta: "hello",
            },
          });
        } finally {
          await f.stop();
        }
      });

      it("delivers the turn's notifications that arrive before Codex names the turn, in order, and none of an earlier turn of the thread", async () => {
        const f = await startFakeCodexDriver();
        try {
          const events: DriverEvent[] = [];
          await f.driver.prompt("thread-1", { text: "stream early" }, {
            onEvent: (event) => {
              events.push(event);
            },
          });
          expect(events.map(method)).toEqual([
            "turn/started",
            "item/started",
            "item/agentMessage/delta",
            "item/completed",
            "turn/completed",
          ]);
          expect(events.map((event) => event.message?.id)).not.toContain(
            "item-stale",
          );
        } finally {
          await f.stop();
        }
      });

      it("gives a completed item the normalized view `readSession()` gives it, and marks a started item and a delta partial", async () => {
        const f = await startFakeCodexDriver();
        try {
          const events: DriverEvent[] = [];
          await f.driver.prompt("thread-1", { text: "stream" }, {
            onEvent: (event) => {
              events.push(event);
            },
          });
          const snapshot = await f.driver.readSession("thread-1");
          const { rawIndex: _rawIndex, ...storedView } =
            snapshot.normalizedMessages[0];
          expect(events[3].message).toEqual(storedView);
          expect(events[1].message).toEqual({
            id: "item-agent",
            role: "assistant",
            kind: "agentMessage",
            createdAt: null,
            textPreview: "",
            partial: true,
          });
          expect(events[2].message).toEqual({
            id: "item-agent",
            role: "assistant",
            kind: "agentMessage",
            createdAt: null,
            textPreview: "hello",
            partial: true,
          });
          expect(events[0].message).toBeUndefined();
          expect(events[4].message).toBeUndefined();
        } finally {
          await f.stop();
        }
      });

      it("delivers an item or delta notification that names no item without a normalized view, and no notification that names no thread", async () => {
        const f = await startFakeCodexDriver();
        try {
          const events: DriverEvent[] = [];
          await f.driver.prompt("thread-1", { text: "stream fragments" }, {
            onEvent: (event) => {
              events.push(event);
            },
          });
          expect(events.map((event) => [method(event), event.message])).toEqual(
            [
              ["turn/started", undefined],
              ["item/started", undefined],
              ["item/agentMessage/delta", undefined],
              ["turn/completed", undefined],
            ],
          );
        } finally {
          await f.stop();
        }
      });

      it("returns the turn's outcome when `onEvent` throws on every event", async () => {
        const f = await startFakeCodexDriver();
        try {
          let calls = 0;
          const result = await f.driver.prompt("thread-1", { text: "stream" }, {
            onEvent: () => {
              calls++;
              throw new Error("consumer failed");
            },
          });
          expect(result.status).toBe("succeeded");
          expect(calls).toBe(5);
        } finally {
          await f.stop();
        }
      });

      it("returns the turn's outcome while an `onEvent` promise never settles", async () => {
        const f = await startFakeCodexDriver();
        try {
          const never = Promise.withResolvers<void>();
          const result = await f.driver.prompt("thread-1", { text: "stream" }, {
            onEvent: () => never.promise,
          });
          expect(result.status).toBe("succeeded");
        } finally {
          await f.stop();
        }
      });

      it("delivers a later prompt's events from sequence 0, and none after its turn completes", async () => {
        const f = await startFakeCodexDriver();
        try {
          const first: DriverEvent[] = [];
          await f.driver.prompt("thread-1", { text: "stream" }, {
            onEvent: (event) => {
              first.push(event);
            },
          });
          const second: DriverEvent[] = [];
          await f.driver.prompt("thread-1", { text: "stream" }, {
            onEvent: (event) => {
              second.push(event);
            },
          });
          expect(first.length).toBe(5);
          expect(second.map((event) => event.sequence)).toEqual([
            0,
            1,
            2,
            3,
            4,
          ]);
        } finally {
          await f.stop();
        }
      });
    });
  });
});
