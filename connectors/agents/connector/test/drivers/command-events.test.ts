import { expect } from "@std/expect";

import {
  chosenPermissionOption,
  commandEventSink,
  permissionDecision,
} from "../../src/drivers/command-events.ts";
import type {
  DriverEvent,
  PermissionDecision,
  PermissionRequest,
} from "../../src/types.ts";
import { describe, it } from "@commonfabric/test-support/test";

const REQUEST: PermissionRequest = {
  id: "request-1",
  nativeSessionId: "session-1",
  tool: "Bash",
  input: { command: "ls" },
  options: [],
  native: {},
};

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

  describe("permissionDecision()", () => {
    it("returns the callback's decision", async () => {
      const decision: PermissionDecision = { outcome: "allow", optionId: "a" };
      expect(
        await permissionDecision(
          () => Promise.resolve(decision),
          REQUEST,
          new AbortController().signal,
        ),
      ).toEqual(decision);
    });

    it("returns a denial naming the error when the callback rejects", async () => {
      const decision = await permissionDecision(
        () => Promise.reject(new Error("no surface")),
        REQUEST,
        new AbortController().signal,
      );
      expect(decision?.outcome).toBe("deny");
      expect(decision?.message).toContain("no surface");
    });

    it("returns a denial when the callback throws synchronously", async () => {
      const decision = await permissionDecision(
        () => {
          throw new Error("broken");
        },
        REQUEST,
        new AbortController().signal,
      );
      expect(decision?.outcome).toBe("deny");
    });

    it("returns a denial when the callback resolves without an outcome", async () => {
      const decision = await permissionDecision(
        () => Promise.resolve({} as PermissionDecision),
        REQUEST,
        new AbortController().signal,
      );
      expect(decision?.outcome).toBe("deny");
    });

    it("returns `undefined` once the signal aborts before the callback answers", async () => {
      const controller = new AbortController();
      const never = Promise.withResolvers<PermissionDecision>();
      const pending = permissionDecision(
        () => never.promise,
        REQUEST,
        controller.signal,
      );
      controller.abort();
      expect(await pending).toBeUndefined();
    });

    it("returns `undefined` without calling the callback when the signal has aborted", async () => {
      const controller = new AbortController();
      controller.abort();
      let calls = 0;
      const decision = await permissionDecision(
        () => {
          calls++;
          return Promise.resolve({ outcome: "allow" });
        },
        REQUEST,
        controller.signal,
      );
      expect(decision).toBeUndefined();
      expect(calls).toBe(0);
    });
  });

  describe("chosenPermissionOption()", () => {
    const offered: PermissionRequest = {
      ...REQUEST,
      options: [
        { id: "always", label: "Always", kind: "allow-always" },
        { id: "once", label: "Once", kind: "allow-once" },
        { id: "no", label: "No", kind: "deny-once" },
        { id: "stop", label: "Stop", kind: "other" },
      ],
    };

    it("returns the first once-only option for the outcome when the decision names none", () => {
      expect(chosenPermissionOption(offered, { outcome: "allow" })?.id).toBe(
        "once",
      );
      expect(chosenPermissionOption(offered, { outcome: "deny" })?.id).toBe(
        "no",
      );
    });

    it("returns the option the decision names when its kind agrees with the outcome or is `other`", () => {
      expect(
        chosenPermissionOption(offered, {
          outcome: "allow",
          optionId: "always",
        })?.id,
      ).toBe("always");
      expect(
        chosenPermissionOption(offered, { outcome: "deny", optionId: "stop" })
          ?.id,
      ).toBe("stop");
    });

    it("returns the once-only option for the outcome when the decision names an option that contradicts it or is not offered", () => {
      expect(
        chosenPermissionOption(offered, { outcome: "deny", optionId: "always" })
          ?.id,
      ).toBe("no");
      expect(
        chosenPermissionOption(offered, { outcome: "allow", optionId: "gone" })
          ?.id,
      ).toBe("once");
    });

    it("returns the first option that denies for a denial of a request with no once-only denial", () => {
      const lasting: PermissionRequest = {
        ...REQUEST,
        options: [
          { id: "once", label: "Once", kind: "allow-once" },
          { id: "never", label: "Never", kind: "deny-always" },
        ],
      };
      expect(chosenPermissionOption(lasting, { outcome: "deny" })?.id).toBe(
        "never",
      );
    });

    it("returns `undefined` for an allowance of a request whose only allowance lasts", () => {
      const lasting: PermissionRequest = {
        ...REQUEST,
        options: [
          { id: "always", label: "Always", kind: "allow-always" },
          { id: "no", label: "No", kind: "deny-once" },
        ],
      };
      expect(chosenPermissionOption(lasting, { outcome: "allow" }))
        .toBeUndefined();
    });

    it("returns `undefined` when the request offers no option for the outcome", () => {
      expect(chosenPermissionOption(REQUEST, { outcome: "allow" }))
        .toBeUndefined();
      expect(chosenPermissionOption(REQUEST, { outcome: "deny" }))
        .toBeUndefined();
    });
  });
});
