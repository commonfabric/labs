import { expect } from "@std/expect";

import {
  ClaudeAgentSdkDriver,
  type ClaudeSdkAdapter,
} from "../../src/drivers/claude-agent-sdk.ts";
import type { PermissionDecision, PermissionRequest } from "../../src/types.ts";
import { describe, it } from "@commonfabric/test-support/test";

const SESSION_ID = "44444444-4444-4444-8444-444444444444";
const CWD = "/work/labs";
const SUGGESTIONS = [{
  type: "addRules",
  rules: [{ toolName: "Bash", ruleContent: "ls:*" }],
  behavior: "allow",
  destination: "session",
}];

type CanUseTool = (
  toolName: string,
  input: Record<string, unknown>,
  context: Record<string, unknown>,
) => Promise<unknown>;

/**
 * A driver over an SDK whose every query asks permission for one `Bash` call,
 * when the query has a `canUseTool`, and then succeeds. `answers` holds what
 * `canUseTool` returned; `suggestions` is what the SDK suggests for the call.
 */
function setup(suggestions?: unknown[]) {
  const queries: Array<Record<string, unknown>> = [];
  const answers: unknown[] = [];
  const sdkAbort = new AbortController();
  let interrupts = 0;
  const sdk = {
    listSessions: () => Promise.resolve([]),
    getSessionInfo: (id: string) =>
      Promise.resolve({
        sessionId: id,
        summary: "Task",
        cwd: CWD,
        lastModified: 2_000,
      }),
    getSessionMessages: () => Promise.resolve([]),
    renameSession: () => Promise.resolve(),
    query: (params: { options?: Record<string, unknown> }) => {
      const options = params.options ?? {};
      queries.push(options);
      const generator = (async function* () {
        const canUseTool = options.canUseTool as CanUseTool | undefined;
        if (canUseTool) {
          answers.push(
            await canUseTool("Bash", { command: "ls" }, {
              signal: sdkAbort.signal,
              ...(suggestions ? { suggestions } : {}),
              title: "Claude wants to run ls",
              toolUseID: "toolu_1",
              requestId: "request-1",
            }),
          );
        }
        yield { type: "result", subtype: "success", is_error: false };
      })();
      return Object.assign(generator, {
        interrupt: () => {
          interrupts++;
          return Promise.resolve();
        },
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
  const decided = async (
    decide: (request: PermissionRequest) => Promise<PermissionDecision>,
  ) => {
    await driver.prompt(SESSION_ID, { text: "go" }, {
      onPermissionRequest: decide,
    });
    return answers.at(-1);
  };
  return {
    driver,
    queries,
    answers,
    sdkAbort,
    decided,
    interrupts: () => interrupts,
  };
}

describe("ClaudeAgentSdkDriver", () => {
  describe("instance members", () => {
    describe("prompt()", () => {
      it("passes the SDK no `canUseTool` when the caller passes no `onPermissionRequest`", async () => {
        const f = setup();
        const result = await f.driver.prompt(SESSION_ID, { text: "go" });
        expect(result.status).toBe("succeeded");
        expect("canUseTool" in f.queries[0]).toBe(false);
      });

      it("asks `onPermissionRequest` about a tool call with the tool, its input, the SDK's title, and the tool use ID", async () => {
        const f = setup();
        const requests: PermissionRequest[] = [];
        await f.decided((request) => {
          requests.push(request);
          return Promise.resolve({ outcome: "allow" });
        });
        expect(requests).toEqual([{
          id: "toolu_1",
          nativeSessionId: SESSION_ID,
          tool: "Bash",
          title: "Claude wants to run ls",
          input: { command: "ls" },
          options: [
            { id: "allow", label: "Allow once", kind: "allow-once" },
            { id: "deny", label: "Deny", kind: "deny-once" },
          ],
          native: {
            toolName: "Bash",
            input: { command: "ls" },
            title: "Claude wants to run ls",
            toolUseID: "toolu_1",
            requestId: "request-1",
          },
        }]);
      });

      it("allows the tool call with its input unchanged for an allow decision", async () => {
        const f = setup();
        const answer = await f.decided(() =>
          Promise.resolve({ outcome: "allow" })
        );
        expect(answer).toEqual({
          behavior: "allow",
          updatedInput: { command: "ls" },
        });
      });

      it("denies the tool call with the decision's message for a deny decision", async () => {
        const f = setup();
        const answer = await f.decided(() =>
          Promise.resolve({ outcome: "deny", message: "not on this machine" })
        );
        expect(answer).toEqual({
          behavior: "deny",
          message: "not on this machine",
        });
      });

      it("offers an allow-always option when the SDK suggests permission rules, and returns those rules when it is chosen", async () => {
        const f = setup(SUGGESTIONS);
        const requests: PermissionRequest[] = [];
        const answer = await f.decided((request) => {
          requests.push(request);
          return Promise.resolve({
            outcome: "allow",
            optionId: "allow-always",
          });
        });
        expect(requests[0].options.map((option) => option.kind)).toEqual([
          "allow-once",
          "allow-always",
          "deny-once",
        ]);
        expect(answer).toEqual({
          behavior: "allow",
          updatedInput: { command: "ls" },
          updatedPermissions: SUGGESTIONS,
        });
      });

      it("merges a decision's `native` fields into the SDK permission result", async () => {
        const f = setup();
        const answer = await f.decided(() =>
          Promise.resolve({
            outcome: "allow",
            native: { updatedInput: { command: "ls -l" } },
          })
        );
        expect(answer).toEqual({
          behavior: "allow",
          updatedInput: { command: "ls -l" },
        });
      });

      it("denies the tool call for a deny decision whose `native` names the allowing behavior", async () => {
        const f = setup();
        const answer = await f.decided(() =>
          Promise.resolve({ outcome: "deny", native: { behavior: "allow" } })
        );
        expect(answer).toEqual({
          behavior: "deny",
          message: "The request was denied.",
        });
      });

      it("denies the tool call when `onPermissionRequest` throws", async () => {
        const f = setup();
        const answer = await f.decided(() => {
          throw new Error("no surface");
        });
        expect(answer).toEqual({
          behavior: "deny",
          message:
            "The permission request could not be decided: Error: no surface",
        });
      });

      it("denies the tool call and ends the turn when the SDK aborts an undecided request", async () => {
        const f = setup();
        const asked = Promise.withResolvers<AbortSignal>();
        const prompt = f.driver.prompt(SESSION_ID, { text: "go" }, {
          onPermissionRequest: (_request, signal) => {
            asked.resolve(signal);
            return Promise.withResolvers<PermissionDecision>().promise;
          },
        });
        const signal = await asked.promise;
        f.sdkAbort.abort();
        await prompt;
        expect(signal.aborted).toBe(true);
        expect(f.answers).toEqual([{
          behavior: "deny",
          message: "The command was cancelled.",
          interrupt: true,
        }]);
      });
    });

    describe("stop()", () => {
      it("denies an undecided permission request, aborts the request's signal, and settles the prompt", async () => {
        const f = setup();
        const asked = Promise.withResolvers<AbortSignal>();
        const prompt = f.driver.prompt(SESSION_ID, { text: "go" }, {
          onPermissionRequest: (_request, signal) => {
            asked.resolve(signal);
            return Promise.withResolvers<PermissionDecision>().promise;
          },
        });
        const signal = await asked.promise;
        await f.driver.stop();
        await prompt;
        expect(signal.aborted).toBe(true);
        expect(f.answers).toEqual([{
          behavior: "deny",
          message: "The command was cancelled.",
          interrupt: true,
        }]);
      });
    });

    describe("cancel()", () => {
      it("denies an undecided permission request, aborts the request's signal, and interrupts the query", async () => {
        const f = setup();
        const asked = Promise.withResolvers<AbortSignal>();
        const prompt = f.driver.prompt(SESSION_ID, { text: "go" }, {
          onPermissionRequest: (_request, signal) => {
            asked.resolve(signal);
            return Promise.withResolvers<PermissionDecision>().promise;
          },
        });
        const signal = await asked.promise;
        expect(signal.aborted).toBe(false);
        const cancelled = await f.driver.cancel(SESSION_ID);
        await prompt;
        expect(cancelled.status).toBe("succeeded");
        expect(signal.aborted).toBe(true);
        expect(f.interrupts()).toBe(1);
        expect(f.answers).toEqual([{
          behavior: "deny",
          message: "The command was cancelled.",
          interrupt: true,
        }]);
      });
    });
  });
});
