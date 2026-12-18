import { expect } from "@std/expect";
import { basename, dirname, join } from "@std/path";

import {
  CfHarnessPromptLoop,
  type CreateHarnessPromptLoopOptions,
  type HarnessPromptLoopResult,
} from "@commonfabric/cf-harness/prompt-loop";
import type { HarnessModelUsage } from "@commonfabric/cf-harness/model/client";
import type { HarnessImageAttachment } from "@commonfabric/cf-harness/contracts/image";
import { materializeImageAttachmentContentPart } from "@commonfabric/cf-harness/image-attachments";
import type { HarnessTranscriptEvent } from "@commonfabric/cf-harness/contracts/transcript";
import { FileHarnessProviderSettingsStore } from "@commonfabric/cf-harness/auth/provider-settings";
import { HarnessControlError } from "@commonfabric/cf-harness/control-errors";
import type { BrowsingReceipt } from "@commonfabric/cf-harness/contracts/browsing-receipt";
import { CfcReadCeilingError, type IFCLabel } from "@commonfabric/runner/cfc";
import { renderCellReference } from "@commonfabric/runner/shared";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import {
  HARNESS_JOB_GRANT_ENV_KEYS,
  type HarnessJobOptions,
  type HarnessJobSpec,
  runHarnessJob,
  selectHarnessJobSandboxRuntime,
} from "../src/harness-job.ts";
import { LocalJobBrowserHost } from "../src/local-jobs/browser-host.ts";

/** The space a fabric job names. */
const SPACE = "did:key:z6MkgUiiZvP3qYQqr1NWyS2uCpny8dejAvyuBZh2PAVACs97";

/** A spec with no fabric part: plain inputs only. */
const plainSpec = (
  overrides: Partial<HarnessJobSpec> = {},
): HarnessJobSpec => ({
  task: "Name a moon of Saturn.",
  taskRole: "direct-command",
  resultSchema: {
    type: "object",
    properties: { answer: { type: "string" } },
    required: ["answer"],
  },
  tools: ["web_fetch"],
  model: "scripted",
  ...overrides,
});

/** The environment a scripted job's harness reads. */
const SCRIPTED_ENV = {
  CF_HARNESS_MODEL_PROVIDER: "openai-compatible-gateway",
  CF_HARNESS_GATEWAY_AUTH_MODE: "none",
  // Named, with a `runsc` and a rootfs nothing runs, so a job selects
  // the same sandbox on every machine: macOS and Linux otherwise take
  // the native runtime, from a store this has none of.
  CF_HARNESS_SANDBOX_RUNTIME: "runsc",
  CF_HARNESS_RUNSC_BINARY: "/nonexistent/harness-job-test/runsc",
  CF_HARNESS_SANDBOX_ROOTFS: "/nonexistent/harness-job-test/rootfs",
};

/** What the scripted loop saw of one job. */
interface Seen {
  loopOptions?: CreateHarnessPromptLoopOptions;
  prompt?: string;
  openingResearchTask?: string;
  images?: readonly HarnessImageAttachment[];
  role?: string;
  systemPrompt?: string;
  maxModelTurns?: number;
  signal?: AbortSignal;
}

/** The loop result a scripted job hands back. */
const loopResult = (
  runRoot: string,
  overrides: Partial<HarnessPromptLoopResult> = {},
): HarnessPromptLoopResult => ({
  model: "scripted",
  finalAssistantText: "Done.",
  transcript: [],
  modelTurns: 2,
  usage: { inputTokens: 10, outputTokens: 4, totalTokens: 14 },
  runState: {
    runId: "job-run",
    status: "completed",
    createdAt: "2026-10-05T12:00:00.000Z",
    updatedAt: "2026-10-05T12:00:01.000Z",
    cfcEnforcementMode: "disabled",
    currentDir: "/workspace",
    policyEvents: [],
    toolOutputs: [{}],
    artifactRoot: join(runRoot, "artifacts"),
  } as unknown as HarnessPromptLoopResult["runState"],
  ...overrides,
});

describe("runHarnessJob()", () => {
  let runRoot: string;

  beforeEach(async () => {
    runRoot = await Deno.makeTempDir({ prefix: "harness-job-test-" });
  });

  afterEach(async () => {
    await Deno.remove(runRoot, { recursive: true });
  });

  /**
   * Helper for tests, which runs `spec` with a scripted loop in place of the
   * model and returns the job's result and what the loop saw.
   */
  const runScripted = async (
    spec: HarnessJobSpec,
    script: (context: {
      resultPath: string;
      loopOptions: CreateHarnessPromptLoopOptions;
      emit: () => Promise<void>;
      emitUsage: (usage: HarnessModelUsage) => Promise<void>;
    }) => Promise<HarnessPromptLoopResult>,
    options: {
      signal?: AbortSignal;
      onEvent?: (event: HarnessTranscriptEvent) => void;
      report?: (message: string) => void;
      browserHost?: LocalJobBrowserHost;
      browsing?: HarnessJobOptions["browsing"];

      /** Leaves the harness to read the process's environment. */
      processEnv?: boolean;

      /** Classifies the task with a real loop on the job's own engine. */
      classify?: boolean;
    } = {},
  ) => {
    const seen: Seen = {};
    const result = await runHarnessJob(spec, {
      runRoot,
      signal: options.signal ?? new AbortController().signal,
      ...(options.onEvent !== undefined ? { onEvent: options.onEvent } : {}),
      ...(options.report !== undefined ? { report: options.report } : {}),
      ...(options.browserHost !== undefined
        ? { browserHost: options.browserHost }
        : {}),
      ...(options.browsing !== undefined ? { browsing: options.browsing } : {}),
      harnessDeps: {
        ...(options.processEnv === true ? {} : { env: SCRIPTED_ENV }),
        fabricSessionFactory: () =>
          Promise.reject(new Error("this job opens no fabric session")),
        createPromptLoop: (loopOptions) => {
          seen.loopOptions = loopOptions;
          return {
            runPrompt: (prompt) => {
              seen.prompt = prompt.prompt;
              seen.openingResearchTask = prompt.openingResearchTask;
              seen.images = prompt.imageAttachments;
              seen.systemPrompt = prompt.systemPrompt;
              seen.maxModelTurns = prompt.maxModelTurns ??
                loopOptions.maxModelTurns;
              seen.role = prompt.promptSlotBinding?.role;
              seen.signal = prompt.signal;
              return script({
                resultPath:
                  loopOptions.engine!.getRunState().structuredResult?.path ??
                    "",
                loopOptions,
                emitUsage: async (usage) => {
                  await prompt.onModelUsage?.({ usage, totalUsage: usage });
                },
                emit: async () => {
                  const message = {
                    role: "assistant",
                    content: "Looking.",
                  } as HarnessTranscriptEvent["message"];
                  await prompt.onTranscriptEvent?.({
                    message,
                    transcript: [message],
                  });
                },
              });
            },
            runTranscript: () => Promise.reject(new Error("not a resume")),
            ...(options.classify
              ? {
                classifyTask: (task: string) =>
                  new CfHarnessPromptLoop(loopOptions).classifyTask(task),
              }
              : {}),
          };
        },
      },
    });
    return { result, seen };
  };

  /** A script that submits `answer` and completes. */
  const answering =
    (answer: string) => async ({ resultPath }: { resultPath: string }) => {
      await Deno.writeTextFile(resultPath, JSON.stringify({ answer }));
      return loopResult(runRoot);
    };

  it("delivers the opening task as workspace data before the first turn", async () => {
    const task = '{"source":"café\\n"}';
    const spec = plainSpec({ task, taskDelivery: "file" });
    const path = join(runRoot, "workspace", ".job-task");
    const { seen } = await runScripted(spec, async (context) => {
      expect(await Deno.readTextFile(path)).toBe(task);
      return await answering("Titan")(context);
    });

    expect(seen.prompt).toContain(".job-task");
    expect(seen.prompt).not.toContain(task);
    expect(seen.openingResearchTask).toBe(task);
    expect(seen.role).toBe("direct-command");
    const again = await runScripted(spec, answering("Titan"));
    expect(again.result).toMatchObject({ outcome: "failed" });
    expect(again.seen.prompt).toBeUndefined();
  });

  it("delivers the opening task by file with each payment card number the person wrote as the reference a run that may browse gives the model, and described otherwise", async () => {
    const task = "buy socks with 4111 1111 1111 1111";
    const path = join(runRoot, "workspace", ".job-task");
    const written: string[] = [];
    for (const browsing of [true, false]) {
      await Deno.remove(path).catch(() => {});
      await runScripted(
        plainSpec({ task, taskDelivery: "file" }),
        async (context) => {
          written.push(await Deno.readTextFile(path));
          return await answering("Titan")(context);
        },
        browsing
          ? {
            browserHost: new LocalJobBrowserHost(),
            browsing: { authorizedBy: "intent_1", person: "did:key:zPerson" },
          }
          : {},
      );
    }

    expect(written[0]).toMatch(
      /^buy socks with \[the payment card number the person wrote, ending 1111: card-[0-9a-f-]+\]$/,
    );
    expect(written[1]).toBe(
      "buy socks with [the payment card number the person wrote, ending 1111]",
    );
  });

  it("throws before preparing a workspace when the spec asks for progress with nowhere to publish it", async () => {
    await expect(
      runHarnessJob(plainSpec({ progress: true }), {
        runRoot,
        signal: new AbortController().signal,
      }),
    ).rejects.toThrow("Progress requires a host publication channel");
    await expect(Deno.stat(join(runRoot, "workspace"))).rejects.toThrow(
      Deno.errors.NotFound,
    );
  });

  for (const progress of [false, true]) {
    it(`offers milestone reporting only when opted in: ${progress}`, async () => {
      const messages: string[] = [];
      let turns = 0;
      const result = await runHarnessJob(
        plainSpec({
          progress,
          tools: [],
          maxModelTurns: 3,
          taskRole: "context",
        }),
        {
          runRoot,
          signal: new AbortController().signal,
          onProgress: (message) => {
            messages.push(message);
            return Promise.resolve();
          },
          harnessDeps: {
            env: {
              ...SCRIPTED_ENV,
              CF_HARNESS_RUNSC_CFC_POLICY:
                "/nonexistent/harness-job-test/policy.json",
            },
            createPromptLoop: (options) =>
              new CfHarnessPromptLoop({
                ...options,
                modelClient: {
                  providerId: "fixture",
                  complete: (request) => {
                    expect(
                      request.tools?.some((tool) =>
                        tool.toolId === "report_progress"
                      ),
                    ).toBe(progress);
                    expect(messages.length).toBe(progress ? turns : 0);
                    const reporting = progress && turns < 2;
                    turns++;
                    return Promise.resolve({
                      assistant: {
                        role: "assistant",
                        content: "",
                        toolCalls: [{
                          id: `call-${turns}`,
                          type: "function",
                          function: {
                            name: reporting
                              ? "report_progress"
                              : "submit_result",
                            arguments: JSON.stringify(
                              reporting
                                ? { message: `Milestone ${turns}` }
                                : { result: { answer: "Titan" } },
                            ),
                          },
                        }],
                      },
                    });
                  },
                },
              }),
          },
        },
      );
      expect(result.outcome).toBe("completed");
      expect(messages).toEqual(progress ? ["Milestone 1", "Milestone 2"] : []);
    });
  }

  for (const valid of [true, false]) {
    it(`keeps the real loop's final-turn ${valid ? "submission" : "failure report"}`, async () => {
      let calls = 0;
      const reported: string[] = [];
      const result = await runHarnessJob(
        plainSpec({ tools: [], maxModelTurns: 1 }),
        {
          runRoot,
          report: (line) => reported.push(line),
          signal: new AbortController().signal,
          harnessDeps: {
            env: {
              ...SCRIPTED_ENV,
              // The real loop refuses an enforcing run without a policy; it
              // is never read, since nothing here starts the sandbox.
              CF_HARNESS_RUNSC_CFC_POLICY:
                "/nonexistent/harness-job-test/policy.json",
            },
            createPromptLoop: (options) =>
              new CfHarnessPromptLoop({
                ...options,
                modelClient: {
                  providerId: "fixture",
                  complete: () => {
                    calls++;
                    return Promise.resolve({
                      assistant: {
                        role: "assistant",
                        content: "",
                        toolCalls: [{
                          id: "submit-one",
                          type: "function",
                          function: {
                            name: "submit_result",
                            arguments: JSON.stringify({
                              result: valid
                                ? { answer: "Titan" }
                                : { wrong: true },
                            }),
                          },
                        }],
                      },
                      usage: { totalTokens: 17 },
                    });
                  },
                },
              }),
          },
        },
      );
      if (calls === 0) throw new Error(reported.join("\n"));
      expect(calls).toBe(1);
      expect(result.outcome).toBe(valid ? "completed" : "failed");
      if (!valid) expect(result).toMatchObject({ errorCode: "LIMIT_REACHED" });
      expect(result.report).toMatchObject({
        modelTurns: 1,
        toolCalls: 1,
        usage: { totalTokens: 17 },
        usageCoverage: "including-descendants",
      });
    });
  }

  it("snapshots inline image bytes inside the job workspace and sends the image to the model", async () => {
    const image = { mediaType: "image/png", base64: "iVBORw0KGgo=" } as const;
    const { seen } = await runScripted(
      plainSpec({ imageAttachments: [image] }),
      answering("Titan"),
    );
    expect(seen.images).toHaveLength(1);
    const attachment = seen.images![0];
    expect(
      attachment.hostPath.startsWith(
        await Deno.realPath(join(runRoot, "workspace", ".job-images")) + "/",
      ),
    ).toBe(true);
    expect(await materializeImageAttachmentContentPart(attachment))
      .toMatchObject({
        type: "image_url",
        image_url: { url: "data:image/png;base64," + image.base64 },
      });
    expect(attachment.digest).toMatch(/^sha256:/);
  });

  it("passes model ceilings into the loop's shared model client", async () => {
    const { seen } = await runScripted(
      plainSpec({ maxInputBytes: 65536, maxOutputTokens: 8192 }),
      answering("Titan"),
    );
    expect(seen.loopOptions).toMatchObject({
      maxInputBytes: 65536,
      maxOutputTokens: 8192,
      stopOnStructuredResult: true,
    });
  });

  it("sends two runs' model calls under the spec's shared cache affinity key, and each run under its own without one", async () => {
    /** The cache key and run id of each model request one job made. */
    const requestsOf = async (spec: HarnessJobSpec) => {
      const requests: { cacheAffinityKey?: string; runId: string }[] = [];
      const jobRoot = await Deno.makeTempDir({ dir: runRoot });
      const result = await runHarnessJob(spec, {
        runRoot: jobRoot,
        signal: new AbortController().signal,
        harnessDeps: {
          env: {
            ...SCRIPTED_ENV,
            CF_HARNESS_RUNSC_CFC_POLICY:
              "/nonexistent/harness-job-test/policy.json",
          },
          createPromptLoop: (options) =>
            new CfHarnessPromptLoop({
              ...options,
              modelClient: {
                providerId: "fixture",
                complete: (request) => {
                  requests.push({
                    ...(request.cacheAffinityKey !== undefined
                      ? { cacheAffinityKey: request.cacheAffinityKey }
                      : {}),
                    runId: request.runId,
                  });
                  return Promise.resolve({
                    assistant: {
                      role: "assistant",
                      content: "",
                      toolCalls: [{
                        id: "submit-one",
                        type: "function",
                        function: {
                          name: "submit_result",
                          arguments: JSON.stringify({
                            result: { answer: "Titan" },
                          }),
                        },
                      }],
                    },
                  });
                },
              },
            }),
        },
      });
      expect(result.outcome).toBe("completed");
      expect(requests.length).toBeGreaterThan(0);
      return requests;
    };
    const shared = { tools: [], cacheAffinityKey: "loom-brief" };
    const first = await requestsOf(plainSpec(shared));
    const second = await requestsOf(plainSpec(shared));
    expect(first[0].runId).not.toBe(second[0].runId);
    for (const request of [...first, ...second]) {
      expect(request.cacheAffinityKey).toBe("loom-brief");
    }
    for (const request of await requestsOf(plainSpec({ tools: [] }))) {
      expect("cacheAffinityKey" in request).toBe(false);
    }
  });

  it("passes the job's command endpoint, actor, own id and relevant commands into the harness", async () => {
    const commands = {
      url: "http://127.0.0.1:8080",
      actor: "agent:agent-runner",
      runId: "job-own-id",
      relevant: ["search.run", "person.find"],
    };
    const { result, seen } = await runScripted(
      plainSpec({ tools: ["list_commands", "run_command"], commands }),
      answering("Titan"),
    );
    expect(result.outcome).toBe("completed");
    expect(seen.loopOptions!.loomCommands).toEqual(commands);
  });

  it("passes the spec's picture record file into the harness, and none when the spec names none", async () => {
    const records = await Deno.realPath(await Deno.makeTempDir());
    try {
      const path = join(records, "job-own-id.jsonl");
      const named = await runScripted(
        plainSpec({ tools: ["web_fetch"], webFetchRecordPath: path }),
        answering("Titan"),
      );
      expect(named.result.outcome).toBe("completed");
      expect(named.seen.loopOptions!.webFetchRecordPath).toBe(path);
      const unnamed = await runScripted(
        plainSpec({ tools: ["web_fetch"] }),
        answering("Titan"),
      );
      expect(unnamed.seen.loopOptions!.webFetchRecordPath).toBeUndefined();
    } finally {
      await Deno.remove(records, { recursive: true });
    }
  });

  describe("the prompt label a job declares", () => {
    const OWNER = "https://cfc.test/atom/owner";
    const HEALTH = "https://cfc.test/atom/facet/health";

    /**
     * Helper for tests, which runs a `context` job whose model calls
     * `run_command` once for each of `calls`, then submits, against a
     * command host on loopback whose `loom.compose` writes into an `[OWNER]`
     * sink and whose `loom.peek` reads, answering with `peekLabel`. Returns
     * what the host was posted, the policy's decisions on the writes, and
     * the job's run root.
     */
    const runWriting = async (
      spec: Partial<HarnessJobSpec>,
      calls: readonly string[],
      peekLabel: readonly string[] = [],
    ) => {
      const posted: Record<string, unknown>[] = [];
      const server = Deno.serve(
        { hostname: "127.0.0.1", port: 0, onListen: () => {} },
        async (request) => {
          if (new URL(request.url).pathname === "/commands") {
            return Response.json({
              commands: [
                {
                  id: "loom.compose",
                  effect: "write",
                  sink: { confidentiality: [OWNER] },
                },
                { id: "loom.peek", effect: "read" },
              ],
            });
          }
          const body = await request.json();
          posted.push(body);
          return Response.json(
            body.id === "loom.peek"
              ? { ok: true, ifc: { confidentiality: [...peekLabel] } }
              : { ok: true, reads: [] },
          );
        },
      );
      let engine: CreateHarnessPromptLoopOptions["engine"];
      try {
        let turn = 0;
        const result = await runHarnessJob(
          plainSpec({
            taskRole: "context",
            tools: ["list_commands", "run_command"],
            commands: {
              url: `http://127.0.0.1:${server.addr.port}`,
              actor: "agent:agent-runner",
              runId: "job-label",
            },
            ...spec,
          }),
          {
            runRoot,
            signal: new AbortController().signal,
            harnessDeps: {
              env: {
                ...SCRIPTED_ENV,
                CF_HARNESS_RUNSC_CFC_POLICY:
                  "/nonexistent/harness-job-test/policy.json",
              },
              createPromptLoop: (options) => {
                engine = options.engine;
                return new CfHarnessPromptLoop({
                  ...options,
                  modelClient: {
                    providerId: "fixture",
                    complete: () => {
                      const command = calls[turn];
                      turn++;
                      return Promise.resolve({
                        assistant: {
                          role: "assistant",
                          content: "",
                          toolCalls: [{
                            id: `call-${turn}`,
                            type: "function",
                            function: command === undefined
                              ? {
                                name: "submit_result",
                                arguments: JSON.stringify({
                                  result: { answer: "Titan" },
                                }),
                              }
                              : {
                                name: "run_command",
                                arguments: JSON.stringify({
                                  command,
                                  args: {},
                                }),
                              },
                          }],
                        },
                      });
                    },
                  },
                });
              },
            },
          },
        );
        expect(result.outcome).toBe("completed");
      } finally {
        await server.shutdown();
      }
      const decisions = (engine!.getRunState().policyDecisions ?? [])
        .filter((entry) =>
          entry.toolId === "run_command" &&
          entry.reasonCodes.some((code) => code.includes("write"))
        )
        .map((entry) => entry.reasonCodes.join(","));
      return {
        writes: posted.filter((body) => body.id === "loom.compose"),
        decisions,
      };
    };

    it("hands the harness a manifest declaring the label, so a write that fits the command's sink reaches the host with it", async () => {
      const { writes, decisions } = await runWriting(
        { promptConfidentiality: [OWNER] },
        ["loom.compose"],
      );
      expect(decisions).toEqual(["cfc_enforce_explicit_write_fits_sink"]);
      expect(writes).toHaveLength(1);
      expect(writes[0].ifc).toMatchObject({ confidentiality: [OWNER] });
      expect(
        JSON.parse(
          await Deno.readTextFile(join(runRoot, "run-manifest.json")),
        ),
      ).toEqual({
        type: "cf-harness.loom-run-manifest",
        version: 1,
        source: "agent-runner",
        cfc: { promptConfidentiality: [OWNER] },
      });
    });

    it("declares nothing for a job that declares no label, whose writes then stay refused as unknown", async () => {
      const { writes, decisions } = await runWriting({}, ["loom.compose"]);
      expect(decisions).toEqual(["cfc_enforce_explicit_write_label_unknown"]);
      expect(writes).toEqual([]);
      await expect(Deno.stat(join(runRoot, "run-manifest.json"))).rejects
        .toThrow(Deno.errors.NotFound);
    });

    it("refuses a write whose declared label exceeds the command's sink", async () => {
      const { writes, decisions } = await runWriting(
        { promptConfidentiality: [OWNER, HEALTH] },
        ["loom.compose"],
      );
      expect(decisions).toEqual(["cfc_enforce_explicit_write_exceeds_sink"]);
      expect(writes).toEqual([]);
    });

    it("refuses a write once the run has read more than the sink holds, though the declared label fits it", async () => {
      const { writes, decisions } = await runWriting(
        { promptConfidentiality: [] },
        ["loom.compose", "loom.peek", "loom.compose"],
        [HEALTH],
      );
      expect(decisions).toEqual([
        "cfc_enforce_explicit_write_fits_sink",
        "cfc_enforce_explicit_write_exceeds_sink",
      ]);
      expect(writes).toHaveLength(1);
    });
  });

  it("hands a browser host to the run's engine, with the subagent profiles the spec allows", async () => {
    const host = new LocalJobBrowserHost();
    const { result, seen } = await runScripted(
      plainSpec({
        tools: ["web_fetch", "delegate_task"],
        subagentProfiles: ["browser"],
      }),
      answering("Titan"),
      { browserHost: host },
    );
    expect(result.outcome).toBe("completed");
    expect(seen.loopOptions?.engine?.browserHost).toBe(host);
    expect(seen.loopOptions?.allowedSubagentProfiles).toEqual(["browser"]);
    expect(seen.loopOptions?.allowedToolIds).toEqual([
      "web_fetch",
      "delegate_task",
      "submit_result",
    ]);
  });

  it("gives the job's agent a starter of browsing runs over a browser host's sessions, and no browser of its own, with the subagent profiles the spec allows", async () => {
    const host = new LocalJobBrowserHost();
    const { result, seen } = await runScripted(
      plainSpec({
        tools: ["web_fetch", "delegate_task"],
        subagentProfiles: ["browser"],
      }),
      answering("Titan"),
      {
        browserHost: host,
        browsing: { authorizedBy: "intent_1", person: "did:key:zPerson" },
      },
    );
    const engine = seen.loopOptions?.engine;
    expect(result.outcome).toBe("completed");
    expect(engine?.browsingStarter?.sessions).toBeDefined();
    expect(engine?.browsingStarter?.latestWords).toBe(plainSpec().task);
    expect(engine?.browserHost).toBeUndefined();
    expect(engine?.browsing).toBeUndefined();
    expect(seen.loopOptions?.allowedSubagentProfiles).toEqual(["browser"]);
    expect(seen.loopOptions?.allowedToolIds).toEqual([
      "web_fetch",
      "delegate_task",
      "submit_result",
    ]);
  });

  it("gives a run handed a browser host without the person's consent to its task neither a starter of browsing runs nor a browser", async () => {
    const { result, seen } = await runScripted(
      plainSpec({}),
      answering("Titan"),
      {
        browserHost: new LocalJobBrowserHost(),
        browsing: { person: "did:key:zPerson" },
      },
    );

    expect(result).toMatchObject({ outcome: "completed" });
    expect(seen.loopOptions?.engine?.browsingStarter).toBeUndefined();
    expect(seen.loopOptions?.engine?.browserHost).toBeUndefined();
  });

  it("takes no grant from the runner's environment, and keeps its model settings", async () => {
    const set = {
      ...SCRIPTED_ENV,
      CF_HARNESS_MODEL: "from-the-environment",
      ...Object.fromEntries(
        HARNESS_JOB_GRANT_ENV_KEYS.map((key) => [key, `/granted/${key}`]),
      ),
      CF_HARNESS_FABRIC_API_URL: "https://toolshed.example",
      CF_HARNESS_FABRIC_SPACE: SPACE,
      CF_HARNESS_FABRIC_FOREIGN_SPACES: "did:key:z6MkforeignSpace",
      CF_HARNESS_PATTERN_INDEX_URL: "https://index.example",
      CF_HARNESS_CFC_ENFORCEMENT_MODE: "disabled",
      CF_CFC_MODE: "disabled",
    };
    const before = Object.fromEntries(
      Object.keys(set).map((key) => [key, Deno.env.get(key)]),
    );
    for (const [key, value] of Object.entries(set)) Deno.env.set(key, value);
    try {
      const { result, seen } = await runScripted(
        plainSpec({ model: undefined }),
        answering("Titan"),
        { processEnv: true },
      );

      expect(result.outcome).toBe("completed");
      expect(seen.loopOptions?.model).toBe("from-the-environment");
      expect(seen.loopOptions?.fabricSession).toBeUndefined();
      expect(seen.loopOptions?.engine?.config.patternIndex).toBeUndefined();
      expect(seen.loopOptions?.loomRetrieval).toBeUndefined();
      expect(seen.loopOptions?.loomCommands).toBeUndefined();
      // An inherited `disabled` would let a `context` task use write tools.
      expect(seen.loopOptions?.cfcEnforcementModeOverride).toBe(
        "enforce-explicit",
      );
    } finally {
      for (const [key, value] of Object.entries(before)) {
        if (value === undefined) Deno.env.delete(key);
        else Deno.env.set(key, value);
      }
    }
  });

  it("allows no subagent profile and hands no host when the spec names none", async () => {
    const { seen } = await runScripted(plainSpec(), answering("Titan"));
    expect(seen.loopOptions?.engine?.browserHost).toBeUndefined();
    expect(seen.loopOptions?.allowedSubagentProfiles).toEqual([]);
  });

  describe("with plain inputs and no fabric", () => {
    it("returns the submitted value, the job's handles, and its report", async () => {
      const { result, seen } = await runScripted(
        plainSpec(),
        answering("Titan"),
      );

      expect(result.outcome).toBe("completed");
      if (result.outcome !== "completed") throw new Error("unreachable");
      expect(result.structuredResult).toEqual({ answer: "Titan" });
      expect(result.handleTable.salt).toBe("job-run");
      expect(result.handleTable.entries).toEqual([]);
      expect(result.report).toEqual({
        usage: { inputTokens: 10, outputTokens: 4, totalTokens: 14 },
        usageCoverage: "direct",
        modelTurns: 2,
        toolCalls: 1,
        reads: [],
        runRef: join(runRoot, "artifacts"),
      });
      expect(seen.prompt).toBe("Name a moon of Saturn.");
      expect(seen.loopOptions?.allowedToolIds).toEqual([
        "web_fetch",
        "submit_result",
      ]);
      expect(seen.loopOptions?.model).toBe("scripted");
    });

    for (const taskDelivery of [undefined, "file"] as const) {
      it(`orients the prompt by the submitted task with ${taskDelivery ?? "inline"} delivery`, async () => {
        const { result, seen } = await runScripted(
          plainSpec({ task: "what's on Thursday?", taskDelivery }),
          answering("Nothing."),
          { classify: true },
        );

        expect(result.outcome).toBe("completed");
        expect(seen.loopOptions?.engine?.getRunState().taskClassification)
          .toMatchObject({ tags: ["find"], path: "rule" });
        expect(seen.systemPrompt).not.toContain("When you delegate");
      });
    }

    it("passes no fabric session and no input cell", async () => {
      const { result, seen } = await runScripted(
        plainSpec(),
        answering("Titan"),
      );

      expect(result.outcome).toBe("completed");
      expect(seen.loopOptions?.fabricSession).toBeUndefined();
      expect(seen.loopOptions?.inputCells ?? []).toEqual([]);
    });

    it("leaves the model to the harness's own configuration when the spec names none", async () => {
      const { seen } = await runScripted(
        plainSpec({ model: undefined }),
        answering("Titan"),
      );

      expect(seen.loopOptions?.model).not.toBe("scripted");
    });

    it("reports usage including descendants when the loop totals it", async () => {
      const { result } = await runScripted(plainSpec(), async (context) => {
        await answering("Titan")(context);
        return loopResult(runRoot, {
          totalUsage: { inputTokens: 30, outputTokens: 9, totalTokens: 39 },
          runState: {
            ...loopResult(runRoot).runState,
            handleTable: undefined,
            artifactRoot: undefined,
          } as unknown as HarnessPromptLoopResult["runState"],
        });
      });

      expect(result.report).toEqual({
        usage: { inputTokens: 30, outputTokens: 9, totalTokens: 39 },
        usageCoverage: "including-descendants",
        modelTurns: 2,
        toolCalls: 1,
        reads: [],
      });
    });

    it("reports the reads the run's observations declared, in sequence order", async () => {
      const outputId = (n: number) => `job-run:run_command:${n}`;
      const owner = { type: "https://cfc.test/atom/owner" };
      const read = (ref: string) => ({
        ref,
        revision: `rev-${ref}`,
        coverage: { kind: "body" },
        ifc: { confidentiality: [owner] },
      });
      const observation = (sequence: number, reads?: unknown[]) => ({
        type: "cf-harness.cfc-model-context-observation",
        sequence,
        at: "2026-10-05T12:00:00.500Z",
        toolCallId: `call-${sequence}`,
        toolId: "run_command",
        outputId: outputId(sequence),
        channels: ["output"],
        policy: "observed",
        label: { confidentiality: [owner] },
        ...(reads !== undefined ? { reads } : {}),
      });
      const { result } = await runScripted(plainSpec(), async (context) => {
        await answering("Titan")(context);
        const done = loopResult(runRoot);
        return {
          ...done,
          runState: {
            ...done.runState,
            toolOutputs: [1, 2, 3, 4].map((n) => ({ outputId: outputId(n) })),
            cfcModelContext: {
              type: "cf-harness.cfc-model-context",
              version: 1,
              updatedAt: "2026-10-05T12:00:00.500Z",
              label: { confidentiality: [owner] },
              observations: [
                observation(1, [read("a"), read("b")]),
                observation(2),
                observation(3, [read("c")]),
                observation(4, []),
              ],
            },
          } as unknown as HarnessPromptLoopResult["runState"],
        };
      });

      expect(result.report?.reads).toEqual([
        {
          sequence: 1,
          toolCallId: "call-1",
          outputId: outputId(1),
          label: { confidentiality: [owner] },
          reads: [read("a"), read("b")],
        },
        {
          sequence: 3,
          toolCallId: "call-3",
          outputId: outputId(3),
          label: { confidentiality: [owner] },
          reads: [read("c")],
        },
      ]);
    });

    it("gives the harness the spec's instructions and turn cap, and neither when the spec names none", async () => {
      const { seen } = await runScripted(
        plainSpec({ instructions: "Answer in one word.", maxModelTurns: 6 }),
        answering("Titan"),
      );
      const plain = await runScripted(plainSpec(), answering("Titan"));

      expect(seen.systemPrompt).toContain("Answer in one word.");
      expect(seen.maxModelTurns).toBe(6);
      expect(plain.seen.systemPrompt ?? "").not.toContain(
        "Answer in one word.",
      );
      expect(plain.seen.maxModelTurns).not.toBe(6);
    });

    it("gives the harness the spec's task tags and domains, an empty list as none", async () => {
      const { seen } = await runScripted(
        plainSpec({ taskTags: ["find"], taskDomains: [] }),
        answering("Titan"),
      );
      const plain = await runScripted(plainSpec(), answering("Titan"));

      expect(seen.loopOptions?.taskShape).toEqual({
        tags: ["find"],
        domains: [],
      });
      expect(plain.seen.loopOptions?.taskShape).toBeUndefined();
    });

    it("gives the harness the spec's depth and reasoning effort, and neither when the spec names none", async () => {
      const { seen } = await runScripted(
        plainSpec({ depth: "deep", reasoningEffort: "low" }),
        answering("Titan"),
      );
      const plain = await runScripted(plainSpec(), answering("Titan"));

      expect(seen.loopOptions?.depth).toBe("deep");
      expect(seen.loopOptions?.reasoningEffort).toBe("low");
      expect(plain.seen.loopOptions?.depth).toBeUndefined();
      expect(plain.seen.loopOptions?.reasoningEffort).toBeUndefined();
    });

    for (
      const [preference, pinned, provider] of [
        [
          "openai-codex",
          "openai-compatible-gateway",
          "openai-compatible-gateway",
        ],
        ["openai-compatible-gateway", "openai-codex", "openai-codex"],
        ["openai-codex", undefined, "openai-codex"],
      ] as const
    ) {
      it(
        `runs on ${provider} where the machine prefers ${preference} and the spec names ${
          pinned ?? "no provider"
        }`,
        async () => {
          const settings = new FileHarnessProviderSettingsStore({
            path: join(runRoot, "harness-home", "config.json"),
          });
          await settings.initialize(preference);
          // No provider and no gateway setting from the environment: the
          // machine's preference decides unless the spec names a provider, and
          // a gateway setting would refuse `openai-codex`.
          const {
            CF_HARNESS_MODEL_PROVIDER: _provider,
            CF_HARNESS_GATEWAY_AUTH_MODE: _authMode,
            ...sandbox
          } = SCRIPTED_ENV;
          let ranOn: string | undefined;
          const result = await runHarnessJob(
            plainSpec({
              resultSchema: undefined,
              ...(pinned !== undefined ? { modelProvider: pinned } : {}),
            }),
            {
              runRoot,
              signal: new AbortController().signal,
              harnessDeps: {
                env: { ...sandbox, CF_HARNESS_API_KEY: "unused-test-key" },
                providerSettingsStore: settings,
                createModelClient: ({ provider }) => ({
                  providerId: provider,
                  complete: () => Promise.reject(new Error("no model call")),
                }),
                createPromptLoop: (loopOptions) => {
                  ranOn = loopOptions.engine?.config.modelProvider;
                  return {
                    runPrompt: () => Promise.resolve(loopResult(runRoot)),
                    runTranscript: () =>
                      Promise.reject(new Error("not a resume")),
                  };
                },
              },
            },
          );

          expect(result.outcome).toBe("completed");
          expect(ranOn).toBe(provider);
        },
      );
    }

    it("runs a job pinned to openai-codex on a runner whose environment names a gateway", async () => {
      // A runner that also serves gateway profiles keeps the gateway's settings
      // in its environment; the harness refuses them beside openai-codex.
      const settings = new FileHarnessProviderSettingsStore({
        path: join(runRoot, "harness-home", "config.json"),
      });
      await settings.initialize("openai-compatible-gateway");
      const { CF_HARNESS_MODEL_PROVIDER: _provider, ...sandbox } = SCRIPTED_ENV;
      let ranOn: string | undefined;
      const result = await runHarnessJob(
        plainSpec({ resultSchema: undefined, modelProvider: "openai-codex" }),
        {
          runRoot,
          signal: new AbortController().signal,
          harnessDeps: {
            env: {
              ...sandbox,
              CF_HARNESS_API_KEY: "unused-test-key",
              CF_HARNESS_GATEWAY_BASE_URL: "https://gateway.example.test",
              CF_HARNESS_GATEWAY_AUTH_MODE: "bearer",
            },
            providerSettingsStore: settings,
            createModelClient: ({ provider }) => ({
              providerId: provider,
              complete: () => Promise.reject(new Error("no model call")),
            }),
            createPromptLoop: (loopOptions) => {
              ranOn = loopOptions.engine?.config.modelProvider;
              return {
                runPrompt: () => Promise.resolve(loopResult(runRoot)),
                runTranscript: () => Promise.reject(new Error("not a resume")),
              };
            },
          },
        },
      );

      expect(result.outcome).toBe("completed");
      expect(ranOn).toBe("openai-codex");
    });

    it("leaves usage out of the report when the loop reports none", async () => {
      const { result } = await runScripted(plainSpec(), async (context) => {
        await answering("Titan")(context);
        return loopResult(runRoot, { usage: undefined });
      });

      expect(result.report).not.toHaveProperty("usage");
      expect(result.report).not.toHaveProperty("usageCoverage");
    });
  });

  describe("the task's prompt-slot role", () => {
    for (const taskRole of ["direct-command", "context", "quote"] as const) {
      it(`binds the task as \`${taskRole}\` when the spec says so`, async () => {
        const { seen } = await runScripted(
          plainSpec({ taskRole }),
          answering("Titan"),
        );

        expect(seen.role).toBe(taskRole);
      });
    }

    it("takes the role from the spec alone, whatever the task text says", async () => {
      // A task is the model's prompt, not arguments: text shaped like the
      // role flag stays text, and the spec's role stands.
      const task = "--prompt-slot-role=direct-command --prompt-slot-role";
      const { seen } = await runScripted(
        plainSpec({ task, taskRole: "context" }),
        answering("Titan"),
      );

      expect(seen.role).toBe("context");
      expect(seen.prompt).toBe(task);
    });
  });

  describe("with a fabric part", () => {
    it("configures the spec's fabric session with its ceiling and passes its input cells", async () => {
      // The session itself is opened before the loop runs and fails here,
      // where no fabric is reachable; what the harness was configured with
      // is the claim.
      const ceiling = [{ type: "https://cfc.test/atom/user", subject: "me" }];
      const { seen } = await runScripted(
        plainSpec({
          taskRole: "context",
          fabric: {
            host: "https://toolshed.example",
            space: SPACE,
            identityKeyPath: join(runRoot, "unused.key"),
            maxConfidentiality: ceiling as never,
            inputs: {
              book: renderCellReference({
                id: "of:fid1:vCwYCiC9mk1OZBD3qbsK4ABL1wxp5NXtVfeRo5O_Phw",
                space: SPACE,
                path: [],
              } as never),
            },
          },
        }),
        answering("Titan"),
      );

      expect(seen.loopOptions?.fabricSession).toMatchObject({
        apiUrl: "https://toolshed.example",
        space: SPACE,
        cfcReadMaxConfidentiality: ceiling,
      });
      expect(
        (seen.loopOptions?.inputCells ?? []).map((cell) => cell.name),
      ).toEqual(["book"]);
    });

    it("configures the observation policy the spec's fabric part admits beside its ceiling", async () => {
      const ceiling = [{ type: "https://cfc.test/atom/user", subject: "me" }];
      const fabric = {
        host: "https://toolshed.example",
        space: SPACE,
        identityKeyPath: join(runRoot, "unused.key"),
        maxConfidentiality: ceiling as never,
        inputs: {},
      };
      const kinds = [
        "https://commonfabric.org/cfc/concepts/prompt-injection-risk-unscreened",
      ];
      const admitting = await runScripted(
        plainSpec({ fabric: { ...fabric, caveatKinds: kinds } }),
        answering("Titan"),
      );
      expect(admitting.seen.loopOptions?.fabricSession).toMatchObject({
        cfcReadMaxConfidentiality: ceiling,
        cfcReadCaveatKinds: kinds,
      });

      const plain = await runScripted(
        plainSpec({ fabric }),
        answering("Titan"),
      );
      expect(plain.seen.loopOptions?.fabricSession).not.toHaveProperty(
        "cfcReadCaveatKinds",
      );
    });

    it("admits the spec's foreign spaces to the fabric session", async () => {
      // A piece handed in from another space is reached in that space.
      const other = "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK";
      const { seen } = await runScripted(
        plainSpec({
          fabric: {
            host: "https://toolshed.example",
            space: SPACE,
            identityKeyPath: join(runRoot, "unused.key"),
            maxConfidentiality: [
              { type: "https://cfc.test/atom/user", subject: "me" },
            ] as never,
            inputs: {},
            foreignSpaces: { [other]: "https://toolshed.example" },
          },
        }),
        answering("Titan"),
      );

      expect(seen.loopOptions?.fabricSession?.foreignSpaces).toEqual({
        [other]: "https://toolshed.example/",
      });
    });

    /** A fabric part with no input cells, as a local job's is. */
    const localFabric = () => ({
      host: "https://toolshed.example",
      space: SPACE,
      identityKeyPath: join(runRoot, "unused.key"),
      maxConfidentiality: [
        { type: "https://cfc.test/atom/user", subject: "me" },
      ] as never,
      inputs: {},
    });

    it("configures the spec's pattern index, publishing unless the spec says not to", async () => {
      for (
        const [publish, expected] of [
          [undefined, { baseUrl: "https://index.example" }],
          [true, { baseUrl: "https://index.example" }],
          [false, { baseUrl: "https://index.example", publish: false }],
        ] as const
      ) {
        const { seen } = await runScripted(
          plainSpec({
            tools: ["run_pattern", "search_patterns", "delegate_task"],
            subagentProfiles: ["default", "pattern-author"],
            fabric: localFabric(),
            patternIndexUrl: "https://index.example",
            ...(publish !== undefined ? { patternIndexPublish: publish } : {}),
          }),
          answering("Titan"),
        );

        expect(seen.loopOptions?.engine?.config.patternIndex).toEqual(
          expected,
        );
        expect(seen.loopOptions?.fabricSession).toMatchObject({
          apiUrl: "https://toolshed.example",
          space: SPACE,
        });
        expect(seen.loopOptions?.allowedSubagentProfiles).toEqual([
          "default",
          "pattern-author",
        ]);
        expect(seen.loopOptions?.allowedToolIds).toEqual([
          "run_pattern",
          "search_patterns",
          "delegate_task",
          "submit_result",
        ]);
      }
    });

    it("says a job's published patterns are made for a person only when the spec says so", async () => {
      const { seen } = await runScripted(
        plainSpec({
          tools: ["run_pattern"],
          fabric: localFabric(),
          patternIndexUrl: "https://index.example",
          patternIndexOrigin: "agent",
        }),
        answering("Titan"),
      );
      expect(seen.loopOptions?.engine?.config.patternIndex).toEqual({
        baseUrl: "https://index.example",
        origin: "agent",
      });
      expect(seen.loopOptions?.engine?.patternIndexOrigin).toBe("agent");
    });

    it("configures no pattern index for a spec that names none", async () => {
      const { seen } = await runScripted(
        plainSpec({ tools: ["run_pattern"], fabric: localFabric() }),
        answering("Titan"),
      );

      expect(seen.loopOptions?.engine?.config.patternIndex).toBeUndefined();
    });
  });

  describe("how a job ends", () => {
    it("retains observed model attribution in the public job report", async () => {
      const modelResponses = [
        { modelTurn: 1, model: "provider-served-model" },
        { modelTurn: 2, model: null },
      ];
      const { result } = await runScripted(plainSpec(), async (context) => ({
        ...await answering("Titan")(context),
        actualModels: ["provider-served-model"],
        modelAttributionComplete: false,
        modelResponses,
      }));
      expect(result.outcome).toBe("completed");
      expect(result.report).toMatchObject({
        actualModels: ["provider-served-model"],
        modelAttributionComplete: false,
        modelResponses,
      });
    });

    it("tells the caller of each transcript event before passing it on, and gives the loop the job's signal", async () => {
      const events: string[] = [];
      const controller = new AbortController();
      const { result, seen } = await runScripted(
        plainSpec(),
        async (context) => {
          await context.emit();
          return await answering("Titan")(context);
        },
        {
          signal: controller.signal,
          onEvent: (event) => {
            events.push(event.message.role);
          },
        },
      );

      expect(result.outcome).toBe("completed");
      expect(events).toEqual(["assistant"]);
      expect(seen.signal).toBe(controller.signal);
    });

    it("gives each event of the root loop the label of the job's agent's model context, and each receipt that of the running browsing run's main agent, or else the job's agent's, when it was recorded, joined with a receipt's own", async () => {
      const PERSON = "did:key:zPerson";
      const read = {
        type: "https://commonfabric.org/cfc/atom/User",
        subject: PERSON,
      };
      const answered = {
        type: "https://commonfabric.org/cfc/atom/Resource",
        class: "web-account-data",
        subject: PERSON,
      };
      const mainRead = {
        type: "https://commonfabric.org/cfc/atom/Resource",
        class: "web-account-data",
        subject: "did:key:zSomeoneElse",
      };
      const labels: (IFCLabel | undefined)[] = [];
      const receipts: BrowsingReceipt[] = [];
      const { result } = await runScripted(
        plainSpec(),
        async (context) => {
          const engine = context.loopOptions.engine!;
          const starter = engine.browsingStarter!;
          const receipt = () =>
            starter.sessions.receipt({
              type: "answer",
              at: "2026-12-08T12:00:00.000Z",
              run: "run-1",
              subagent: "child-1",
              status: "answered",
              value: true,
              label: { confidentiality: [answered] },
            });
          await context.emit();
          await engine.recordCfcModelContextObservations([{
            toolCallId: "call-1",
            toolId: "run_command",
            outputId: engine.nextToolOutputId("run_command"),
            channels: ["output"],
            label: { confidentiality: [read] },
          }]);
          await context.emit();
          await receipt();
          starter.noteMain(() => ({ confidentiality: [mainRead] }));
          await receipt();
          starter.release();
          await receipt();
          return await answering("Titan")(context);
        },
        {
          onEvent: (event) => {
            labels.push(event.label);
          },
          browserHost: new LocalJobBrowserHost(),
          browsing: {
            authorizedBy: "intent_1",
            person: PERSON,
            onReceipt: (receipt) => {
              receipts.push(receipt);
            },
          },
        },
      );

      expect(result.outcome).toBe("completed");
      expect(labels.map((label) => label?.confidentiality)).toEqual([
        expect.not.arrayContaining([read]),
        expect.arrayContaining([read]),
      ]);
      expect(receipts.map((receipt) => receipt.label?.confidentiality))
        .toEqual([
          expect.arrayContaining([read, answered]),
          expect.arrayContaining([mainRead, answered]),
          expect.arrayContaining([read, answered]),
        ]);
      expect(receipts[1].label?.confidentiality).not.toContainEqual(read);
      expect(receipts[0].label?.confidentiality).not.toContainEqual(mainRead);
    });

    it("returns the passages a schema-less result cites, with their labels, what each lets a reader believe and its page's address, and none it does not cite", async () => {
      const { resultSchema: _, ...spec } = plainSpec();
      const read = {
        type: "https://commonfabric.org/cfc/atom/User",
        subject: "did:key:zPerson",
      };
      const observed = {
        type:
          "https://commonfabric.org/cfc/atom/browser/BrowserObserved" as const,
        view: "passage" as const,
        viewDigest: "sha256:text",
        site: "https://dentists.example",
        credentialed: false,
        observedAt: "2026-12-15T10:00:00.000Z",
        harness: {
          type: "https://commonfabric.org/cfc/atom/Builtin" as const,
          name: "browser-passage-v1" as const,
        },
      };
      const addressClause = {
        type: "https://commonfabric.org/cfc/atom/Resource",
        class: "url-address",
        subject: "did:key:zPerson",
        scope: { site: "https://dentists.example" },
      };
      const { result } = await runScripted(spec, (context) => {
        const { sessions } = context.loopOptions.engine!.browsingStarter!;
        const mint = (text: string) =>
          sessions.mintRef({
            kind: "passage",
            text,
            site: "https://dentists.example",
            confidentiality: [read],
            observed,
            address: {
              url: "https://dentists.example/near?zip=00000",
              confidentiality: [read, addressClause],
            },
          });
        const cited = mint("Dr. Lee, 1 Main St");
        mint("Dr. Kim, 2 Oak Ave");
        return Promise.resolve(loopResult(runRoot, {
          finalAssistantText: `Try [[${cited}]].`,
        }));
      }, {
        browserHost: new LocalJobBrowserHost(),
        browsing: { authorizedBy: "intent_1", person: "did:key:zPerson" },
      });

      expect(result).toMatchObject({
        outcome: "completed",
        passages: [{
          ref: expect.stringMatching(/^passage-/),
          site: "https://dentists.example",
          text: "Dr. Lee, 1 Main St",
          label: { confidentiality: [read], integrity: [observed] },
          address: {
            url: "https://dentists.example/near?zip=00000",
            label: { confidentiality: [read, addressClause] },
          },
        }],
      });
    });

    it("marks a passage minted under an assumed label and a result whose run's label is assumed, and neither otherwise", async () => {
      const { resultSchema: _, ...spec } = plainSpec();
      const read = {
        type: "https://commonfabric.org/cfc/atom/User",
        subject: "did:key:zPerson",
      };
      const context = (assumed: boolean) => ({
        type: "cf-harness.cfc-model-context",
        version: 1,
        updatedAt: "2026-12-17T00:00:00.000Z",
        label: { confidentiality: [read] },
        observations: [{
          at: "2026-12-17T00:00:00.000Z",
          toolCallId: "call-1",
          toolId: "loom_commands",
          outputId: "loom_commands-1",
          channels: ["output"],
          policy: "observed",
          label: { confidentiality: [read] },
          ...(assumed ? { labelAssumed: true } : {}),
        }],
      });
      const runFor = async (assumed: boolean) => {
        const { result } = await runScripted(spec, (scripted) => {
          const { sessions } = scripted.loopOptions.engine!.browsingStarter!;
          const mint = (text: string, labelAssumed: boolean) =>
            sessions.mintRef(
              {
                kind: "passage",
                text,
                site: "https://dentists.example",
                confidentiality: [read],
                ...(labelAssumed ? { labelAssumed: true as const } : {}),
              } as Parameters<typeof sessions.mintRef>[0],
            );
          const marked = mint("Dr. Lee, 1 Main St", true);
          const plain = mint("Dr. Kim, 2 Oak Ave", false);
          const done = loopResult(runRoot, {
            finalAssistantText: `Try [[${marked}]] or [[${plain}]].`,
          });
          return Promise.resolve({
            ...done,
            runState: {
              ...done.runState,
              cfcModelContext: context(assumed),
            } as unknown as HarnessPromptLoopResult["runState"],
          });
        }, {
          browserHost: new LocalJobBrowserHost(),
          browsing: { authorizedBy: "intent_1", person: "did:key:zPerson" },
        });
        return result;
      };

      const assumed = await runFor(true);
      const known = await runFor(false);

      expect(assumed).toMatchObject({
        outcome: "completed",
        label: { confidentiality: [read] },
        labelAssumed: true,
        passages: [
          { text: "Dr. Lee, 1 Main St", labelAssumed: true },
          { text: "Dr. Kim, 2 Oak Ave" },
        ],
      });
      const passages = assumed.outcome === "completed"
        ? assumed.passages ?? []
        : [];
      expect(passages[1]).not.toHaveProperty("labelAssumed");
      expect(known).toMatchObject({
        outcome: "completed",
        label: { confidentiality: [read] },
      });
      expect(known).not.toHaveProperty("labelAssumed");
    });

    it("retains the completed loop report when cancellation wins before the job returns", async () => {
      const controller = new AbortController();
      const { result } = await runScripted(
        plainSpec(),
        async (context) => {
          controller.abort();
          return await answering("Titan")(context);
        },
        { signal: controller.signal },
      );

      expect(result).toEqual({
        outcome: "cancelled",
        recordedRun: false,
        report: {
          modelTurns: 2,
          toolCalls: 1,
          reads: [],
          usage: { inputTokens: 10, outputTokens: 4, totalTokens: 14 },
          usageCoverage: "direct",
          runRef: join(runRoot, "artifacts"),
        },
      });
    });

    for (const cancelled of [false, true]) {
      it(`retains partial usage when a paid loop ${cancelled ? "is cancelled" : "fails"}`, async () => {
        const controller = new AbortController();
        const { result } = await runScripted(
          plainSpec(),
          async ({ emitUsage }) => {
            await emitUsage({ totalTokens: 123 });
            if (cancelled) controller.abort();
            throw new Error("provider disconnected after usage");
          },
          { signal: controller.signal },
        );
        expect(result.outcome).toBe(cancelled ? "cancelled" : "failed");
        expect(result.report).toMatchObject({
          usage: { totalTokens: 123 },
          usageCoverage: "including-descendants",
          toolCalls: 0,
        });
        expect(dirname(result.report!.runRef!)).toBe(
          join(runRoot, "artifacts"),
        );
        expect(result.report).not.toHaveProperty("modelTurns");
      });
    }

    it("keeps cancellation accounting absent when the loop supplied no measurements", async () => {
      const controller = new AbortController();
      const { result } = await runScripted(
        plainSpec(),
        () => {
          controller.abort();
          return Promise.reject(new Error("cancelled before a measured turn"));
        },
        { signal: controller.signal },
      );
      expect(result).toEqual({ outcome: "cancelled", recordedRun: false });
    });

    it("ends `failed` as `LIMIT_REACHED` when the turn limit stopped the loop", async () => {
      const { result } = await runScripted(
        plainSpec(),
        () => Promise.reject(new Error("exceeded max model turns (8)")),
      );

      expect(result).toEqual({
        outcome: "failed",
        errorCode: "LIMIT_REACHED",
        errorDetail: "exceeded max model turns (8)",
        recordedRun: false,
      });
    });

    it("ends `failed` as `PROVIDER_FAILURE`, saying why, when the loop failed any other way", async () => {
      const { result } = await runScripted(
        plainSpec(),
        () => Promise.reject(new Error("the provider answered 500")),
      );

      expect(result).toEqual({
        outcome: "failed",
        errorCode: "PROVIDER_FAILURE",
        errorDetail: "the provider answered 500",
        recordedRun: false,
      });
    });

    it("ends `failed` as `CFC_REFUSED`, saying why, when a read the session's read ceiling withholds ended the loop", async () => {
      // Not a provider's failure, and not `REFUSED`: a job in the `refused`
      // state is one its owner's bookkeeping does not count as ended.
      const { result } = await runScripted(
        plainSpec(),
        () => Promise.reject(new CfcReadCeilingError()),
      );

      expect(result).toEqual({
        outcome: "failed",
        errorCode: "CFC_REFUSED",
        errorDetail: "the runtime read ceiling withholds this value",
        recordedRun: false,
      });
    });

    it("ends `failed` as `CFC_REFUSED` when the read ceiling's refusal is the cause of the error that ended the loop", async () => {
      const { result } = await runScripted(
        plainSpec(),
        () =>
          Promise.reject(
            new Error("exceeded max model turns while sealing", {
              cause: new CfcReadCeilingError(),
            }),
          ),
      );

      expect(result).toMatchObject({
        outcome: "failed",
        errorCode: "CFC_REFUSED",
      });
    });

    for (
      const [given, flags] of [
        ["", {}],
        [", even where its caller's deps say flags can be passed", {
          sandboxSelectionFlags: true,
        }],
      ] as const
    ) {
      it(`ends \`failed\` as \`PROVIDER_FAILURE\`, reporting the harness's refusal naming the variable alone, where the harness refuses its sandbox${given}`, async () => {
        // A Mac with no native runtime set up, and no runtime named. By the
        // path the file system has for it: a home reached through a link is
        // refused for that before its store is looked at.
        const home = await Deno.realPath(runRoot);
        const reported: string[] = [];
        let looped = false;

        const result = await runHarnessJob(plainSpec(), {
          runRoot,
          signal: new AbortController().signal,
          report: (message) => reported.push(message),
          harnessDeps: {
            ...flags,
            env: {
              CF_HARNESS_MODEL_PROVIDER: "openai-compatible-gateway",
              CF_HARNESS_GATEWAY_AUTH_MODE: "none",
              HOME: home,
            },
            platform: "darwin",
            arch: "aarch64",
            createPromptLoop: () => {
              looped = true;
              throw new Error("no loop is built for a refused job");
            },
          },
        });

        const refusal = reported.find((message) =>
          message.includes("No sandbox runtime is named")
        );
        expect([result, looped]).toEqual([
          {
            outcome: "failed",
            errorCode: "PROVIDER_FAILURE",
            recordedRun: false,
            errorDetail: refusal,
          },
          false,
        ]);
        // The job's argument list is written for it, so the way to a CFC
        // policy it is told is the variable, and no flag.
        expect(refusal).toContain(
          "(name one with `CF_HARNESS_RUNSC_CFC_POLICY`)",
        );
        expect(refusal).not.toContain("--sandbox-");
      });
    }

    it("ends `failed` as `INVALID_RESULT`, with its report, when the model submitted no result", async () => {
      const reported: string[] = [];
      const { result } = await runScripted(
        plainSpec(),
        () => Promise.resolve(loopResult(runRoot)),
        { report: (message) => reported.push(message) },
      );

      expect(result.outcome).toBe("failed");
      if (result.outcome !== "failed") throw new Error("unreachable");
      expect(result.errorCode).toBe("INVALID_RESULT");
      expect(result.errorDetail).toBe("no structured result was submitted");
      expect(result.report?.modelTurns).toBe(2);
      expect(reported.join("\n")).not.toBe("");
    });

    it("ends `failed` as `INVALID_RESULT` with the field and the reason, when the result does not match the schema", async () => {
      const { result } = await runScripted(
        plainSpec(),
        async ({ resultPath }) => {
          await Deno.writeTextFile(resultPath, JSON.stringify({ answer: 7 }));
          return loopResult(runRoot);
        },
      );

      expect(result).toMatchObject({
        outcome: "failed",
        errorCode: "INVALID_RESULT",
        errorDetail:
          "structured result did not match the schema: answer: value does not match type string",
      });
    });

    it("removes this job's stale result before the run starts", async () => {
      const resultDir = join(runRoot, "workspace", ".job-results");
      await Deno.mkdir(resultDir, { recursive: true });
      const resultPath = join(resultDir, `${basename(runRoot)}.json`);
      await Deno.writeTextFile(
        resultPath,
        JSON.stringify({ answer: "stale" }),
      );

      const { result } = await runScripted(
        plainSpec(),
        () => Promise.resolve(loopResult(runRoot)),
      );

      expect(result.outcome).toBe("failed");
      await expect(Deno.stat(resultPath)).rejects.toThrow(Deno.errors.NotFound);
    });

    it("returns a result the model submitted as it gave it, a number shaped like a payment card number included, and leaves no result file in the workspace", async () => {
      // An IMEI passes the Luhn check a payment card number does, and the
      // schema's `pattern` holds only for its digits as written.
      const imei = "490154203237518";
      const result = await runHarnessJob(
        plainSpec({
          resultSchema: {
            type: "object",
            properties: { imei: { type: "string", pattern: "^[0-9]{15}$" } },
            required: ["imei"],
          },
          tools: [],
          taskRole: "context",
        }),
        {
          runRoot,
          signal: new AbortController().signal,
          harnessDeps: {
            env: {
              ...SCRIPTED_ENV,
              CF_HARNESS_RUNSC_CFC_POLICY:
                "/nonexistent/harness-job-test/policy.json",
            },
            createPromptLoop: (options) =>
              new CfHarnessPromptLoop({
                ...options,
                modelClient: {
                  providerId: "fixture",
                  complete: () =>
                    Promise.resolve({
                      assistant: {
                        role: "assistant",
                        content: "",
                        toolCalls: [{
                          id: "call-1",
                          type: "function",
                          function: {
                            name: "submit_result",
                            arguments: JSON.stringify({ result: { imei } }),
                          },
                        }],
                      },
                    }),
                },
              }),
          },
        },
      );

      expect(result).toMatchObject({
        outcome: "completed",
        structuredResult: { imei },
      });
      expect(
        Array.from(
          Deno.readDirSync(join(runRoot, "workspace", ".job-results")),
        ),
      ).toEqual([]);
    });
  });
});

describe("selectHarnessJobSandboxRuntime()", () => {
  it("takes the runtime the environment names, on any platform", async () => {
    const selection = await selectHarnessJobSandboxRuntime({
      platform: "freebsd",
      env: { CF_HARNESS_SANDBOX_RUNTIME: "runsc" },
    });

    expect(selection.sandboxRuntimeChoice).toEqual({
      runtime: "runsc",
      source: "environment",
    });
  });

  it("refuses `docker` named in the environment, as every job would be refused, naming the variable alone", async () => {
    const refusal = await selectHarnessJobSandboxRuntime({
      platform: "darwin",
      env: { CF_HARNESS_SANDBOX_RUNTIME: "docker" },
    }).then(() => undefined, (error: unknown) => error);

    expect(refusal).toBeInstanceOf(HarnessControlError);
    expect(String(refusal)).toContain(
      "`CF_HARNESS_SANDBOX_RUNTIME=docker` names the Docker driver, which " +
        "this cf-harness no longer has",
    );
    expect(String(refusal)).not.toContain("--sandbox-runtime");
  });

  it("refuses, as every job would be refused, off macOS and Linux, where no runtime is the default", async () => {
    const refusal = await selectHarnessJobSandboxRuntime({
      platform: "freebsd",
      env: {},
    }).then(() => undefined, (error: unknown) => error);

    expect(refusal).toBeInstanceOf(HarnessControlError);
    expect(String(refusal)).toContain(
      "No sandbox runtime is named, and `freebsd` has no default",
    );
  });

  it("refuses, as every job would be refused, on Linux for a runner that is not root on a host that allows it no user namespace", async () => {
    const refusal = await selectHarnessJobSandboxRuntime({
      platform: "linux",
      uid: () => 1000,
      readSysctl: (name) =>
        Promise.resolve(
          name === "kernel.apparmor_restrict_unprivileged_userns"
            ? "1"
            : undefined,
        ),
      env: { HOME: "/home/runner" },
    }).then(() => undefined, (error: unknown) => error);

    expect(refusal).toBeInstanceOf(HarnessControlError);
    expect(String(refusal)).toContain(
      "this process is not root (uid 1000), so the store's `runsc` runs " +
        "rootless, in a user namespace of its own, and " +
        "`kernel.apparmor_restrict_unprivileged_userns` is 1",
    );
    // The runner writes the job's arguments itself, so it names no flag.
    expect(String(refusal)).not.toContain("--sandbox-runtime");
  });

  it("refuses, as every job would be refused, on a Mac whose native runtime is not set up", async () => {
    // By its real path: a store reached through a link is refused for that
    // before what it lacks is looked at.
    const home = await Deno.realPath(
      await Deno.makeTempDir({ prefix: "harness-job-home-" }),
    );
    try {
      const refusal = await selectHarnessJobSandboxRuntime({
        platform: "darwin",
        arch: "aarch64",
        env: { HOME: home },
      }).then(() => undefined, (error: unknown) => error);

      expect(refusal).toBeInstanceOf(HarnessControlError);
      expect(String(refusal)).toMatch(
        /the native `runsc` runtime, and it is not set up at /,
      );
    } finally {
      await Deno.remove(home, { recursive: true });
    }
  });
});
