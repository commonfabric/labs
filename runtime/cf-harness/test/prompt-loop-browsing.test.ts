import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import { CFC_ATOM_TYPE, CFC_CONCEPT_KIND } from "@commonfabric/api/cfc";
import { normalizeClause } from "@commonfabric/runner/cfc";

import {
  type BrowsingAccess,
  mainBrowsingAccess,
  type MainBrowsingInputs,
} from "../src/browsing/access.ts";
import {
  browserTaskAtom,
  urlAddressAtom,
  webAccountDataConfidentiality,
} from "../src/cfc-browsing.ts";
import type { BrowserHostSessionKind } from "../src/contracts/browser-host.ts";
import type { BrowsingReceipt } from "../src/contracts/browsing-receipt.ts";
import { CfHarnessEngine } from "../src/engine.ts";
import { CfHarnessPromptLoop } from "../src/prompt-loop.ts";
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
    const result = await loop.runPrompt({
      prompt: "Go to the next page.",
      onTranscriptEvent: ({ message, subagent }) => {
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
    expect(receipts[0]).toMatchObject({ type: "subagent", role: "reader" });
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
    expect(browsing.sessions.releasedToTask).toBe(1);
  });

  describe("the person's words", () => {
    const INTENT = "intent_0123456789abcdef01234567";
    const FOLLOW_UP = "Yes, go and look for blue socks.";

    /** The label of words the person consented with, as a run keeps it. */
    const releasedTo = ({ sessions }: BrowsingAccess) =>
      normalizeClause({ anyOf: [OWNER, browserTaskAtom(sessions.task)] });

    it("are labeled theirs and released to the browsing task, so questions go to sites, and a message's intent joins the consent", async () => {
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

      const result = await loop.runPrompt({
        prompt: "find me blue socks",
        takeMessages: (turn) =>
          turn === 2 ? [{ content: FOLLOW_UP, authorizedBy: INTENT }] : [],
      });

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
      expect(browsing.sessions.consent.intents).toEqual([
        { authorizedBy: "intent-1", prompt: "find me blue socks" },
        { authorizedBy: INTENT, prompt: FOLLOW_UP },
      ]);
    });

    it("hold a payment card number in a message as a reference, so the model never reads it", async () => {
      const host = new FakeBrowserHost();
      const requestBodies: unknown[] = [];
      const { loop, browsing } = mainLoop(
        host,
        [finalTurn("Noted."), finalTurn("Done.")],
        requestBodies,
      );
      let given = false;

      const result = await loop.runPrompt({
        prompt: "find me blue socks",
        takeMessages: () => {
          if (given) return [];
          given = true;
          return [{
            content: "Pay with 4111 1111 1111 1111.",
            authorizedBy: INTENT,
          }];
        },
      });

      const words = browsing.sessions.consent.intents[1].prompt;
      const token = words.match(/card-[0-9a-f-]+/)?.[0] ?? "no token";
      expect(words).toBe(
        `Pay with [the payment card number the person wrote, ending 1111: ${token}].`,
      );
      expect(result.transcript).toContainEqual({
        role: "user",
        content: words,
      });
      expect(browsing.sessions.cardRef(token)).toMatchObject({
        digits: "4111111111111111",
      });
      expect(JSON.stringify(requestBodies)).toContain(token);
      expect(JSON.stringify(requestBodies)).not.toContain("4111");
      expect(JSON.stringify(result.transcript)).not.toContain("4111");
    });

    it("fail the run when a message is given to it without an intent", async () => {
      const { loop } = mainLoop(
        new FakeBrowserHost(),
        [finalTurn("Hello.")],
        [],
      );

      await expect(loop.runPrompt({
        prompt: "find me blue socks",
        takeMessages: (turn) => turn === 1 ? [{ content: FOLLOW_UP }] : [],
      })).rejects.toThrow("only messages the person consented with");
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

  it("gives no run both a browser host and browser sessions", () => {
    const host = new FakeBrowserHost();

    expect(() =>
      new CfHarnessEngine({
        sandboxRuntime: sandbox,
        runId: "run-both",
        model: "gpt-5.4",
        browserHost: host,
        browsing: mainAccess(host),
      })
    ).toThrow("never both");
  });
});
