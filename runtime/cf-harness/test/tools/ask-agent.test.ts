import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import { type CfcConfClause, normalizeClause } from "@commonfabric/runner/cfc";

import {
  type BrowsingAccess,
  BrowsingAnswerSlot,
} from "../../src/browsing/access.ts";
import {
  type BrowsingAgentSpec,
  consentChoicesOf,
  type RunBrowsingAgent,
} from "../../src/browsing/agents.ts";
import { ReadingSlot } from "../../src/browsing/reading.ts";
import { MemoryScopeRecord } from "../../src/browsing/scope-record.ts";
import {
  BrowsingSessions,
  type BrowsingSessionsOptions,
} from "../../src/browsing/sessions.ts";
import {
  browsingPageCaveat,
  releasedToSiteAtom,
  webAccountDataConfidentiality,
} from "../../src/cfc-browsing.ts";
import { CfHarnessEngine } from "../../src/engine.ts";
import type { SandboxRuntime } from "../../src/sandbox/types.ts";
import { FakeBrowserHost } from "../browsing/fake-browser-host.ts";

const PERSON = "did:key:zPerson";
const SHOP = "https://shop.example";

/** Sandbox fixture which never starts a process. */
const sandbox: SandboxRuntime = {
  describe: () => ({
    kind: "runsc-cfc",
    defaultWorkingDirectory: "/workspace",
    cfc: { runtimeRequested: true, workspaceMountPath: "/workspace" },
  }),
  defaultWorkingDirectory: () => "/workspace",
  resolvePath: (path) => path,
  isPathWithinWorkspace: () => true,
  isPathWithinAllowedRoots: () => true,
  run: () => Promise.resolve({ stdout: "", stderr: "", exitCode: 0 }),
  runShell: () => Promise.resolve({ stdout: "", stderr: "", exitCode: 0 }),
};

describe("ask-agent", () => {
  let artifactRoot: string;
  let host: FakeBrowserHost;
  let sessions: BrowsingSessions;
  let counter: number;

  /** What the agents were started on, in order. */
  let asked: BrowsingAgentSpec[];

  const scope = (options: Partial<BrowsingSessionsOptions> = {}) =>
    new BrowsingSessions(host, {
      person: PERSON,
      consent: {
        intents: [{ authorizedBy: "intent-1", prompt: "buy socks" }],
        standingGrants: [],
      },
      mintNameSuffix: () => `${++counter}`,
      ...options,
    });

  /** A runner whose judges pass every action and whose agents answer 7. */
  const passing: RunBrowsingAgent = (spec) => {
    asked.push(spec);
    return Promise.resolve({
      id: "run-child",
      status: "answered",
      value: spec.role === "checker"
        ? spec.checker === "goal"
        : spec.role === "consent-checker"
        ? consentChoicesOf(spec.consent)[0].name
        : 7,
      confidentiality: [],
    });
  };

  beforeEach(async () => {
    artifactRoot = await Deno.makeTempDir({ prefix: "cf-harness-ask-agent-" });
    host = new FakeBrowserHost();
    counter = 0;
    asked = [];
    sessions = scope();
  });

  afterEach(async () => {
    await Deno.remove(artifactRoot, { recursive: true });
  });

  const engineFor = (
    browsing: BrowsingAccess,
    options: { holding?: CfcConfClause[]; runner?: RunBrowsingAgent } = {},
  ) => {
    const engine = new CfHarnessEngine({
      ...(options.holding !== undefined
        ? {
          inheritedCfcModelContext: {
            type: "cf-harness.cfc-model-context",
            version: 1,
            updatedAt: "2026-11-19T00:00:00.000Z",
            label: { confidentiality: options.holding },
            observations: [],
          },
        }
        : {}),
      model: "gpt-6.1-sol",
      sandboxRuntime: sandbox,
      runId: `ask-agent-${crypto.randomUUID()}`,
      workspaceHostPath: "/tmp/cf-harness-workspace",
      artifactRoot,
      browsing,
      cfcEnforcementMode: "observe",
    });
    if (options.runner !== undefined) {
      engine.setBrowsingAgentRunner(options.runner);
    }
    return engine;
  };

  const open = async (
    kind: "read-only" | "locked-down",
    url: string,
  ): Promise<string> => {
    const name = sessions.newSessionName(kind);
    await sessions.perform(name, { action: "session-open", kind, url });
    return name;
  };

  const main = (): BrowsingAccess => ({ role: "main", sessions });

  const ask = async (
    input: Record<string, unknown>,
    options: { holding?: CfcConfClause[] } = {},
  ) =>
    (await engineFor(main(), { ...options, runner: passing })
      .invokeBuiltinTool("ask_agent", input)).output;

  /** A question to a logged-in agent on `session`. */
  const question = (session: string) => ({
    role: "logged-in",
    session,
    question: "Is the cart empty?",
    answer: { type: "boolean" },
  });

  it("returns not_allowed to any agent but the main one, and to a run that cannot start agents", async () => {
    const shop = await open("locked-down", `${SHOP}/`);
    const subagent = (await engineFor({
      role: "logged-in",
      sessions,
      session: shop,
      answer: new BrowsingAnswerSlot({ type: "boolean" }),
    }, { runner: passing }).invokeBuiltinTool("ask_agent", question(shop)))
      .output;
    const noRunner = (await engineFor(main()).invokeBuiltinTool(
      "ask_agent",
      question(shop),
    )).output;
    const asMain = await ask(question(shop));

    expect(subagent).toMatchObject({
      status: "error",
      code: "not_allowed",
      message: "ask_agent belongs to the main agent",
    });
    expect(noRunner).toMatchObject({
      status: "error",
      code: "not_allowed",
      message: "this run cannot start agents",
    });
    expect(asMain).toMatchObject({ status: "answered", value: 7 });
    expect(asked).toHaveLength(1);
  });

  it("returns invalid_input for a blank question, a session that is not open, values that are not references, and an unknown role", async () => {
    const shop = await open("locked-down", `${SHOP}/`);
    const { session: _session, ...noSession } = question(shop);

    const outputs = [
      await ask({ ...question(shop), question: "  " }),
      await ask(noSession),
      await ask({ ...question(shop), session: "locked-down-99" }),
      await ask({ ...question(shop), values: "token" }),
      await ask({ ...question(shop), values: [5] }),
      await ask({ ...question(shop), role: "checker" }),
    ];

    expect(outputs.map((output) => output.status === "error" && output.code))
      .toEqual(Array(outputs.length).fill("invalid_input"));
    expect(outputs.map((output) => output.status === "error" && output.message))
      .toEqual([
        "ask_agent asks a question",
        "ask_agent names an open session",
        "ask_agent names an open session",
        "values is a list of value references",
        "values is a list of value references",
        "role is research or logged-in",
      ]);
    expect(asked).toEqual([]);
    expect(await ask({ ...question(shop), values: [] })).toMatchObject({
      status: "answered",
    });
  });

  it("returns not_allowed for a payment card number the person wrote, which no agent reads, and asks no agent", async () => {
    const shop = await open("locked-down", `${SHOP}/`);
    const words = sessions.referenceCards(
      "pay with 4111 1111 1111 1111",
      true,
    );
    const token = words.match(/card-[0-9a-f-]+/)?.[0] ?? "no token";

    expect(await ask({ ...question(shop), values: [token] })).toMatchObject({
      status: "error",
      code: "not_allowed",
    });
    expect(asked).toEqual([]);
  });

  it("returns above_ceiling, labeled inert, for a session whose label the main agent's ceiling does not admit", async () => {
    const scopeRecord = new MemoryScopeRecord();
    sessions = scope({ scopeRecord });
    const above = await open("locked-down", `${SHOP}/`);
    const someoneElse = webAccountDataConfidentiality(
      "did:key:zSomeoneElse",
      SHOP,
    );
    scopeRecord.join(above, [someoneElse]);
    const admitted = await open("locked-down", `${SHOP}/`);

    const refused = await ask(question(above));
    const answered = await ask(question(admitted));

    expect(refused).toMatchObject({
      status: "error",
      code: "above_ceiling",
      cfc: {
        observedLabel: {
          confidentiality: expect.arrayContaining([
            normalizeClause(someoneElse),
          ]),
        },
      },
    });
    expect(answered).toMatchObject({ status: "answered" });
    expect(asked).toMatchObject([{ session: admitted }]);
  });

  describe("while the person is asked to act in a session", () => {
    let shop: string;
    let person: { answer: () => void };
    let handOff: Promise<unknown>;

    /** What the main agent holds: the person's account data on the shop. */
    const holding = [webAccountDataConfidentiality(PERSON, SHOP)];

    beforeEach(async () => {
      host = new FakeBrowserHost({ touched: false });
      sessions = scope();
      shop = await open("locked-down", `${SHOP}/`);
      await sessions.perform(shop, { action: "get", kind: "url" });
      const waiting = host.keepPersonWaiting();
      person = waiting;
      handOff = engineFor(main(), { runner: passing }).invokeBuiltinTool(
        "browser_sessions",
        {
          action: "hand-off",
          session: shop,
          reason: "choice",
          purpose: "pay for the socks",
        },
      );
      await waiting.asked;
      asked = [];
    });

    /**
     * Asks a logged-in agent about the shop, and settles once ask_agent has
     * begun to read the run's sessions, which it does without yielding up to
     * what decides the question unless it waits.
     */
    const askAboutShop = async () => {
      const reading = Promise.withResolvers<void>();
      let built = false;
      const access: BrowsingAccess = {
        role: "main",
        get sessions() {
          if (built) {
            reading.resolve();
          }
          return sessions;
        },
      };
      const engine = engineFor(access, { holding, runner: passing });
      // The engine reads the sessions as it is built, and ask_agent next.
      built = true;
      const asking = engine.invokeBuiltinTool("ask_agent", question(shop));
      await reading.promise;
      return { asking };
    };

    it("returns not_allowed when the page the person leaves has not loaded over verified TLS", async () => {
      const { asking } = await askAboutShop();
      host.setTls(shop, false);
      person.answer();

      await handOff;
      expect((await asking).output).toMatchObject({
        status: "error",
        code: "not_allowed",
      });
      expect(asked).toEqual([]);
    });

    it("asks the agent when the page the person leaves still loaded over verified TLS", async () => {
      const { asking } = await askAboutShop();
      person.answer();

      await handOff;
      expect((await asking).output).toMatchObject({
        status: "answered",
        value: 7,
      });
      expect(asked).toMatchObject([{ role: "logged-in", session: shop }]);
    });

    it("answers at once a question about another session", async () => {
      const bank = await open("locked-down", "https://bank.example/");

      const output = await ask(question(bank));

      expect(output).toMatchObject({ status: "answered" });
      expect(asked).toMatchObject([{ session: bank }]);
      expect(host.actionsOn(shop).at(-1)).toBe("handoff");
      person.answer();
      await handOff;
    });
  });

  describe("in a reading run", () => {
    const OWNER = { type: CFC_ATOM_TYPE.User, subject: PERSON };

    /** The need's text, released to the shop's site. */
    const NEED_TEXT: CfcConfClause[] = [
      { anyOf: [OWNER, releasedToSiteAtom(PERSON, SHOP)] },
      browsingPageCaveat("https://elsewhere.example"),
    ];

    /** A reading run's main agent at the shop, which holds the need's text. */
    const reading = (what?: string): {
      browsing: BrowsingAccess;
      slot: ReadingSlot;
    } => {
      const slot = new ReadingSlot(SHOP, NEED_TEXT, what);
      return { browsing: { role: "main", sessions, reading: slot }, slot };
    };

    it("starts a reader that may scroll, since the only released value it holds is the need's text, and keeps its answer for give_value", async () => {
      const shop = await open("locked-down", `${SHOP}/`);
      const { browsing, slot } = reading();

      const { output } = await engineFor(browsing, {
        holding: NEED_TEXT,
        runner: passing,
      }).invokeBuiltinTool("ask_agent", question(shop));

      expect(asked).toMatchObject([{ role: "reader", scrolls: true }]);
      expect(output).toMatchObject({ status: "answered", value: 7 });
      expect(slot.answer(output.outputId)).toEqual({
        value: 7,
        confidentiality: [],
        subagent: "run-child",
      });
    });

    it("starts a reader that does not scroll outside a reading run, and keeps no answer", async () => {
      const shop = await open("locked-down", `${SHOP}/`);

      await engineFor(main(), { holding: NEED_TEXT, runner: passing })
        .invokeBuiltinTool("ask_agent", question(shop));

      expect(asked).toHaveLength(1);
      expect(asked[0]).toMatchObject({ role: "reader" });
      expect(asked[0]).not.toHaveProperty("scrolls");
    });

    it("hands a logged-in agent the need's text in place of its reference, and refuses any other value", async () => {
      const shop = await open("locked-down", `${SHOP}/`);
      const what = sessions.mintRef({
        kind: "value",
        value: "the membership number",
        content: JSON.stringify("the membership number"),
        description: "what the need asks for",
        confidentiality: NEED_TEXT,
        release: { site: SHOP, by: "stated-need", intentId: "intent-1" },
      });
      const other = sessions.mintRef({
        kind: "value",
        value: "M-1",
        content: JSON.stringify("M-1"),
        description: "a hit",
        confidentiality: NEED_TEXT,
        release: { site: SHOP, by: "called-for", intentId: "intent-1" },
      });
      const { browsing } = reading(what);
      const engine = engineFor(browsing, { runner: passing });

      const refused = await engine.invokeBuiltinTool("ask_agent", {
        ...question(shop),
        values: [other],
      });
      const handed = await engine.invokeBuiltinTool("ask_agent", {
        ...question(shop),
        question: `Find ${what} on the page.`,
        values: [what],
      });

      expect(refused.output).toMatchObject({
        status: "error",
        code: "not_allowed",
      });
      expect(handed.output).toMatchObject({ status: "answered" });
      expect(asked).toHaveLength(1);
      expect(asked[0]).toMatchObject({
        role: "reader",
        scrolls: true,
        shown: NEED_TEXT,
      });
      expect(asked[0].question).toContain(
        `${what}: "the membership number"`,
      );
    });

    it("asks no research agent", async () => {
      const web = await open("read-only", "https://search.example/");
      const { browsing } = reading();

      const { output } = await engineFor(browsing, { runner: passing })
        .invokeBuiltinTool("ask_agent", {
          role: "research",
          session: web,
          question: "Where is the shop?",
          answer: { type: "boolean" },
        });

      expect(output).toMatchObject({ status: "error", code: "not_allowed" });
      expect(asked).toEqual([]);
    });

    it("refuses a research agent without waiting for the person to answer what they are asked in the session", async () => {
      const shop = await open("locked-down", `${SHOP}/`);
      const person = host.keepPersonWaiting();
      const handOff = sessions.perform(shop, {
        action: "handoff",
        reason: "choice",
      });
      await person.asked;
      const settled: string[] = [];
      const asking = engineFor(reading().browsing, { runner: passing })
        .invokeBuiltinTool("ask_agent", {
          role: "research",
          session: shop,
          question: "Where is the shop?",
          answer: { type: "boolean" },
        }).then(({ output }) => {
          settled.push("refused");
          person.answer();
          return output;
        });
      const answered = handOff.then(() => settled.push("answered"));

      expect(await asking).toMatchObject({
        status: "error",
        code: "not_allowed",
      });
      await answered;
      expect(settled).toEqual(["refused", "answered"]);
    });
  });
});
