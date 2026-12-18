import { expect } from "@std/expect";
import { createToolOutputId } from "../src/contracts/tool-result.ts";
import { describe, it } from "@commonfabric/test-support/test";
import { CFC_ATOM_TYPE, CFC_CONCEPT_KIND } from "@commonfabric/api/cfc";
import { type CfcConfClause, normalizeClause } from "@commonfabric/runner/cfc";

import {
  type BrowsingAccess,
  mainBrowsingAccess,
  type MainBrowsingInputs,
} from "../src/browsing/access.ts";
import { BrowsingSessions } from "../src/browsing/sessions.ts";
import {
  BrowsingStarter,
  givenMoreConfidentiality,
} from "../src/browsing/starter.ts";
import {
  browserTaskAtom,
  browsingPageCaveat,
  releasedToSiteAtom,
  urlAddressAtom,
  webAccountDataAtom,
  webAccountDataConfidentiality,
} from "../src/cfc-browsing.ts";
import type { BrowserHostSessionKind } from "../src/contracts/browser-host.ts";
import type { BrowsingReceipt } from "../src/contracts/browsing-receipt.ts";
import {
  CfHarnessEngine,
  type CreateHarnessEngineOptions,
} from "../src/engine.ts";
import { CfHarnessPromptLoop } from "../src/prompt-loop.ts";
import { readHarnessRunArtifacts } from "../src/artifacts.ts";
import {
  type HarnessCfcModelContext,
  harnessCfcModelContextLabelAssumed,
} from "../src/contracts/cfc-model-context.ts";
import { walk } from "@std/fs/walk";
import { READING_RUN_PROFILE } from "../src/contracts/subagent.ts";
import type { SandboxRuntime } from "../src/sandbox/types.ts";
import type { BuiltinToolId } from "../src/contracts/tool-descriptor.ts";
import { FakeBrowserHost, PLAIN_LINK } from "./browsing/fake-browser-host.ts";
import { startCommandHost } from "./support/command-host.ts";
import {
  chatViewOfRequest,
  responsesBodyFromChatFixture,
} from "./support/responses-fixture.ts";

const PERSON = "did:key:zPerson";

/** The owner clause CFS puts on the person's data. */
const OWNER = { type: CFC_ATOM_TYPE.User, subject: PERSON };

/**
 * Sandbox fixture which never starts a process, and which has a network
 * unless `networkMode` says it has none.
 */
const sandboxWith = (networkMode?: "none"): SandboxRuntime => ({
  describe: () => ({
    kind: "runsc-cfc",
    defaultWorkingDirectory: "/workspace",
    cfc: {
      runtimeRequested: true,
      workspaceMountPath: "/workspace",
      ...(networkMode === undefined ? {} : { networkMode }),
    },
  }),
  defaultWorkingDirectory: () => "/workspace",
  resolvePath: (path) => path,
  isPathWithinWorkspace: () => true,
  isPathWithinAllowedRoots: () => true,
  run: () => Promise.resolve({ stdout: "", stderr: "", exitCode: 0 }),
  runShell: () => Promise.resolve({ stdout: "", stderr: "", exitCode: 0 }),
});

const sandbox = sandboxWith();

/**
 * A model context that observed a command answer with no label and no
 * declared reads, so its label is assumed.
 */
const ASSUMED_CONTEXT: HarnessCfcModelContext = {
  type: "cf-harness.cfc-model-context",
  version: 1,
  updatedAt: "2026-12-17T00:00:00Z",
  label: { confidentiality: [] },
  observations: [{
    type: "cf-harness.cfc-model-context-observation",
    sequence: 1,
    at: "2026-12-17T00:00:00Z",
    toolCallId: "call-search",
    toolId: "loom_commands",
    outputId: createToolOutputId("job", "loom_commands", 1),
    channels: ["output"],
    policy: "observed",
    label: { confidentiality: [] },
    labelAssumed: true,
  }],
};

/**
 * Whether the first observation of the run it was made by `toolId`, among
 * the runs whose state is kept under `artifactRoot`, carries the assumed
 * mark: the run's start, not what it observed later; `undefined` where no
 * such run was kept.
 */
const assumedRunStartedBy = async (
  artifactRoot: string,
  toolId: string,
): Promise<boolean | undefined> => {
  for await (
    const entry of walk(artifactRoot, { match: [/run-state\.json$/] })
  ) {
    const state = JSON.parse(await Deno.readTextFile(entry.path));
    const context = state.cfcModelContext as HarnessCfcModelContext | undefined;
    const first = context?.observations[0];
    if (first?.toolId === toolId) return first.labelAssumed === true;
  }
  return undefined;
};

/** A command host no test reaches, which makes run_command available. */
const NO_COMMAND_HOST = {
  url: "http://127.0.0.1:9/",
  actor: "agent",
  runId: "job-1",
};

/** A skills.sh search no test calls, which makes search_skills available. */
const noSkillSearch = () =>
  Promise.reject(new Error("no test searches skills.sh"));

const scriptedFetch = (
  payloads: readonly unknown[],
  requestBodies: unknown[],
): typeof fetch =>
(_input, init) => {
  requestBodies.push(JSON.parse(String(init?.body)));
  const payload = payloads[requestBodies.length - 1];
  if (payload === undefined) {
    throw new Error("scripted fetch ran out of payloads");
  }
  return Promise.resolve(
    new Response(JSON.stringify(responsesBodyFromChatFixture(payload)), {
      status: 200,
    }),
  );
};

const toolCallTurn = (id: string, name: string, input: unknown) => ({
  choices: [{
    index: 0,
    message: {
      role: "assistant",
      content: "",
      tool_calls: [{
        id,
        type: "function",
        function: { name, arguments: JSON.stringify(input) },
      }],
    },
  }],
});

const finalTurn = (content: string) => ({
  choices: [{ index: 0, message: { role: "assistant", content } }],
});

/** The main agent's tools in a run that may browse, as a host offers them. */
const MAIN_TOOLS: BuiltinToolId[] = [
  "delegate_task",
  "bash",
  "run_pattern",
  "search_skills",
  "browser",
  "run_command",
  "browser_sessions",
  "browser_act",
  "ask_agent",
  "web_fetch",
  "browse",
  "page",
];

/** A main agent's access to `host`, which consents through an intent. */
const mainAccess = (
  host: FakeBrowserHost,
  inputs: MainBrowsingInputs = {},
) => {
  const access = mainBrowsingAccess(host, {
    authorizedBy: "intent-1",
    person: PERSON,
    browsingScope: "want-1",
    ...inputs,
  }, "find me blue socks");
  if (access === undefined) {
    throw new Error("the person consented to the prompt");
  }
  return access;
};

/** A main agent's loop over `host`. */
const mainLoop = (
  host: FakeBrowserHost,
  payloads: readonly unknown[],
  requestBodies: unknown[],
  receipts: BrowsingReceipt[] = [],
  sandboxRuntime: SandboxRuntime = sandbox,
) => {
  const browsing = mainAccess(host, {
    onReceipt: (receipt) => {
      receipts.push(receipt);
    },
  });
  return {
    browsing,
    loop: new CfHarnessPromptLoop({
      apiKey: "test-key",
      engine: new CfHarnessEngine({
        sandboxRuntime,
        runId: `run-browsing-${crypto.randomUUID()}`,
        model: "gpt-5.4",
        cfcEnforcementMode: "disabled",
        browsing,
        skillsShSearchClientFactory: noSkillSearch,
        loomCommands: NO_COMMAND_HOST,
      }),
      allowedToolIds: MAIN_TOOLS,
      allowedSubagentProfiles: ["default", "browser", "web_fetch"],
      fetchFn: scriptedFetch(payloads, requestBodies),
    }),
  };
};

/** Opens a session of `kind` on `url` in `browsing`, and returns its name. */
const openSession = async (
  browsing: BrowsingAccess,
  kind: BrowserHostSessionKind,
  url: string,
): Promise<string> => {
  const name = browsing.sessions.newSessionName(kind);
  await browsing.sessions.perform(name, { action: "session-open", kind, url });
  return name;
};

describe("prompt-loop with browser sessions", () => {
  it("briefs the main agent, offers it the session tools and nothing that reads a page or fetches, and relays a research agent's typed answer", async () => {
    const host = new FakeBrowserHost();
    const requestBodies: unknown[] = [];
    const receipts: BrowsingReceipt[] = [];
    const payloads: unknown[] = [];
    const { loop, browsing } = mainLoop(
      host,
      payloads,
      requestBodies,
      receipts,
    );
    const web = await openSession(
      browsing,
      "read-only",
      "https://search.example/",
    );
    payloads.push(
      toolCallTurn("call-ask", "ask_agent", {
        role: "research",
        session: web,
        question: "Does the shop sell blue socks?",
        answer: { type: "boolean" },
      }),
      toolCallTurn("call-open", "browse", {
        action: "open",
        url: "https://shop.example/socks",
      }),
      toolCallTurn("call-answer", "answer", { value: true }),
      finalTurn("The shop sells **blue socks**."),
    );

    const result = await loop.runPrompt({ prompt: "Find me blue socks." });

    const main = chatViewOfRequest(requestBodies[0]);
    const child = chatViewOfRequest(requestBodies[1]);
    const asked = JSON.parse(
      result.transcript.findLast((message) =>
        message.role === "tool" && message.toolName === "ask_agent"
      )?.content ?? "{}",
    );
    expect(JSON.stringify(main.messages)).toContain(
      "you never see a page",
    );
    expect(main.tools).toEqual(
      expect.arrayContaining(["browser_sessions", "browser_act", "ask_agent"]),
    );
    expect(main.tools).not.toContain("browse");
    expect(main.tools).not.toContain("page");
    expect(main.tools).not.toContain("answer");
    expect(main.tools).not.toContain("web_fetch");
    expect(main.tools).not.toContain("search_skills");
    expect(main.tools).not.toContain("browser");
    expect(main.tools).not.toContain("run_command");
    expect(main.tools).not.toContain("bash");
    // Every profile it may delegate to reaches the web, so it delegates to
    // none.
    expect(main.tools).not.toContain("delegate_task");
    expect(JSON.stringify(requestBodies[0])).not.toContain('"web_fetch"');
    expect(child.tools.sort()).toEqual(["answer", "browse"]);
    expect(JSON.stringify(child.messages[0])).toContain(
      "You are a research agent",
    );
    expect(asked).toMatchObject({ status: "answered", value: true });
    expect(result.finalAssistantText).toBe("The shop sells **blue socks**.");
    expect(receipts.map((receipt) => receipt.type)).toEqual([
      "subagent",
      "answer",
    ]);
    expect(receipts[0]).toMatchObject({
      role: "research",
      question: "Does the shop sell blue socks?",
      schema: { type: "boolean" },
    });
    // The main agent read no page, but its answer was derived from one.
    expect(result.runState.cfcModelContext?.label.confidentiality)
      .toContainEqual({
        type: CFC_ATOM_TYPE.Caveat,
        kind: CFC_CONCEPT_KIND.PromptInfluence,
        source: {
          type: CFC_ATOM_TYPE.Resource,
          class: "WebPage",
          subject: "https://shop.example",
        },
      });
  });

  for (const networkMode of [undefined, "none"] as const) {
    it(
      `offers no tool that runs in the sandbox, reads its files, or reads the person's data from the host, and no delegate_task, in a sandbox ${
        networkMode === undefined ? "with" : "without"
      } a network`,
      async () => {
        // A host's data broker is a queue of files in a mounted directory, so a
        // sandbox without a network reaches it.
        const requestBodies: unknown[] = [];
        const loop = new CfHarnessPromptLoop({
          apiKey: "test-key",
          engine: new CfHarnessEngine({
            sandboxRuntime: sandboxWith(networkMode),
            runId: `run-browsing-${crypto.randomUUID()}`,
            model: "gpt-5.4",
            cfcEnforcementMode: "disabled",
            browsing: mainAccess(new FakeBrowserHost()),
            loomCommands: NO_COMMAND_HOST,
            loomRetrieval: {
              cliPath: "/opt/loom",
              transport: { kind: "broker", queuePath: "/queue" },
            },
            loomAuthoring: {
              cliPath: "/opt/loom",
              transport: { kind: "broker", queuePath: "/queue" },
            },
          }),
          allowedSubagentProfiles: ["default"],
          fetchFn: scriptedFetch([finalTurn("Done.")], requestBodies),
        });

        await loop.runPrompt({ prompt: "Find me blue socks." });

        const { tools } = chatViewOfRequest(requestBodies[0]);
        expect(tools.sort()).toEqual([
          "ask_agent",
          "browser_act",
          "browser_sessions",
          "finish_task",
          "loom_search_released",
          "state_need",
        ]);
      },
    );
  }

  it("gives a logged-in agent page and answer, and returns its element as a node reference bound to its session", async () => {
    const host = new FakeBrowserHost();
    const requestBodies: unknown[] = [];
    const payloads: unknown[] = [];
    const { loop, browsing } = mainLoop(host, payloads, requestBodies);
    const name = await openSession(
      browsing,
      "locked-down",
      "https://shop.example/cart",
    );
    host.setElement(name, "@e3", PLAIN_LINK);
    payloads.push(
      toolCallTurn("call-ask", "ask_agent", {
        role: "logged-in",
        session: name,
        question: "Which element opens the next page?",
        answer: { type: "node-ref" },
      }),
      toolCallTurn("call-look", "page", { action: "snapshot" }),
      toolCallTurn("call-answer", "answer", { value: "@e3" }),
      finalTurn("Found it."),
    );

    const labeledWhenRecorded: boolean[] = [];
    const childLabels: boolean[] = [];
    const result = await loop.runPrompt({
      prompt: "Go to the next page.",
      onTranscriptEvent: ({ message, subagent, label }) => {
        if (message.role === "assistant" && subagent !== undefined) {
          childLabels.push(JSON.stringify(label).includes("web-account-data"));
        }
        if (message.role === "tool" && subagent === undefined) {
          labeledWhenRecorded.push(
            JSON.stringify(
              loop.engine.getRunState().cfcModelContext?.label ?? {},
            ).includes("web-account-data"),
          );
        }
      },
    });

    const child = chatViewOfRequest(requestBodies[1]);
    const asked = JSON.parse(
      result.transcript.findLast((message) =>
        message.role === "tool" && message.toolName === "ask_agent"
      )?.content ?? "{}",
    );
    expect(child.tools.sort()).toEqual(["answer", "page"]);
    // No recorded transcript holds an answer its run state does not label.
    expect(labeledWhenRecorded).toEqual([true]);
    // The child wrote its answer after reading the page, and its call for the
    // page before.
    expect(childLabels).toEqual([false, true]);
    expect(asked.status).toBe("answered");
    expect(browsing.sessions.nodeRef(asked.value)).toMatchObject({
      session: name,
      ref: "@e3",
    });
    expect(result.runState.cfcModelContext?.label.confidentiality)
      .toContainEqual(
        normalizeClause(
          webAccountDataConfidentiality(PERSON, "https://shop.example"),
        ),
      );
  });

  it("labels a reader's answer with the released hit its question shows, though it reads no page", async () => {
    const host = new FakeBrowserHost();
    const requestBodies: unknown[] = [];
    const payloads: unknown[] = [];
    const receipts: BrowsingReceipt[] = [];
    const { loop, browsing } = mainLoop(
      host,
      payloads,
      requestBodies,
      receipts,
    );
    const shop = await openSession(
      browsing,
      "locked-down",
      "https://shop.example/login",
    );
    const released = {
      type: CFC_ATOM_TYPE.Resource,
      class: "released-to-site",
      subject: PERSON,
      scope: { site: "https://shop.example" },
    };
    const hit = browsing.sessions.mintRef({
      kind: "value",
      content: '{"subject":"Your code is 4821"}',
      description: "a message",
      confidentiality: [{ anyOf: [OWNER, released] }],
      release: {
        site: "https://shop.example",
        by: "site-sent",
        intentId: "intent-1",
      },
    });
    payloads.push(
      toolCallTurn("call-ask", "ask_agent", {
        role: "logged-in",
        session: shop,
        question: "What is the code in the message?",
        answer: { type: "number" },
        values: [hit],
      }),
      toolCallTurn("call-answer", "answer", { value: 4821 }),
      finalTurn("Signed in."),
    );

    const result = await loop.runPrompt({ prompt: "Sign me in." });

    const child = chatViewOfRequest(requestBodies[1]);
    expect(child.tools.sort()).toEqual(["answer", "page"]);
    expect(JSON.stringify(child.messages)).toContain("Your code is 4821");
    expect(receipts[0]).toMatchObject({
      type: "subagent",
      role: "reader",
      label: { confidentiality: [{ anyOf: [OWNER, released] }] },
    });
    expect(JSON.stringify(receipts[0])).not.toContain("4821");
    expect(result.runState.cfcModelContext?.label.confidentiality)
      .toContainEqual({ anyOf: expect.arrayContaining([OWNER, released]) });
  });

  it("answers a stated need through a finder that has only its answer, which a value outside the need's schema does not finish, and tells the main agent no value", async () => {
    await using commandHost = startCommandHost({
      run: () =>
        Response.json({
          ok: true,
          outputs: {
            hits: [{
              sourceSystem: "apple.contacts",
              title: "Work",
              snippet: "Office: 1 Main St, 94110 San Francisco",
              ifc: { confidentiality: [OWNER] },
            }],
          },
        }),
    });
    const host = new FakeBrowserHost();
    const requestBodies: unknown[] = [];
    const receipts: BrowsingReceipt[] = [];
    const browsing = mainAccess(host, {
      onReceipt: (receipt) => {
        receipts.push(receipt);
      },
    });
    const need = {
      what: "the place where the person works",
      level: "postal code",
      schema: { type: "string", pattern: "^[0-9]{5}$", maxLength: 5 },
      why: "to search for dentists nearby",
      to: "task",
    };
    const loop = new CfHarnessPromptLoop({
      apiKey: "test-key",
      engine: new CfHarnessEngine({
        sandboxRuntime: sandbox,
        runId: `run-browsing-${crypto.randomUUID()}`,
        model: "gpt-5.4",
        cfcEnforcementMode: "disabled",
        browsing,
        skillsShSearchClientFactory: noSkillSearch,
        loomCommands: { url: commandHost.url, actor: "agent", runId: "job-1" },
      }),
      allowedToolIds: [...MAIN_TOOLS, "state_need"],
      allowedSubagentProfiles: [],
      fetchFn: scriptedFetch([
        toolCallTurn("call-need", "state_need", need),
        toolCallTurn("answer-1", "answer", {
          value: { found: true, value: "1 Main St, 94110 San Francisco" },
        }),
        toolCallTurn("answer-2", "answer", {
          value: { found: true, value: "94110" },
        }),
        finalTurn("Searching near your office."),
      ], requestBodies),
    });

    const result = await loop.runPrompt({ prompt: "find me blue socks" });

    const finder = chatViewOfRequest(requestBodies[1]);
    expect(finder.tools).toEqual(["answer"]);
    expect(JSON.stringify(finder.messages)).toContain("94110 San Francisco");
    expect(JSON.stringify(finder.messages)).toContain(
      "the place where the person works",
    );
    // The street address did not match the schema, so the finder went on.
    expect(
      JSON.stringify(chatViewOfRequest(requestBodies[2]).messages),
    ).toContain("invalid_answer");
    const main = chatViewOfRequest(requestBodies[3]);
    const told = main.messages.find((message) =>
      message.role === "tool" && message.tool_call_id === "call-need"
    );
    expect(String(told?.content)).toContain('"status":"released"');
    expect(JSON.stringify(main.messages)).not.toContain("94110");
    expect(JSON.stringify(main.messages)).not.toContain("Main St");
    expect(receipts).toContainEqual(
      expect.objectContaining({ type: "subagent", role: "finder" }),
    );
    expect(receipts).toContainEqual(
      expect.objectContaining({ type: "need", outcome: "released" }),
    );
    expect(JSON.stringify(receipts)).not.toContain("94110");
    expect(result.runState.cfcModelContext?.label.confidentiality)
      .toContainEqual({
        anyOf: [
          OWNER,
          browserTaskAtom({ person: PERSON, browsingScope: "want-1" }),
        ],
      });
    expect(browsing.sessions.taskNeeds).toBe(1);
  });

  describe("a need read at a site", () => {
    const BENEFITS = "https://benefits.example";
    const NEED = {
      what: "the person's insurance membership number",
      level: "exact",
      schema: { type: "string", maxLength: 40 },
      why: "to search for dentists that take it",
      to: "task",
      at: BENEFITS,
    };

    /**
     * A fetch that answers each request with the payload at its place in
     * `payloads`, or with what a function there returns, given the request;
     * a payload that is a `Response` is the answer itself.
     */
    const answeringFetch = (
      payloads: readonly (unknown | ((body: unknown) => unknown))[],
      requestBodies: unknown[],
    ): typeof fetch =>
    (_input, init) => {
      const body = JSON.parse(String(init?.body));
      requestBodies.push(body);
      const payload = payloads[requestBodies.length - 1];
      if (payload === undefined) {
        throw new Error("the fetch ran out of payloads");
      }
      const answer = typeof payload === "function" ? payload(body) : payload;
      return Promise.resolve(
        answer instanceof Response ? answer : new Response(
          JSON.stringify(responsesBodyFromChatFixture(answer)),
          { status: 200 },
        ),
      );
    };

    /** The text of every message `body` holds. */
    const textOf = (body: unknown) =>
      JSON.stringify(chatViewOfRequest(body).messages);

    /**
     * The turns of a reading run whose reader scrolls, reads the page, and
     * selects the number as a passage, and whose main agent gives it and
     * finishes. `opened` is told the name of the run's session.
     */
    const readingTurns = (
      host: FakeBrowserHost,
      opened: (session: string) => void,
    ) => [
      (body: unknown) => {
        const session = /locked-down session (site-[0-9a-f-]+)/.exec(
          textOf(body),
        )?.[1] ?? "";
        opened(session);
        host.setText(session, "Member number: M-123456");
        return toolCallTurn("call-ask", "ask_agent", {
          role: "logged-in",
          session,
          question: "What is the member number the page shows?",
          answer: { type: "passage" },
          ...(/value reference (value-[0-9a-f-]+)/.exec(textOf(body))
            ? {
              values: [
                /value reference (value-[0-9a-f-]+)/.exec(textOf(body))
                  ?.[1],
              ],
            }
            : {}),
        });
      },
      toolCallTurn("call-scroll", "page", {
        action: "scroll",
        direction: "down",
      }),
      toolCallTurn("call-look", "page", { action: "snapshot" }),
      toolCallTurn("call-answer", "answer", { value: "M-123456" }),
      (body: unknown) =>
        toolCallTurn("call-give", "give_value", {
          found: true,
          answer: JSON.parse(
            String(
              chatViewOfRequest(body).messages.find((message) =>
                message.tool_call_id === "call-ask"
              )?.content,
            ),
          ).outputId,
        }),
      finalTurn("Read."),
    ];

    /**
     * Runs a main agent that states `NEED` holding `holding`, and a reading run
     * whose reader scrolls, reads the page, and selects the number as a
     * passage, or whose turns are `turns`. `before` comes first in the
     * model's turns: the consent checker's, where there is one.
     */
    const readingRun = async (
      host: FakeBrowserHost,
      options: {
        holding?: CfcConfClause[];
        before?: unknown[];
        turns?: unknown[];
        signal?: AbortSignal;
        receipts?: BrowsingReceipt[];
        consent?: MainBrowsingInputs;

        /** Whether the main agent's context holds an assumed label. */
        assumed?: boolean;
        artifactRoot?: string;
      } = {},
    ) => {
      const requestBodies: unknown[] = [];
      const receipts = options.receipts ?? [];
      const browsing = mainAccess(host, {
        ...options.consent,
        readingScopes: true,
        onReceipt: (receipt) => {
          receipts.push(receipt);
        },
      });
      let session = "";
      const loop = new CfHarnessPromptLoop({
        apiKey: "test-key",
        engine: new CfHarnessEngine({
          sandboxRuntime: sandbox,
          runId: `run-browsing-${crypto.randomUUID()}`,
          model: "gpt-5.4",
          cfcEnforcementMode: "disabled",
          browsing,
          ...(options.holding !== undefined
            ? {
              inheritedCfcModelContext: {
                type: "cf-harness.cfc-model-context",
                version: 1,
                updatedAt: "2026-12-11T00:00:00.000Z",
                label: { confidentiality: options.holding },
                observations: [],
              },
            }
            : options.assumed === true
            ? { inheritedCfcModelContext: ASSUMED_CONTEXT }
            : {}),
          ...(options.artifactRoot !== undefined
            ? { artifactRoot: options.artifactRoot }
            : {}),
          loomCommands: NO_COMMAND_HOST,
        }),
        allowedToolIds: [...MAIN_TOOLS, "state_need"],
        allowedSubagentProfiles: [],
        fetchFn: answeringFetch([
          toolCallTurn("call-need", "state_need", NEED),
          ...options.before ?? [],
          ...options.turns ?? readingTurns(host, (name) => {
            session = name;
          }),
          finalTurn("Searching with your membership number."),
        ], requestBodies),
      });
      const result = await loop.runPrompt({
        prompt: "find me blue socks",
        ...(options.signal !== undefined ? { signal: options.signal } : {}),
      });
      return { result, requestBodies, receipts, browsing, session };
    };

    it("reads the value in a scope of its own, in one locked-down session at the site that the harness opens and closes, and releases it to the task by reference", async () => {
      const host = new FakeBrowserHost();

      const { result, requestBodies, receipts, browsing, session } =
        await readingRun(host);

      const reading = chatViewOfRequest(requestBodies[1]);
      const reader = chatViewOfRequest(requestBodies[2]);
      const scopes = new Set(
        host.requests.flatMap((request) =>
          request.scope === undefined ? [] : [request.scope]
        ),
      );
      expect(scopes.size).toBe(1);
      const [scope] = scopes;
      expect(scope).toMatch(/^reading-/);
      expect(host.requests.every((request) => request.scope === scope)).toBe(
        true,
      );
      expect(host.actionsOn(session)).toEqual([
        "session-open",
        "scroll",
        "snapshot",
        "session-close",
      ]);
      expect(host.operationsOn(session)[0]).toEqual({
        action: "session-open",
        kind: "locked-down",
        url: `${BENEFITS}/`,
      });
      expect(host.sessionsIn(scope)).toEqual([]);
      expect(reading.tools.sort()).toEqual([
        "ask_agent",
        "browser_act",
        "browser_sessions",
        "give_value",
      ]);
      expect(textOf(requestBodies[1])).toContain(
        `Read one value of the person's at ${BENEFITS}`,
      );
      expect(textOf(requestBodies[1])).toContain(NEED.what);
      expect(reader.tools.sort()).toEqual(["answer", "page"]);
      // The stating agent was given a reference, and never the number.
      const told = JSON.parse(
        String(
          chatViewOfRequest(requestBodies[7]).messages.find((message) =>
            message.tool_call_id === "call-need"
          )?.content,
        ),
      );
      expect(told).toMatchObject({ status: "released" });
      expect(browsing.sessions.valueRef(told.value)).toMatchObject({
        value: "M-123456",
        release: { site: null },
      });
      expect(textOf(requestBodies[7])).not.toContain("M-123456");
      expect(textOf(requestBodies[5])).not.toContain("M-123456");
      expect(receipts).toContainEqual(expect.objectContaining({
        type: "reading",
        scope,
        site: BENEFITS,
        outcome: "found",
      }));
      expect(result.finalAssistantText).toBe(
        "Searching with your membership number.",
      );
      expect(result.runState.browsingRun).toBeUndefined();
    });

    it("gives the reading run the assumed mark of the agent that states the need, and none where that agent's label is known", async () => {
      for (const assumed of [true, false]) {
        const artifactRoot = await Deno.makeTempDir({
          prefix: "cf-harness-reading-run-",
        });
        try {
          await readingRun(new FakeBrowserHost(), { assumed, artifactRoot });

          expect(await assumedRunStartedBy(artifactRoot, READING_RUN_PROFILE))
            .toBe(assumed);
        } finally {
          await Deno.remove(artifactRoot, { recursive: true });
        }
      }
    });

    it("reads a need a job's agent gives a run it starts before the run starts, and gives the run's main agent a reference to the value", async () => {
      const host = new FakeBrowserHost();
      const requestBodies: unknown[] = [];
      const receipts: BrowsingReceipt[] = [];
      const sessions = new BrowsingSessions(host, {
        person: PERSON,
        browsingScope: "want-1",
        consent: {
          intents: [{ authorizedBy: "intent-1", prompt: "find me blue socks" }],
          standingGrants: [],
        },
        onReceipt: (receipt) => {
          receipts.push(receipt);
        },
        readingScopes: true,
      });
      const { at: _at, ...rest } = NEED;
      const loop = new CfHarnessPromptLoop({
        apiKey: "test-key",
        engine: new CfHarnessEngine({
          sandboxRuntime: sandbox,
          runId: `run-job-${crypto.randomUUID()}`,
          model: "gpt-5.4",
          cfcEnforcementMode: "disabled",
          browsingStarter: new BrowsingStarter({
            sessions,
            words: "find me blue socks",
            givenMore: false,
          }),
          loomCommands: NO_COMMAND_HOST,
        }),
        allowedToolIds: [...MAIN_TOOLS, "start_browsing"],
        allowedSubagentProfiles: [],
        fetchFn: answeringFetch([
          toolCallTurn("call-start", "start_browsing", {
            task: "find a dentist that takes my insurance",
            needs: [{ ...rest, at: BENEFITS }],
          }),
          ...readingTurns(host, () => {}),
          finalTurn("Dr. Molar takes it."),
          finalTurn("Done."),
        ], requestBodies),
      });

      const result = await loop.runPrompt({ prompt: "find me blue socks" });

      const main = textOf(requestBodies[7]);
      expect(main).toContain("find a dentist that takes my insurance");
      expect(main).toContain("value-");
      expect(main).not.toContain("M-123456");
      expect(receipts).toContainEqual(expect.objectContaining({
        type: "reading",
        site: BENEFITS,
        outcome: "found",
      }));
      expect(host.requests.filter((request) => request.scope !== undefined))
        .not.toEqual([]);
      expect(result.finalAssistantText).toBe("Done.");
    });

    it("fails, and gives back the need's count, where the session does not open at the site or the run ends in an error, and closes the run's sessions", async () => {
      const unopened = new FakeBrowserHost();
      unopened.refuseNext("session-open", {
        status: "failed",
        message: "the site cannot be reached",
      });
      const erring = new FakeBrowserHost();

      for (
        const { host, turns } of [
          { host: unopened, turns: [] },
          {
            host: erring,
            turns: [new Response("the model refused", { status: 400 })],
          },
        ]
      ) {
        const { result, receipts, browsing } = await readingRun(host, {
          turns,
        });

        expect(receipts).toContainEqual(
          expect.objectContaining({ type: "reading", outcome: "failed" }),
        );
        expect(receipts).toContainEqual(
          expect.objectContaining({
            type: "need",
            outcome: "failed",
            reason: "search-failed",
          }),
        );
        expect(browsing.sessions.taskNeeds).toBe(0);
        const [scope] = host.requests.flatMap((request) =>
          request.scope === undefined ? [] : [request.scope]
        );
        expect(host.sessionsIn(scope)).toEqual([]);
        expect(result.finalAssistantText).toBe(
          "Searching with your membership number.",
        );
      }
      expect(
        erring.requests.map((request) => request.operation.action),
      ).toEqual(["session-open", "session-close"]);
    });

    it("sends its site nothing more once the standing grant its need rests on has ended, though the person's request stands", async () => {
      const ends = new AbortController();
      const host = new FakeBrowserHost();

      const { receipts } = await readingRun(host, {
        consent: {
          standingGrants: [{ want: "want-1", text: "find me blue socks" }],
          standingGrantEnds: ends.signal,
        },
        turns: [
          (body: unknown) => {
            ends.abort();
            return toolCallTurn("call-where", "browser_sessions", {
              action: "locate",
              session: /locked-down session (site-[0-9a-f-]+)/.exec(
                textOf(body),
              )?.[1],
            });
          },
          toolCallTurn("call-give", "give_value", { found: false }),
          finalTurn("Read."),
        ],
      });

      expect(host.requests.map((request) => request.operation.action))
        .toEqual(["session-open", "session-close"]);
      expect(receipts.findLast((receipt) => receipt.type === "need"))
        .toMatchObject({ outcome: "refused", reason: "consent-ended" });
    });

    it("labels its receipt with the need's text and all the run observed, though the run is stopped before it gives a value", async () => {
      const finished = await readingRun(new FakeBrowserHost());
      const sent = {
        anyOf: [
          OWNER,
          browserTaskAtom(finished.browsing.sessions.task),
          releasedToSiteAtom(PERSON, BENEFITS),
        ],
      };
      const read = { anyOf: [OWNER, webAccountDataAtom(PERSON, BENEFITS)] };
      const stopping = new AbortController();
      const host = new FakeBrowserHost();
      const [ask, scroll, look, answer] = readingTurns(host, () => {});
      const receipts: BrowsingReceipt[] = [];

      await expect(readingRun(host, {
        signal: stopping.signal,
        receipts,
        turns: [ask, scroll, look, answer, () => {
          stopping.abort();
          return finalTurn("Stopped.");
        }],
      })).rejects.toThrow();

      for (
        const { outcome, from } of [
          { outcome: "found", from: finished.receipts },
          { outcome: "failed", from: receipts },
        ]
      ) {
        const reading = from.find((receipt) => receipt.type === "reading");
        expect(reading).toMatchObject({ outcome });
        expect(reading?.label?.confidentiality).toContainEqual(sent);
        expect(reading?.label?.confidentiality).toContainEqual(read);
      }
    });

    it("holds the need's text by reference where it holds what a page wrote, which the reading run's main agent does not read and its reader does", async () => {
      const host = new FakeBrowserHost();
      const caveat = browsingPageCaveat("https://dentists.example");

      const { requestBodies, receipts } = await readingRun(host, {
        holding: [caveat],
        before: [
          toolCallTurn("call-verdict", "answer", { value: "request 1" }),
        ],
      });

      expect(chatViewOfRequest(requestBodies[1]).tools).toEqual(["answer"]);
      expect(textOf(requestBodies[2])).not.toContain(NEED.what);
      expect(textOf(requestBodies[2])).toContain(
        "The value is a string that the value reference value-",
      );
      // The need's schema, which its stating agent wrote, goes with its text.
      expect(textOf(requestBodies[2])).not.toContain("maxLength");
      expect(textOf(requestBodies[3])).toContain("maxLength");
      expect(textOf(requestBodies[3])).toContain(NEED.what);
      expect(receipts).toContainEqual(expect.objectContaining({
        type: "reading",
        outcome: "found",
      }));
    });
  });

  describe("the person's words", () => {
    /** The label of words the person consented with, as a run keeps it. */
    const releasedTo = ({ sessions }: BrowsingAccess) =>
      normalizeClause({ anyOf: [OWNER, browserTaskAtom(sessions.task)] });

    it("are labeled theirs and released to the browsing task, so questions go to sites", async () => {
      const host = new FakeBrowserHost();
      const payloads: unknown[] = [];
      const { loop, browsing } = mainLoop(host, payloads, []);
      const web = await openSession(
        browsing,
        "read-only",
        "https://search.example/",
      );
      for (const when of ["before", "after"]) {
        payloads.push(
          toolCallTurn(`call-${when}`, "ask_agent", {
            role: "research",
            session: web,
            question: "Does the shop sell blue socks?",
            answer: { type: "boolean" },
          }),
          toolCallTurn(`answer-${when}`, "answer", { value: true }),
        );
      }
      payloads.push(finalTurn("It does."));

      const result = await loop.runPrompt({ prompt: "find me blue socks" });

      const label = result.runState.cfcModelContext?.label.confidentiality;
      expect(
        result.transcript
          .filter((message) =>
            message.role === "tool" && message.toolName === "ask_agent"
          )
          .map((message) => JSON.parse(message.content).status),
      ).toEqual(["answered", "answered"]);
      expect(label).toContainEqual(releasedTo(browsing));
      expect(label).not.toContainEqual(OWNER);
    });
  });

  it("starts no browsing agent whose ceiling does not admit what its question tells", async () => {
    const host = new FakeBrowserHost();
    const requestBodies: unknown[] = [];
    const payloads: unknown[] = [];
    const { loop, browsing } = mainLoop(host, payloads, requestBodies);
    const shop = await openSession(
      browsing,
      "locked-down",
      "https://shop.example/",
    );
    payloads.push(
      toolCallTurn("call-ask", "ask_agent", {
        role: "logged-in",
        session: shop,
        question: "Is the cart empty?",
        answer: { type: "boolean" },
      }),
      finalTurn("I could not tell."),
    );
    // An address may go back to its site, and no agent observes one.
    const { engine } = loop;
    await engine.recordCfcModelContextObservations([{
      toolCallId: "call-0",
      toolId: "finish_task",
      outputId: engine.nextToolOutputId("finish_task"),
      channels: ["output"],
      label: {
        confidentiality: [urlAddressAtom(PERSON, "https://shop.example")],
      },
    }]);

    await loop.runPrompt({ prompt: "Is my cart empty?" });

    expect(requestBodies).toHaveLength(2);
    expect(host.actionsOn(shop)).toEqual(["session-open"]);
  });

  it("tells a browsing agent that ends in words to answer, and relays no answer when it ends in words again", async () => {
    const host = new FakeBrowserHost();
    const requestBodies: unknown[] = [];
    const payloads: unknown[] = [];
    const { loop, browsing } = mainLoop(host, payloads, requestBodies);
    const web = await openSession(
      browsing,
      "read-only",
      "https://bom.example/",
    );
    payloads.push(
      toolCallTurn("call-ask", "ask_agent", {
        role: "research",
        session: web,
        question: "Is it raining in Brisbane?",
        answer: { type: "boolean" },
      }),
      finalTurn("Probably, judging by the clouds."),
      finalTurn("I think so."),
      finalTurn("Nobody could say."),
    );

    const result = await loop.runPrompt({ prompt: "Is it raining?" });

    const nudged = JSON.stringify(chatViewOfRequest(requestBodies[2]).messages);
    const asked = JSON.parse(
      result.transcript.findLast((message) =>
        message.role === "tool" && message.toolName === "ask_agent"
      )?.content ?? "{}",
    );
    expect(nudged).toContain("you have not given an accepted answer");
    expect(asked).toMatchObject({ status: "no-answer" });
    expect(JSON.stringify(asked)).not.toContain("clouds");
  });

  it("has the consent checker for an input that enters a card number answer with a nameable consent, which one it may not name does not finish", async () => {
    const requestBodies: unknown[] = [];
    const payloads: unknown[] = [finalTurn("Done.")];
    const { loop } = mainLoop(new FakeBrowserHost(), payloads, requestBodies);
    await loop.runPrompt({ prompt: "Buy me blue socks." });
    payloads.push(
      toolCallTurn("answer-1", "answer", { value: "request 1" }),
      toolCallTurn("answer-2", "answer", { value: "request 2" }),
    );
    const consent = {
      intents: [
        { authorizedBy: "intent-1", prompt: "buy me blue socks" },
        { authorizedBy: "intent-2", prompt: "pay with 4111 1111 1111 1111" },
      ],
      standingGrants: [],
    };

    const outcome = await loop.engine.accessForTestingOnly.toolContext()
      .runBrowsingAgent!({
        role: "consent-checker",
        site: "https://shop.example",
        question: "Which request covers entering the card number?",
        consent,
        nameable: ["intent-2"],
      });

    expect(outcome).toMatchObject({ status: "answered", value: "request 2" });
    expect(
      JSON.stringify(chatViewOfRequest(requestBodies[2]).messages),
    ).toContain("invalid_answer");
  });

  it("classifies a web purchase as acting when the run manages browser sessions", async () => {
    const { loop } = mainLoop(new FakeBrowserHost(), [], []);

    const classification = await loop.classifyTask("buy the cheapest oat milk");

    expect(classification).toMatchObject({ tags: ["act"], path: "rule" });
  });

  it("briefs the main agent on its sessions whatever its task", async () => {
    for (const task of ["buy the cheapest oat milk", "thanks!"]) {
      const requestBodies: unknown[] = [];
      const { loop } = mainLoop(
        new FakeBrowserHost(),
        [finalTurn("Done.")],
        requestBodies,
      );
      await loop.classifyTask(task);

      await loop.runPrompt({ prompt: task });

      expect(JSON.stringify(chatViewOfRequest(requestBodies[0]).messages))
        .toContain("you never see a page");
    }
  });

  it("goes on only from a run that browsed for the same person in the same scope, and no other run does", () => {
    const engine = (
      scope: string | undefined,
      runState?: ReturnType<CfHarnessEngine["getRunState"]>,
    ) =>
      new CfHarnessEngine({
        sandboxRuntime: sandbox,
        ...(runState !== undefined
          ? { runState }
          : { runId: "run-before", model: "gpt-5.4" }),
        ...(scope !== undefined
          ? {
            browsing: mainAccess(new FakeBrowserHost(), {
              browsingScope: scope,
            }),
          }
          : {}),
      });
    const goOn = (from: string | undefined, to: string | undefined) => () =>
      engine(to, engine(from).getRunState());

    expect(goOn("want-1", "want-1")).not.toThrow();
    expect(goOn(undefined, undefined)).not.toThrow();
    for (
      const [from, to] of [
        ["want-1", undefined],
        [undefined, "want-1"],
        ["want-1", "want-2"],
      ]
    ) {
      expect(goOn(from, to)).toThrow("goes on only from another");
    }
  });

  it("offers a run with no browser host none of the session tools", async () => {
    const requestBodies: unknown[] = [];
    const loop = new CfHarnessPromptLoop({
      apiKey: "test-key",
      engine: new CfHarnessEngine({
        sandboxRuntime: sandbox,
        runId: "run-no-host",
        model: "gpt-5.4",
        cfcEnforcementMode: "disabled",
        skillsShSearchClientFactory: noSkillSearch,
        loomCommands: NO_COMMAND_HOST,
        loomRetrieval: {
          cliPath: "/opt/loom",
          transport: { kind: "broker", queuePath: "/queue" },
        },
      }),
      allowedToolIds: [...MAIN_TOOLS, "read_file", "loom_search"],
      fetchFn: scriptedFetch([finalTurn("Done.")], requestBodies),
    });

    await loop.runPrompt({ prompt: "Hello." });

    const tools = chatViewOfRequest(requestBodies[0]).tools;
    expect(tools).toContain("web_fetch");
    expect(tools).toContain("search_skills");
    expect(tools).toContain("browser");
    expect(tools).toContain("run_command");
    expect(tools).toContain("bash");
    expect(tools).toContain("read_file");
    expect(tools).toContain("loom_search");
    for (
      const toolId of [
        "browser_sessions",
        "browser_act",
        "ask_agent",
        "browse",
        "page",
      ]
    ) {
      expect(tools).not.toContain(toolId);
    }
  });

  it("starts the calls after a question to an agent while it runs", async () => {
    const host = new FakeBrowserHost();
    const requestBodies: unknown[] = [];
    const payloads: unknown[] = [];
    const { loop, browsing } = mainLoop(host, payloads, requestBodies);
    const first = await openSession(
      browsing,
      "read-only",
      "https://one.example/",
    );
    const second = await openSession(
      browsing,
      "read-only",
      "https://two.example/",
    );
    const ask = (id: string, session: string) => ({
      id,
      type: "function",
      function: {
        name: "ask_agent",
        arguments: JSON.stringify({
          role: "research",
          session,
          question: `What does ${session} say?`,
          answer: { type: "boolean" },
        }),
      },
    });
    payloads.push(
      {
        choices: [{
          index: 0,
          message: {
            role: "assistant",
            content: "",
            tool_calls: [ask("call-1", first), ask("call-2", second)],
          },
        }],
      },
      // Both agents' first turns come before either's second.
      toolCallTurn("read-1", "browse", { action: "snapshot" }),
      toolCallTurn("read-2", "browse", { action: "snapshot" }),
      toolCallTurn("answer-1", "answer", { value: true }),
      toolCallTurn("answer-2", "answer", { value: true }),
      finalTurn("Done."),
    );

    await loop.runPrompt({ prompt: "Compare the two." });

    expect(host.actionsOn(first)).toEqual(["session-open", "snapshot"]);
    expect(host.actionsOn(second)).toEqual(["session-open", "snapshot"]);
  });

  it("answers a call to a session tool in a run with no sessions as one to no tool", async () => {
    const requestBodies: unknown[] = [];
    const loop = new CfHarnessPromptLoop({
      apiKey: "test-key",
      engine: new CfHarnessEngine({
        sandboxRuntime: sandbox,
        runId: "run-no-sessions",
        model: "gpt-5.4",
        cfcEnforcementMode: "disabled",
      }),
      allowedToolIds: MAIN_TOOLS,
      fetchFn: scriptedFetch([
        toolCallTurn("call-answer", "answer", { value: 1 }),
        toolCallTurn("call-invented", "invented_tool", {}),
        finalTurn("Done."),
      ], requestBodies),
    });

    const { transcript } = await loop.runPrompt({ prompt: "Hello." });

    const [session, invented] = transcript.flatMap((message) =>
      message.role === "tool" ? [JSON.parse(message.content)] : []
    );
    expect(session.code ?? session.reason ?? session.type)
      .toEqual(invented.code ?? invented.reason ?? invented.type);
    expect(JSON.stringify(session)).not.toContain("not allowed in this run");
  });

  describe("browsing runs a job's agent starts", () => {
    const INTENT = "intent_0123456789abcdef01234567";

    /**
     * A job's loop whose agent may start browsing runs in `host`'s sessions,
     * which keeps its runs' records under `artifactRoot` when one is given.
     */
    const jobLoop = (
      host: FakeBrowserHost,
      payloads: readonly unknown[],
      requestBodies: unknown[],
      options: {
        receipts?: BrowsingReceipt[];
        artifactRoot?: string;
        fetchFn?: typeof fetch;
        readCeiling?: CreateHarnessEngineOptions["fabricSession"];

        /** Whether the job's agent's context holds an assumed label. */
        assumed?: boolean;
      } = {},
    ) => {
      const sessions = new BrowsingSessions(host, {
        person: PERSON,
        browsingScope: "want-1",
        consent: {
          intents: [{ authorizedBy: "intent-1", prompt: "find me blue socks" }],
          standingGrants: [],
        },
        onReceipt: (receipt) => {
          options.receipts?.push(receipt);
        },
        mintNameSuffix: () => "1",
      });
      const starter = new BrowsingStarter({
        sessions,
        words: "find me blue socks",
        givenMore: false,
      });
      return {
        sessions,
        loop: new CfHarnessPromptLoop({
          apiKey: "test-key",
          engine: new CfHarnessEngine({
            sandboxRuntime: sandbox,
            runId: `run-job-${crypto.randomUUID()}`,
            model: "gpt-5.4",
            cfcEnforcementMode: "disabled",
            browsingStarter: starter,
            skillsShSearchClientFactory: noSkillSearch,
            loomCommands: NO_COMMAND_HOST,
            ...(options.artifactRoot !== undefined
              ? { artifactRoot: options.artifactRoot }
              : {}),
            ...(options.readCeiling !== undefined
              ? { fabricSession: options.readCeiling }
              : {}),
            ...(options.assumed === true
              ? { inheritedCfcModelContext: ASSUMED_CONTEXT }
              : {}),
          }),
          allowedToolIds: [...MAIN_TOOLS, "start_browsing"],
          allowedSubagentProfiles: ["default", "browser", "web_fetch"],
          fetchFn: options.fetchFn ?? scriptedFetch(payloads, requestBodies),
        }),
      };
    };

    /** What the job's agent was told by each of its `start_browsing` calls. */
    const startsIn = (
      transcript: readonly {
        role: string;
        toolName?: string;
        content: string;
      }[],
    ) =>
      transcript.flatMap((message) =>
        message.role === "tool" && message.toolName === "start_browsing"
          ? [JSON.parse(message.content)]
          : []
      );

    it("offers the job's agent `start_browsing` and its guidance, and no session tool", async () => {
      const requestBodies: unknown[] = [];
      const { loop } = jobLoop(
        new FakeBrowserHost(),
        [finalTurn("Done.")],
        requestBodies,
      );

      await loop.runPrompt({ prompt: "find me blue socks" });

      const job = chatViewOfRequest(requestBodies[0]);
      expect(job.tools).toContain("start_browsing");
      for (
        const toolId of [
          "browser_sessions",
          "browser_act",
          "ask_agent",
          "browse",
          "page",
        ]
      ) {
        expect(job.tools).not.toContain(toolId);
      }
      expect(JSON.stringify(job.messages)).toContain(
        "start_browsing starts a browsing run",
      );
      expect(JSON.stringify(job.messages)).not.toContain(
        "you never see a page",
      );
    });

    it("runs the main agent as a child with a context of its own, forwards its agents' events a loop further down, and returns its answer labeled with what it read", async () => {
      const host = new FakeBrowserHost();
      const requestBodies: unknown[] = [];
      const receipts: BrowsingReceipt[] = [];
      const { loop, sessions } = jobLoop(
        host,
        [
          toolCallTurn("call-start", "start_browsing", {
            task: "Find blue socks at shop.example.",
          }),
          toolCallTurn("call-ask", "ask_agent", {
            role: "research",
            session: "web-1",
            question: "Does the shop sell blue socks?",
            answer: { type: "boolean" },
          }),
          toolCallTurn("call-open", "browse", {
            action: "open",
            url: "https://shop.example/socks",
          }),
          toolCallTurn("call-answer", "answer", { value: true }),
          finalTurn("The shop sells **blue socks**."),
          finalTurn("They sell blue socks."),
        ],
        requestBodies,
        { receipts },
      );
      await sessions.perform(sessions.newSessionName("read-only"), {
        action: "session-open",
        kind: "read-only",
        url: "https://search.example/",
      });
      const events: { profile?: string; depth?: number; call?: string }[] = [];

      const result = await loop.runPrompt({
        prompt: "find me blue socks, in my size, which is 44",
        onTranscriptEvent: ({ subagent }) => {
          if (subagent !== undefined) {
            events.push({
              profile: subagent.profile,
              depth: subagent.depth,
              call: subagent.parentToolCallId,
            });
          }
        },
      });

      const main = chatViewOfRequest(requestBodies[1]);
      expect(main.messages[0]).toMatchObject({
        role: "system",
        content: expect.stringContaining(
          "You are the main agent of a cf-harness browsing run",
        ),
      });
      expect(JSON.stringify(main.messages)).toContain(
        "Find blue socks at shop.example.",
      );
      expect(JSON.stringify(main.messages)).not.toContain("which is 44");
      expect(main.tools).toContain("browser_sessions");
      expect(main.tools).not.toContain("start_browsing");
      expect(startsIn(result.transcript)).toEqual([expect.objectContaining({
        status: "answered",
        answer: "The shop sells **blue socks**.",
      })]);
      expect(events).toContainEqual({
        profile: "browsing-run",
        depth: undefined,
        call: "call-start",
      });
      expect(events).toContainEqual({
        profile: "research",
        depth: 2,
        call: "call-start",
      });
      expect(receipts.map((receipt) => receipt.type)).toEqual([
        "start",
        "subagent",
        "answer",
      ]);
      // The job's agent read no page, but the run's answer was derived from
      // one.
      expect(result.runState.cfcModelContext?.label.confidentiality)
        .toContainEqual(browsingPageCaveat(
          "https://shop.example",
          CFC_CONCEPT_KIND.PromptInfluence,
        ));
    });

    it("returns `no-answer` for a run whose main agent failed", async () => {
      const requestBodies: unknown[] = [];
      const payloads = [
        toolCallTurn("call-start", "start_browsing", { task: "Find socks." }),
        undefined,
        finalTurn("The run found nothing."),
      ];
      const { loop } = jobLoop(new FakeBrowserHost(), [], requestBodies, {
        fetchFn: (_input, init) => {
          requestBodies.push(JSON.parse(String(init?.body)));
          const payload = payloads[requestBodies.length - 1];
          return Promise.resolve(
            payload === undefined
              ? new Response("bad request", { status: 400 })
              : new Response(
                JSON.stringify(responsesBodyFromChatFixture(payload)),
                { status: 200 },
              ),
          );
        },
      });

      const result = await loop.runPrompt({ prompt: "find me blue socks" });

      expect(startsIn(result.transcript)).toEqual([expect.objectContaining({
        status: "no-answer",
      })]);
      expect(result.finalAssistantText).toBe("The run found nothing.");
    });

    describe("the person's messages", () => {
      it("make a message with an intent part of the task of a run started with `request: true`, after the job's prompt", async () => {
        const requestBodies: unknown[] = [];
        const { loop, sessions } = jobLoop(
          new FakeBrowserHost(),
          [
            toolCallTurn("call-start", "start_browsing", { request: true }),
            finalTurn("Found them."),
            finalTurn("Done."),
          ],
          requestBodies,
        );
        let given = false;

        await loop.runPrompt({
          prompt: "find me blue socks",
          takeMessages: () => {
            if (given) return [];
            given = true;
            return [{ content: "Only wool ones.", authorizedBy: INTENT }];
          },
        });

        const main = chatViewOfRequest(requestBodies[1]);
        expect(main.messages.at(-1)).toMatchObject({
          role: "user",
          content: "find me blue socks\n\nOnly wool ones.",
        });
        expect(sessions.consent.intents.map((intent) => intent.prompt))
          .toEqual(["find me blue socks", "Only wool ones."]);
      });

      it("leave the job's agent writing no task of its own after a message without an intent, and start a run with `request: true` once the consent checker agrees", async () => {
        for (const agrees of [true, false]) {
          const requestBodies: unknown[] = [];
          const receipts: BrowsingReceipt[] = [];
          const { loop } = jobLoop(
            new FakeBrowserHost(),
            [
              toolCallTurn("call-own", "start_browsing", {
                task: "find wool socks",
              }),
              toolCallTurn("call-request", "start_browsing", { request: true }),
              toolCallTurn("call-verdict", "answer", {
                value: agrees ? "request 1" : "none",
              }),
              ...(agrees ? [finalTurn("Found them.")] : []),
              finalTurn("Done."),
            ],
            requestBodies,
            { receipts },
          );
          let given = false;

          const result = await loop.runPrompt({
            prompt: "find me blue socks",
            takeMessages: () => {
              if (given) return [];
              given = true;
              return [{ content: "Only wool ones." }];
            },
          });

          const checker = chatViewOfRequest(requestBodies[2]);
          expect(checker.tools).toEqual(["answer"]);
          expect(JSON.stringify(checker.messages)).toContain(
            "asks to start a browsing run",
          );
          expect(startsIn(result.transcript)).toEqual([
            expect.objectContaining({ status: "error", code: "refused" }),
            agrees
              ? expect.objectContaining({
                status: "answered",
                answer: "Found them.",
              })
              : expect.objectContaining({ status: "error", code: "refused" }),
          ]);
          expect(
            receipts.flatMap((receipt) =>
              receipt.type === "start" ? [receipt.basis] : []
            ),
          ).toEqual(["none", agrees ? "assessed" : "none"]);
        }
      });

      it("give the consent checker asked about a start the assumed mark of the job's agent, and none where that agent's label is known", async () => {
        for (const assumed of [true, false]) {
          const artifactRoot = await Deno.makeTempDir({
            prefix: "cf-harness-checker-",
          });
          try {
            const { loop } = jobLoop(
              new FakeBrowserHost(),
              [
                toolCallTurn("call-request", "start_browsing", {
                  request: true,
                }),
                toolCallTurn("call-verdict", "answer", { value: "request 1" }),
                finalTurn("Found them."),
                finalTurn("Done."),
              ],
              [],
              { artifactRoot, assumed },
            );
            let given = false;

            await loop.runPrompt({
              prompt: "find me blue socks",
              takeMessages: () => {
                if (given) return [];
                given = true;
                return [{ content: "Only wool ones." }];
              },
            });

            expect(await assumedRunStartedBy(artifactRoot, "consent-checker"))
              .toBe(assumed);
          } finally {
            await Deno.remove(artifactRoot, { recursive: true });
          }
        }
      });

      it("leave the receipt of the consent checker asked about a start labeled with what the job's agent was given beyond the person's words", async () => {
        const receipts: BrowsingReceipt[] = [];
        const { loop } = jobLoop(
          new FakeBrowserHost(),
          [
            toolCallTurn("call-request", "start_browsing", { request: true }),
            toolCallTurn("call-verdict", "answer", { value: "request 1" }),
            finalTurn("Found them."),
            finalTurn("Done."),
          ],
          [],
          { receipts },
        );
        let given = false;

        await loop.runPrompt({
          prompt: "find me blue socks",
          takeMessages: () => {
            if (given) return [];
            given = true;
            return [{ content: "Only wool ones." }];
          },
        });

        const checker = receipts.find((receipt) =>
          receipt.type === "subagent" && receipt.role === "consent-checker"
        );
        // What the job's agent was given, released to the task with the
        // start, and both caveats of text someone else may have written.
        expect(checker?.label?.confidentiality).toEqual(
          expect.arrayContaining(givenMoreConfidentiality(PERSON).slice(1)),
        );
      });

      it("stop a run that is working, which the job's agent is told, and reach the job's agent at its next turn rather than the run", async () => {
        for (const sends of [true, false]) {
          const requestBodies: unknown[] = [];
          const { loop, sessions } = jobLoop(
            new FakeBrowserHost(),
            [
              toolCallTurn("call-start", "start_browsing", {
                task: "Find blue socks.",
              }),
              toolCallTurn("call-list", "browser_sessions", {
                action: "list",
              }),
              finalTurn("Shop A has them."),
              finalTurn("Done."),
            ],
            requestBodies,
          );
          // The job's first turn takes nothing, and the run's first turn
          // takes nothing; the message arrives as the run's second turn
          // begins.
          let taken = 0;

          const result = await loop.runPrompt({
            prompt: "find me blue socks",
            takeMessages: () =>
              ++taken === 3 && sends
                ? [{ content: "Only wool ones.", authorizedBy: INTENT }]
                : [],
          });

          const runRequests = requestBodies.slice(1, -1).map((body) =>
            JSON.stringify(chatViewOfRequest(body).messages)
          );
          const job = JSON.stringify(
            chatViewOfRequest(requestBodies.at(-1)).messages,
          );
          expect(startsIn(result.transcript)).toEqual([
            sends
              ? expect.objectContaining({ status: "interrupted" })
              : expect.objectContaining({
                status: "answered",
                answer: "Shop A has them.",
              }),
          ]);
          expect(runRequests.some((run) => run.includes("Only wool ones.")))
            .toBe(false);
          expect(job.includes("Only wool ones.")).toBe(sends);
          expect(sessions.consent.intents.map((intent) => intent.prompt))
            .toEqual(
              sends
                ? ["find me blue socks", "Only wool ones."]
                : ["find me blue socks"],
            );
          expect(result.finalAssistantText).toBe(
            sends ? "Shop A has them." : "Done.",
          );
        }
      });
    });

    it("leaves the person's messages with the driver while a run started on the job's last turn works, which no turn of the job's agent is left to read", async () => {
      const { loop } = jobLoop(
        new FakeBrowserHost(),
        [
          toolCallTurn("call-start", "start_browsing", {
            task: "Find blue socks.",
          }),
          toolCallTurn("call-list", "browser_sessions", { action: "list" }),
          finalTurn("Shop A has them."),
        ],
        [],
      );
      const pending = [{ content: "Only wool ones.", authorizedBy: INTENT }];
      let asked = 0;

      await expect(loop.runPrompt({
        prompt: "find me blue socks",
        maxModelTurns: 1,
        takeMessages: () => ++asked === 1 ? [] : pending.splice(0),
      })).rejects.toThrow("max model turns");

      expect(asked).toBe(1);
      expect(pending).toHaveLength(1);
    });

    it("denies the job's agent a run's answer whose label its read ceiling does not admit, and gives it one whose label it admits", async () => {
      const answerUnder = async (reader: string) => {
        const { loop } = jobLoop(
          new FakeBrowserHost(),
          [
            toolCallTurn("call-start", "start_browsing", {
              task: "Find blue socks.",
            }),
            finalTurn("Shop A has them."),
            finalTurn("Done."),
          ],
          [],
          {
            readCeiling: {
              apiUrl: "https://toolshed.example/",
              identityKeyPath: "/keys/agent.pkcs8",
              space: "my-space",
              cfcReadMaxConfidentiality: [
                { type: CFC_ATOM_TYPE.User, subject: reader },
              ],
            },
          },
        );
        const result = await loop.runPrompt({ prompt: "find me blue socks" });
        return startsIn(result.transcript)[0];
      };

      const denied = await answerUnder("did:key:zSomeoneElse");
      const admitted = await answerUnder(PERSON);

      expect(denied).toMatchObject({
        type: "cf-harness.observation-denied",
        reason: "not-observable",
      });
      expect(JSON.stringify(denied)).not.toContain("Shop A");
      expect(admitted).toMatchObject({
        status: "answered",
        answer: "Shop A has them.",
      });
    });

    it("goes on from the run it started last when asked to, and from none before it has started one or once that run's record is gone", async () => {
      const artifactRoot = await Deno.makeTempDir({
        prefix: "cf-harness-start-browsing-",
      });
      try {
        const requestBodies: unknown[] = [];
        const payloads: unknown[] = [
          toolCallTurn("call-none", "start_browsing", {
            task: "Find blue socks.",
            continues: true,
          }),
          toolCallTurn("call-first", "start_browsing", {
            task: "Find blue socks.",
          }),
          finalTurn("Shop A has them."),
          toolCallTurn("call-next", "start_browsing", {
            task: "Are they in stock?",
            continues: true,
          }),
          finalTurn("Yes, twelve pairs."),
          finalTurn("Shop A has twelve pairs."),
        ];
        const { loop } = jobLoop(
          new FakeBrowserHost(),
          payloads,
          requestBodies,
          {
            artifactRoot,
          },
        );

        const result = await loop.runPrompt({ prompt: "find me blue socks" });

        const next = JSON.stringify(
          chatViewOfRequest(requestBodies[4]).messages,
        );
        expect(next).toContain("Find blue socks.");
        expect(next).toContain("Shop A has them.");
        expect(next).toContain("Are they in stock?");
        expect(startsIn(result.transcript).map((start) => start.status))
          .toEqual(["error", "answered", "answered"]);
        const root = result.runState.browsingRun ?? "no run";
        await Deno.remove(root, { recursive: true });
        payloads.push(
          toolCallTurn("call-gone", "start_browsing", {
            task: "Any red ones?",
            continues: true,
          }),
          finalTurn("I cannot go on from that run."),
        );

        const after = await loop.runPrompt({ prompt: "and red ones?" });

        expect(startsIn(after.transcript).at(-1)).toMatchObject({
          status: "error",
          code: "invalid_input",
        });
      } finally {
        await Deno.remove(artifactRoot, { recursive: true });
      }
    });

    it("gives a browsing run the assumed mark of the job's agent that starts it, and none where that agent's label is known", async () => {
      const artifactRoot = await Deno.makeTempDir({
        prefix: "cf-harness-start-browsing-",
      });
      try {
        const runFor = async (assumed: boolean) => {
          const { loop } = jobLoop(
            new FakeBrowserHost(),
            [
              toolCallTurn("call-first", "start_browsing", {
                task: "Find blue socks.",
              }),
              finalTurn("Shop A has them."),
              finalTurn("Shop A has them."),
            ],
            [],
            { artifactRoot, assumed },
          );
          const result = await loop.runPrompt({ prompt: "find me blue socks" });
          expect(startsIn(result.transcript).at(-1)).toMatchObject({
            status: "answered",
          });
          const record = await readHarnessRunArtifacts(
            result.runState.browsingRun ?? "no run",
          );
          const state = JSON.parse(
            await Deno.readTextFile(record.runStatePath),
          );
          return harnessCfcModelContextLabelAssumed(state.cfcModelContext);
        };

        expect(await runFor(true)).toBe(true);
        expect(await runFor(false)).toBe(false);
      } finally {
        await Deno.remove(artifactRoot, { recursive: true });
      }
    });

    it("marks the job's run assumed once it goes on from a run whose label was assumed, and not before", async () => {
      const artifactRoot = await Deno.makeTempDir({
        prefix: "cf-harness-start-browsing-",
      });
      try {
        const { loop } = jobLoop(
          new FakeBrowserHost(),
          [
            toolCallTurn("call-first", "start_browsing", {
              task: "Find blue socks.",
            }),
            finalTurn("Shop A has them."),
            finalTurn("Shop A has them."),
            toolCallTurn("call-next", "start_browsing", {
              task: "Are they in stock?",
              continues: true,
            }),
            finalTurn("Yes, twelve pairs."),
            finalTurn("Shop A has twelve pairs."),
          ],
          [],
          { artifactRoot },
        );

        const first = await loop.runPrompt({ prompt: "find me blue socks" });
        expect(
          harnessCfcModelContextLabelAssumed(first.runState.cfcModelContext),
        ).toBe(false);
        const record = await readHarnessRunArtifacts(
          first.runState.browsingRun ?? "no run",
        );
        const state = JSON.parse(await Deno.readTextFile(record.runStatePath));
        state.cfcModelContext.observations.push({
          at: "2026-12-17T00:00:00Z",
          toolCallId: "call-inspect",
          toolId: "weaver_action",
          outputId: "weaver_action-1",
          channels: ["output"],
          policy: "observed",
          label: { confidentiality: [] },
          labelAssumed: true,
        });
        await Deno.writeTextFile(record.runStatePath, JSON.stringify(state));

        const next = await loop.runPrompt({ prompt: "are they in stock?" });

        expect(startsIn(next.transcript).at(-1)).toMatchObject({
          status: "answered",
        });
        expect(
          harnessCfcModelContextLabelAssumed(next.runState.cfcModelContext),
        ).toBe(true);
      } finally {
        await Deno.remove(artifactRoot, { recursive: true });
      }
    });
  });

  it("gives a run at most one of a browser host, browser sessions, and the means to start browsing runs", () => {
    const host = new FakeBrowserHost();
    const browsing = mainAccess(host);
    const browsingStarter = new BrowsingStarter({
      sessions: browsing.sessions,
      words: "find me blue socks",
      givenMore: false,
    });
    const engineWith = (
      options: Pick<
        CreateHarnessEngineOptions,
        "browserHost" | "browsing" | "browsingStarter"
      >,
    ) =>
    () =>
      new CfHarnessEngine({
        sandboxRuntime: sandbox,
        runId: "run-both",
        model: "gpt-5.4",
        ...options,
      });

    for (
      const options of [
        { browserHost: host, browsing },
        { browserHost: host, browsingStarter },
        { browsing, browsingStarter },
      ]
    ) {
      expect(engineWith(options)).toThrow("never two of them");
    }
    for (
      const options of [
        { browserHost: host },
        { browsing },
        { browsingStarter },
      ]
    ) {
      expect(engineWith(options)).not.toThrow();
    }
  });
});
