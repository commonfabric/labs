import { expect } from "@std/expect";

import type {
  CommandExecutionResult,
  DriverEvent,
  PermissionDecision,
  PermissionRequest,
} from "../../src/types.ts";
import { startFakeCodexDriver } from "./fake-codex-app-server.ts";
import { describe, it } from "@commonfabric/test-support/test";

/**
 * Runs one turn of the stand-in server, deciding its permission requests with
 * `decide`, and returns what the server reports having been answered.
 */
async function turn(
  text: string,
  decide?: (request: PermissionRequest) => Promise<PermissionDecision>,
): Promise<
  {
    result: CommandExecutionResult;
    answer: unknown;
    requests: PermissionRequest[];
  }
> {
  const f = await startFakeCodexDriver();
  try {
    const events: DriverEvent[] = [];
    const requests: PermissionRequest[] = [];
    const result = await f.driver.prompt("thread-1", { text }, {
      onEvent: (event) => {
        events.push(event);
      },
      ...(decide
        ? {
          onPermissionRequest: (request) => {
            requests.push(request);
            return decide(request);
          },
        }
        : {}),
    });
    const completed = events.at(-1)!.native as {
      params: { answer: unknown };
    };
    return { result, answer: completed.params.answer, requests };
  } finally {
    await f.stop();
  }
}

describe("CodexAppServerDriver", () => {
  describe("instance members", () => {
    describe("prompt()", () => {
      it("declines a command approval request when the caller passes no `onPermissionRequest`", async () => {
        const { result, answer } = await turn("approve command");
        expect(answer).toEqual({ decision: "decline" });
        expect(result.status).toBe("succeeded");
      });

      it("asks `onPermissionRequest` about a command approval with the command, its directory, the reason, and Codex's decisions as options", async () => {
        const { requests } = await turn(
          "approve command",
          () => Promise.resolve({ outcome: "deny" }),
        );
        expect(requests).toEqual([{
          id: "item-command",
          nativeSessionId: "thread-1",
          tool: "commandExecution",
          title: "writes outside the sandbox",
          input: { command: "rm -rf build", cwd: "/tmp/project" },
          options: [
            { id: "accept", label: "Allow once", kind: "allow-once" },
            {
              id: "acceptForSession",
              label: "Allow for this session",
              kind: "allow-always",
            },
            { id: "decline", label: "Deny", kind: "deny-once" },
            { id: "cancel", label: "Deny and stop the turn", kind: "other" },
          ],
          native: {
            method: "item/commandExecution/requestApproval",
            params: {
              threadId: "thread-1",
              turnId: "turn-1",
              itemId: "item-command",
              reason: "writes outside the sandbox",
              command: "rm -rf build",
              cwd: "/tmp/project",
            },
          },
        }]);
      });

      it("answers `accept` for an allow decision and `decline` for a deny decision", async () => {
        const allowed = await turn(
          "approve command",
          () => Promise.resolve({ outcome: "allow" }),
        );
        const denied = await turn(
          "approve command",
          () => Promise.resolve({ outcome: "deny" }),
        );
        expect(allowed.answer).toEqual({ decision: "accept" });
        expect(denied.answer).toEqual({ decision: "decline" });
      });

      it("answers with the Codex decision the chosen `optionId` names", async () => {
        const { answer } = await turn(
          "approve command",
          () =>
            Promise.resolve({ outcome: "allow", optionId: "acceptForSession" }),
        );
        expect(answer).toEqual({ decision: "acceptForSession" });
      });

      it("offers the decisions an approval request lists, names the request by its approval ID, and answers a chosen object-form decision in full", async () => {
        const { answer, requests } = await turn(
          "approve amended command",
          () =>
            Promise.resolve({
              outcome: "allow",
              optionId: "acceptWithExecpolicyAmendment",
            }),
        );
        expect(requests[0].id).toBe("approval-7");
        expect(requests[0].options.map((option) => option.id)).toEqual([
          "accept",
          "acceptWithExecpolicyAmendment",
          "cancel",
        ]);
        expect(answer).toEqual({
          decision: {
            acceptWithExecpolicyAmendment: { execpolicy_amendment: ["rm"] },
          },
        });
      });

      it("declines when a deny decision names an option that allows", async () => {
        const { answer } = await turn(
          "approve command",
          () => Promise.resolve({ outcome: "deny", optionId: "accept" }),
        );
        expect(answer).toEqual({ decision: "decline" });
      });

      it("merges a decision's `native` fields into the answer", async () => {
        const { answer } = await turn(
          "approve command",
          () =>
            Promise.resolve({
              outcome: "allow",
              native: { decision: "acceptForSession" },
            }),
        );
        expect(answer).toEqual({ decision: "acceptForSession" });
      });

      it("declines for a deny decision whose `native` names a decision that allows", async () => {
        const { answer } = await turn(
          "approve command",
          () =>
            Promise.resolve({
              outcome: "deny",
              native: { decision: "accept" },
            }),
        );
        expect(answer).toEqual({ decision: "decline" });
      });

      it("declines when `onPermissionRequest` throws, and when its promise rejects", async () => {
        const thrown = await turn("approve command", () => {
          throw new Error("no surface");
        });
        const rejected = await turn(
          "approve command",
          () => Promise.reject(new Error("no surface")),
        );
        expect(thrown.answer).toEqual({ decision: "decline" });
        expect(rejected.answer).toEqual({ decision: "decline" });
      });

      it("asks about a file change approval with the changes of the item it names", async () => {
        const { answer, requests } = await turn(
          "approve patch",
          () => Promise.resolve({ outcome: "allow" }),
        );
        expect(requests[0].id).toBe("item-patch");
        expect(requests[0].tool).toBe("fileChange");
        expect(requests[0].title).toBe("edits a file");
        expect(requests[0].input).toEqual({
          changes: [{ path: "a.txt", diff: "+x" }],
        });
        expect(answer).toEqual({ decision: "accept" });
      });

      it("asks `onPermissionRequest` about a server request that is not an approval, with no options, and answers with the decision's `native`", async () => {
        const { answer, requests } = await turn(
          "ask user",
          () => Promise.resolve({ outcome: "allow", native: { answers: {} } }),
        );
        expect(requests).toEqual([{
          id: "item-ask",
          nativeSessionId: "thread-1",
          tool: "item/tool/requestUserInput",
          input: {
            threadId: "thread-1",
            turnId: "turn-1",
            itemId: "item-ask",
            questions: [],
          },
          options: [],
          native: {
            method: "item/tool/requestUserInput",
            params: {
              threadId: "thread-1",
              turnId: "turn-1",
              itemId: "item-ask",
              questions: [],
            },
          },
        }]);
        expect(answer).toEqual({ answers: {} });
      });

      it("refuses a server request that is not an approval when the decision carries no `native`, and when the caller passes no `onPermissionRequest`", async () => {
        const refusal = {
          error: {
            code: -32603,
            message:
              "Error: Unsupported Codex server request: item/tool/requestUserInput",
          },
        };
        const decided = await turn(
          "ask user",
          () => Promise.resolve({ outcome: "allow" }),
        );
        expect(decided.answer).toEqual(refusal);
        expect((await turn("ask user")).answer).toEqual(refusal);
      });

      it("delivers the events that arrive while a permission request is undecided", async () => {
        const f = await startFakeCodexDriver();
        try {
          const waiting = Promise.withResolvers<void>();
          const result = await f.driver.prompt("thread-1", {
            text: "approve command",
          }, {
            onEvent: (event) => {
              const native = event.native as { params: { delta?: string } };
              if (native.params.delta === "waiting") waiting.resolve();
            },
            onPermissionRequest: async () => {
              await waiting.promise;
              return { outcome: "allow" };
            },
          });
          expect(result.status).toBe("succeeded");
        } finally {
          await f.stop();
        }
      });
    });

    describe("stop()", () => {
      it("aborts the signal of an undecided approval request and settles the prompt with an unknown outcome", async () => {
        const f = await startFakeCodexDriver();
        try {
          const asked = Promise.withResolvers<AbortSignal>();
          const prompt = f.driver.prompt("thread-1", {
            text: "approve command",
          }, {
            onPermissionRequest: (_request, signal) => {
              asked.resolve(signal);
              return Promise.withResolvers<PermissionDecision>().promise;
            },
          });
          const signal = await asked.promise;
          await f.driver.stop();
          const result = await prompt;
          expect(signal.aborted).toBe(true);
          expect(result.status).toBe("unknown");
          expect(result.error?.code).toBe("turn-outcome-unknown");
        } finally {
          await f.stop();
        }
      });
    });

    describe("cancel()", () => {
      it("answers an undecided approval request `cancel`, aborts the request's signal, and ends the prompt as failed", async () => {
        const f = await startFakeCodexDriver();
        try {
          const asked = Promise.withResolvers<AbortSignal>();
          const events: DriverEvent[] = [];
          const prompt = f.driver.prompt("thread-1", {
            text: "approve command",
          }, {
            onEvent: (event) => {
              events.push(event);
            },
            onPermissionRequest: (_request, signal) => {
              asked.resolve(signal);
              return Promise.withResolvers<PermissionDecision>().promise;
            },
          });
          const signal = await asked.promise;
          expect(signal.aborted).toBe(false);
          const cancelled = await f.driver.cancel("thread-1");
          const result = await prompt;
          expect(cancelled.status).toBe("succeeded");
          expect(signal.aborted).toBe(true);
          expect(
            (events.at(-1)!.native as { params: { answer: unknown } }).params
              .answer,
          ).toEqual({ decision: "cancel" });
          expect(result.status).toBe("failed");
          expect(result.error?.message).toBe(
            "Codex turn ended with interrupted",
          );
        } finally {
          await f.stop();
        }
      });
    });
  });
});
