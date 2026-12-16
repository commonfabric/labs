import { expect } from "@std/expect";
import type {
  RequestPermissionRequest,
  RequestPermissionResponse,
} from "@agentclientprotocol/sdk";

import {
  AcpDriver,
  type AcpPermissionHandler,
  type AcpTransport,
} from "../../src/drivers/acp.ts";
import type { PermissionDecision, PermissionRequest } from "../../src/types.ts";
import { describe, it } from "@commonfabric/test-support/test";

const REQUEST: RequestPermissionRequest = {
  sessionId: "session-1",
  toolCall: {
    toolCallId: "call-1",
    title: "Run rm -rf build",
    kind: "execute",
    rawInput: { command: "rm -rf build" },
  },
  options: [
    { optionId: "yes", name: "Yes", kind: "allow_once" },
    { optionId: "always", name: "Always", kind: "allow_always" },
    { optionId: "no", name: "No", kind: "reject_once" },
  ],
};

/**
 * A started driver over a transport whose prompt sends `request` as a
 * permission request and ends once it is answered: `cancelled` for a
 * cancelled answer. `answers` holds what the driver answered.
 */
async function setup(request: RequestPermissionRequest = REQUEST) {
  let handler: AcpPermissionHandler | undefined;
  const answers: RequestPermissionResponse[] = [];
  let cancels = 0;
  const transport: AcpTransport = {
    setSessionUpdateSink: () => {},
    setPermissionHandler(value) {
      handler = value;
    },
    initialize: () =>
      Promise.resolve({
        protocolVersion: 1,
        agentCapabilities: {
          loadSession: true,
          sessionCapabilities: { list: {}, resume: {} },
        },
      }),
    listSessions: () =>
      Promise.resolve({
        sessions: [{ sessionId: "session-1", cwd: "/work/labs" }],
      }),
    loadSession: () => Promise.resolve({}),
    resumeSession: () => Promise.resolve({}),
    prompt: async () => {
      const answer = await handler!(request);
      answers.push(answer);
      return {
        stopReason: answer.outcome.outcome === "cancelled"
          ? "cancelled"
          : "end_turn",
      };
    },
    cancel: () => {
      cancels++;
      return Promise.resolve();
    },
    setSessionMode: () => Promise.resolve({}),
    setSessionConfigOption: () => Promise.resolve({ configOptions: [] }),
    stop: () => Promise.resolve(),
  };
  const driver = new AcpDriver(
    { id: "acp:fake", driver: "acp", enabled: true, command: ["fake"] },
    transport,
  );
  await driver.start();
  await driver.listSessions();
  const decided = async (
    decide: (request: PermissionRequest) => Promise<PermissionDecision>,
  ) => {
    await driver.prompt("session-1", { text: "go" }, {
      onPermissionRequest: decide,
    });
    return answers.at(-1);
  };
  return { driver, answers, decided, cancels: () => cancels };
}

describe("AcpDriver", () => {
  describe("instance members", () => {
    describe("prompt()", () => {
      it("answers a permission request `cancelled` when the caller passes no `onPermissionRequest`", async () => {
        const f = await setup();
        await f.driver.prompt("session-1", { text: "go" });
        expect(f.answers).toEqual([{ outcome: { outcome: "cancelled" } }]);
      });

      it("asks `onPermissionRequest` with the tool call's kind, title, and raw input, and the agent's options under their own IDs", async () => {
        const f = await setup();
        const requests: PermissionRequest[] = [];
        await f.decided((request) => {
          requests.push(request);
          return Promise.resolve({ outcome: "deny" });
        });
        expect(requests).toEqual([{
          id: "call-1",
          nativeSessionId: "session-1",
          tool: "execute",
          title: "Run rm -rf build",
          input: { command: "rm -rf build" },
          options: [
            { id: "yes", label: "Yes", kind: "allow-once" },
            { id: "always", label: "Always", kind: "allow-always" },
            { id: "no", label: "No", kind: "deny-once" },
          ],
          native: REQUEST,
        }]);
      });

      it("offers an option of a kind the driver does not know as kind `other`, under its own ID", async () => {
        const f = await setup({
          ...REQUEST,
          options: [
            ...REQUEST.options,
            { optionId: "later", name: "Ask me later", kind: "defer" },
          ] as RequestPermissionRequest["options"],
        });
        const offered: PermissionRequest["options"][] = [];
        await f.decided((request) => {
          offered.push(request.options);
          return Promise.resolve({ outcome: "deny" });
        });
        expect(offered[0]?.at(-1)).toEqual({
          id: "later",
          label: "Ask me later",
          kind: "other",
        });
      });

      it("selects the agent's allow-once option for an allow decision and its reject-once option for a deny decision", async () => {
        const f = await setup();
        const allowed = await f.decided(() =>
          Promise.resolve({ outcome: "allow" })
        );
        const denied = await f.decided(() =>
          Promise.resolve({ outcome: "deny" })
        );
        expect(allowed).toEqual({
          outcome: { outcome: "selected", optionId: "yes" },
        });
        expect(denied).toEqual({
          outcome: { outcome: "selected", optionId: "no" },
        });
      });

      it("selects the option the decision's `optionId` names", async () => {
        const f = await setup();
        const answer = await f.decided(() =>
          Promise.resolve({ outcome: "allow", optionId: "always" })
        );
        expect(answer).toEqual({
          outcome: { outcome: "selected", optionId: "always" },
        });
      });

      it("selects the reject-once option for a deny decision whose `native` names an outcome that allows", async () => {
        const f = await setup();
        const answer = await f.decided(() =>
          Promise.resolve({
            outcome: "deny",
            native: { outcome: { outcome: "selected", optionId: "yes" } },
          })
        );
        expect(answer).toEqual({
          outcome: { outcome: "selected", optionId: "no" },
        });
      });

      it("answers `cancelled` for an allow decision when the agent offers no allow-once option", async () => {
        const f = await setup({
          ...REQUEST,
          options: [{
            optionId: "always",
            name: "Always",
            kind: "allow_always",
          }],
        });
        const answer = await f.decided(() =>
          Promise.resolve({ outcome: "allow" })
        );
        expect(answer).toEqual({ outcome: { outcome: "cancelled" } });
      });

      it("selects the agent's reject-once option when `onPermissionRequest` rejects", async () => {
        const f = await setup();
        const answer = await f.decided(() =>
          Promise.reject(new Error("no surface"))
        );
        expect(answer).toEqual({
          outcome: { outcome: "selected", optionId: "no" },
        });
      });

      it("answers a permission request for a session with no running prompt `cancelled`", async () => {
        const f = await setup({ ...REQUEST, sessionId: "session-2" });
        let asked = false;
        const answer = await f.decided(() => {
          asked = true;
          return Promise.resolve({ outcome: "allow" });
        });
        expect(asked).toBe(false);
        expect(answer).toEqual({ outcome: { outcome: "cancelled" } });
      });
    });

    describe("cancel()", () => {
      it("answers an undecided permission request `cancelled`, aborts the request's signal, and cancels the prompt", async () => {
        const f = await setup();
        const asked = Promise.withResolvers<AbortSignal>();
        const prompt = f.driver.prompt("session-1", { text: "go" }, {
          onPermissionRequest: (_request, signal) => {
            asked.resolve(signal);
            return Promise.withResolvers<PermissionDecision>().promise;
          },
        });
        const signal = await asked.promise;
        expect(signal.aborted).toBe(false);
        await f.driver.cancel("session-1");
        const result = await prompt;
        expect(signal.aborted).toBe(true);
        expect(f.cancels()).toBe(1);
        expect(f.answers).toEqual([{ outcome: { outcome: "cancelled" } }]);
        expect(result.error?.code).toBe("cancelled");
      });
    });

    describe("stop()", () => {
      it("aborts the signal of an undecided permission request over a transport that leaves the prompt open", async () => {
        const f = await setup();
        const signals: AbortSignal[] = [];
        await f.driver.prompt("session-1", { text: "go" }, {
          onPermissionRequest: (_request, signal) => {
            signals.push(signal);
            void f.driver.stop();
            return Promise.withResolvers<PermissionDecision>().promise;
          },
        });
        expect(signals.map((signal) => signal.aborted)).toEqual([true]);
        expect(f.answers).toEqual([{ outcome: { outcome: "cancelled" } }]);
      });
    });
  });
});
