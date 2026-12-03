import { expect } from "@std/expect";
import { join } from "@std/path";

import type { HarnessPromptLoopResult } from "@commonfabric/cf-harness/prompt-loop";
import {
  type AgentRunRecord,
  INVALID_INPUT,
  PROVIDER_FAILURE,
} from "@commonfabric/runner/agent-run";
import { describe, it } from "@commonfabric/test-support/test";

import { createHarnessAgentRunExecutor } from "../src/agent-run-harness.ts";

/**
 * Declares `fields`, the parts of a record the case's executor reads, as the
 * record a run carries.
 */
function asAgentRunRecord(fields: Partial<AgentRunRecord>): AgentRunRecord {
  return fields as AgentRunRecord;
}

describe("createHarnessAgentRunExecutor()", () => {
  it("throws before starting the Fabric lane when its ACL reader is missing", () => {
    const options = {
      identityKeyPath: "/unused.key",
      requester: "did:key:requester",
      workRoot: "/unused",
      allowedTools: ["describe_handle"],
    };
    expect(() => {
      // @ts-expect-error The runtime boundary also rejects untyped callers.
      createHarnessAgentRunExecutor(options);
    }).toThrow("The Fabric lane requires a readSpaceAcl function");
  });

  it("fails a run that asks for progress with no way to publish it, starting nothing", async () => {
    let aclReads = 0;
    const execute = createHarnessAgentRunExecutor({
      identityKeyPath: "/unused.key",
      requester: "did:key:requester",
      workRoot: "/unused",
      allowedTools: ["describe_handle"],
      readSpaceAcl: () => {
        aclReads++;
        return Promise.resolve(null);
      },
    });

    const execution = await execute({
      record: asAgentRunRecord({ progressRequested: true }),
      link: { id: "of:run", space: "did:key:space", scope: "space", path: [] },
      host: "https://toolshed.example",
      signal: new AbortController().signal,
      renewLease: () => Promise.resolve(),
    });

    expect(execution).toEqual({ outcome: "failed", errorCode: INVALID_INPUT });
    expect(aclReads).toBe(0);
  });

  it("fails a completed run as `PROVIDER_FAILURE` when no session can open to write its result", async () => {
    const workRoot = await Deno.makeTempDir({ prefix: "agent-run-harness-" });
    const reports: string[] = [];
    try {
      const execute = createHarnessAgentRunExecutor({
        // No key here, so the session the result write opens fails.
        identityKeyPath: join(workRoot, "missing.key"),
        requester: "did:key:requester",
        workRoot,
        allowedTools: ["describe_handle"],
        model: "scripted",
        readSpaceAcl: () => Promise.resolve(null),
        report: (line) => reports.push(line),
        harnessDeps: {
          env: {
            CF_HARNESS_MODEL_PROVIDER: "openai-compatible-gateway",
            CF_HARNESS_GATEWAY_AUTH_MODE: "none",
            CF_HARNESS_RUNSC_CFC_POLICY: "/nonexistent/agent-run/policy.json",
            CF_HARNESS_SANDBOX_RUNTIME: "runsc",
            CF_HARNESS_RUNSC_BINARY: "/nonexistent/agent-run/runsc",
            CF_HARNESS_SANDBOX_ROOTFS: "/nonexistent/agent-run/rootfs",
          },
          createPromptLoop: (loop) => ({
            runPrompt: async () => {
              const engine = loop.engine!;
              await Deno.writeTextFile(
                engine.getRunState().structuredResult!.path,
                JSON.stringify({ answer: "Hyperion" }),
              );
              return {
                model: "scripted",
                finalAssistantText: "Done.",
                transcript: [],
                modelTurns: 1,
                totalUsage: { inputTokens: 1, outputTokens: 1, totalTokens: 2 },
                runState: engine.getRunState(),
              } as HarnessPromptLoopResult;
            },
            runTranscript: () => Promise.reject(new Error("not a resume")),
          }),
        },
      });

      const execution = await execute({
        record: asAgentRunRecord({
          task: "Name a moon of Saturn.",
          resultSchema: {
            type: "object",
            properties: { answer: { type: "string" } },
            required: ["answer"],
          },
          inputs: {},
          attempts: 1,
          requestHash: "request-hash",
        }),
        link: {
          id: "of:run",
          space: "did:key:space",
          scope: "space",
          path: [],
        },
        host: "http://127.0.0.1:1",
        signal: new AbortController().signal,
        renewLease: () => Promise.resolve(),
      });

      expect(execution).toMatchObject({
        outcome: "failed",
        errorCode: PROVIDER_FAILURE,
      });
    } finally {
      await Deno.remove(workRoot, { recursive: true });
    }
  });
});
