import { expect } from "@std/expect";

import { commandEventSink } from "../../src/drivers/command-events.ts";
import type { DriverEvent } from "../../src/types.ts";
import { describe, it } from "@commonfabric/test-support/test";

describe("command-events", () => {
  describe("commandEventSink()", () => {
    it("numbers the events of one command from 0 in delivery order", () => {
      const events: DriverEvent[] = [];
      const deliver = commandEventSink("session-1", (event) => {
        events.push(event);
      });
      deliver({ type: "first" });
      deliver({ type: "second" }, {
        message: {
          id: "message-1",
          role: "assistant",
          kind: "assistant",
          createdAt: null,
          textPreview: "hello",
        },
      });
      expect(events).toEqual([
        {
          nativeSessionId: "session-1",
          sequence: 0,
          native: { type: "first" },
        },
        {
          nativeSessionId: "session-1",
          sequence: 1,
          native: { type: "second" },
          message: {
            id: "message-1",
            role: "assistant",
            kind: "assistant",
            createdAt: null,
            textPreview: "hello",
          },
        },
      ]);
    });

    it("keeps delivering after a callback that throws", () => {
      const sequences: number[] = [];
      const deliver = commandEventSink("session-1", (event) => {
        sequences.push(event.sequence);
        throw new Error("consumer failed");
      });
      deliver("first");
      deliver("second");
      expect(sequences).toEqual([0, 1]);
    });

    it("returns before a callback's promise settles, and contains its rejection", async () => {
      const blocked = Promise.withResolvers<void>();
      const sequences: number[] = [];
      const deliver = commandEventSink("session-1", (event) => {
        sequences.push(event.sequence);
        return blocked.promise;
      });
      deliver("first");
      deliver("second");
      expect(sequences).toEqual([0, 1]);
      blocked.reject(new Error("consumer failed"));
      await blocked.promise.catch(() => {});
    });

    it("returns a sink that does nothing without a callback", () => {
      expect(commandEventSink("session-1", undefined)("event")).toBeUndefined();
    });
  });
});
