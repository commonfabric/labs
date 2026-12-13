import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { CFC_ATOM_TYPE, CFC_CONCEPT_KIND } from "@commonfabric/api/cfc";
import type { CfcConfClause } from "@commonfabric/runner/cfc";

import {
  consentChoicesOf,
  type RunBrowsingAgent,
} from "../../src/browsing/agents.ts";
import { RELEASE_DECIDED } from "../../src/browsing/declassifiers.ts";
import {
  CARD_NUMBER_REMOVED,
  digestOfValue,
  MAX_TASK_RELEASES,
  NEED_CONSENTED,
  NEED_RELEASED,
  type NeedBasis,
  needConsented,
  needReleased,
} from "../../src/browsing/needs.ts";
import type {
  ReadingRunOutcome,
  ReadingRunSpec,
} from "../../src/browsing/reading.ts";
import { MemoryScopeRecord } from "../../src/browsing/scope-record.ts";
import { BrowsingSessions } from "../../src/browsing/sessions.ts";
import {
  type BrowsingRunOutcome,
  type BrowsingRunRecord,
  type BrowsingRunSpec,
  BrowsingStarter,
  MAX_TASK_TEXT_LENGTH,
  START_NEED,
} from "../../src/browsing/starter.ts";
import {
  browserTaskAtom,
  browsingPageCaveat,
  browsingPromptConfidentiality,
  type BrowsingTask,
  releasedToSiteAtom,
  webAccountDataAtom,
  webAccountDataConfidentiality,
} from "../../src/cfc-browsing.ts";
import type {
  BrowsingReceipt,
  BrowsingStartReceipt,
} from "../../src/contracts/browsing-receipt.ts";
import { CfHarnessEngine } from "../../src/engine.ts";
import type { SandboxRuntime } from "../../src/sandbox/types.ts";
import type { StartBrowsingToolInput } from "../../src/tools/start-browsing.ts";
import { FakeBrowserHost } from "../browsing/fake-browser-host.ts";

const PERSON = "did:key:zPerson";
const WORDS_TEXT = "find a dentist near my office";
const CLINIC = "https://clinic.example";
const TASK = { person: PERSON, browsingScope: "want-1" };

/** The evidence that a start's task text, `text`, was released to the task. */
const startReleased = (
  task: BrowsingTask,
  intentId: string,
  basis: NeedBasis,
  text: string,
) => needReleased(START_NEED, task, intentId, basis, digestOfValue(text))[0];

/** The owner clause CFS puts on the person's data. */
const OWNER = { type: CFC_ATOM_TYPE.User, subject: PERSON };
const OTHER = { type: CFC_ATOM_TYPE.User, subject: "did:key:zSomeoneElse" };

/** The label of the person's words, released to the task. */
const WORDS = browsingPromptConfidentiality(TASK);

/** The person's own data, released to the task. */
const OWNER_RELEASED = { anyOf: [OWNER, browserTaskAtom(TASK)] };

/** What reading a message someone else wrote leaves in an agent's context. */
const MAIL_RISK = browsingPageCaveat(
  "https://mail.example",
  CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened,
);
const MAIL_INFLUENCE = browsingPageCaveat(
  "https://mail.example",
  CFC_CONCEPT_KIND.PromptInfluence,
);

/** A need for the place the person works, at the level of its postal code. */
const POSTAL_CODE = {
  what: "the place where the person works",
  level: "postal code",
  schema: { type: "string", maxLength: 5 },
  why: "to search for dentists nearby",
  to: "task",
};

/** A need for the person's name, for the clinic's booking form. */
const NAME_FOR_CLINIC = {
  what: "the person's name",
  level: "exact",
  schema: { type: "string", maxLength: 40 },
  why: "to book the appointment",
  to: { site: CLINIC },
};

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

/** A runner whose judges pass every action and whose agents answer 7. */
const passing: RunBrowsingAgent = (spec) =>
  Promise.resolve({
    id: "run-child",
    status: "answered",
    value: spec.role === "checker"
      ? spec.checker === "goal"
      : spec.role === "consent-checker"
      ? "request 1"
      : 7,
    confidentiality: [],
  });

describe("start-browsing", () => {
  let artifactRoot: string;
  let host: FakeBrowserHost;
  let sessions: BrowsingSessions;
  let receipts: BrowsingReceipt[];

  /** Each run the tool started, as its main agent was to be given it. */
  let started: BrowsingRunSpec[];

  /** Each reading run the tool started, for a need read at a site. */
  let read: ReadingRunSpec[];

  /**
   * Each question the consent checker was asked, with what it was told and
   * the site whose ceiling it had.
   */
  let judged: {
    question: string;
    told: readonly CfcConfClause[];
    site: string | null;
  }[];

  beforeEach(async () => {
    artifactRoot = await Deno.makeTempDir({ prefix: "cf-harness-start-" });
    host = new FakeBrowserHost();
    receipts = [];
    started = [];
    read = [];
    judged = [];
    sessions = new BrowsingSessions(host, {
      person: PERSON,
      browsingScope: "want-1",
      consent: {
        intents: [{ authorizedBy: "intent-1", prompt: WORDS_TEXT }],
        standingGrants: [],
      },
      onReceipt: (receipt) => {
        receipts.push(receipt);
      },
      readingScopes: true,
    });
  });

  afterEach(async () => {
    await Deno.remove(artifactRoot, { recursive: true });
  });

  /**
   * A job's engine whose agent may start browsing runs, holding `holding`,
   * whose consent checker is the run `assessor` and names the consent
   * `naming`, `request 1` unless it says otherwise (no verdict without an
   * assessor), whose latest run is `earlier`, and whose runs end as `outcome`
   * says.
   */
  const jobEngine = (options: {
    holding?: CfcConfClause[];
    givenMore?: boolean;
    assessor?: string;
    naming?: string;
    whileJudged?: () => void;
    earlier?: BrowsingRunRecord;
    outcome?: (spec: BrowsingRunSpec) => Promise<BrowsingRunOutcome>;

    /** What a reading run gives a need read at a site. */
    reading?: (spec: ReadingRunSpec) => ReadingRunOutcome;
  } = {}) => {
    const starter = new BrowsingStarter({
      sessions,
      words: WORDS_TEXT,
      givenMore: options.givenMore ?? false,
    });
    const engine = new CfHarnessEngine({
      ...(options.holding !== undefined
        ? {
          inheritedCfcModelContext: {
            type: "cf-harness.cfc-model-context",
            version: 1,
            updatedAt: "2026-12-10T00:00:00.000Z",
            label: { confidentiality: options.holding },
            observations: [],
          },
        }
        : {}),
      model: "gpt-6.1-sol",
      sandboxRuntime: sandbox,
      runId: `job-${crypto.randomUUID()}`,
      workspaceHostPath: "/tmp/cf-harness-workspace",
      artifactRoot,
      browsingStarter: starter,
      cfcEnforcementMode: "observe",
    });
    engine.setBrowsingStartRunner({
      continuation: () => Promise.resolve(options.earlier),
      judge: (consent, question, told, site) => {
        judged.push({ question, told, site });
        options.whileJudged?.();
        const named = consentChoicesOf(consent).find(({ name }) =>
          name === (options.naming ?? "request 1")
        );
        return Promise.resolve(
          options.assessor === undefined || named === undefined
            ? undefined
            : { assessor: options.assessor, consent: named },
        );
      },
      read: (spec) => {
        read.push(spec);
        return Promise.resolve(
          options.reading?.(spec) ??
            { id: "run-reading", status: "none", observed: [] },
        );
      },
      runMain: (spec) => {
        started.push(spec);
        return options.outcome?.(spec) ?? Promise.resolve({
          status: "answered",
          answer: "Dr. Molar, 2 Main St.",
          confidentiality: [OWNER_RELEASED, MAIL_INFLUENCE],
        });
      },
    });
    return { engine, starter };
  };

  const start = async (
    engine: CfHarnessEngine,
    input: StartBrowsingToolInput,
  ) => (await engine.invokeBuiltinTool("start_browsing", input)).output;

  const startReceipts = () =>
    receipts.filter((receipt): receipt is BrowsingStartReceipt =>
      receipt.type === "start"
    );

  it("returns `not_allowed` in a job that cannot start browsing runs", async () => {
    const engine = new CfHarnessEngine({
      model: "gpt-6.1-sol",
      sandboxRuntime: sandbox,
      runId: "job-without-consent",
      cfcEnforcementMode: "observe",
    });

    expect(await start(engine, { task: "find a dentist" })).toMatchObject({
      status: "error",
      code: "not_allowed",
    });
  });

  describe("the call's input", () => {
    // None of these starts or records a run.

    for (
      const [name, input, message] of [
        [
          "neither a task nor a request",
          {},
          "give either a task or request: true",
        ],
        [
          "both a task and a request",
          { task: "find a dentist", request: true },
          "give either a task or request: true",
        ],
        ["a task that is not words", { task: 4 }, "a task is words"],
        ["an empty task", { task: "  " }, "a task is words"],
        ["a task too long", { task: "x".repeat(4001) }, "a task is words"],
        [
          "needs that are no list",
          { task: "find a dentist", needs: {} },
          "needs is a list",
        ],
        [
          "a need without its value",
          { task: "find a dentist", needs: [POSTAL_CODE] },
          "each need gives its value",
        ],
        [
          "a need with its value and a site to read it at",
          {
            task: "find a dentist",
            needs: [{ ...POSTAL_CODE, value: "94110", at: CLINIC }],
          },
          "each need gives its value, or the site to read it at",
        ],
        [
          "a need that is not one",
          {
            task: "find a dentist",
            needs: [{ ...POSTAL_CODE, to: "everywhere", value: "94110" }],
          },
          'a need goes to "task" or to one https site',
        ],
      ] as const
    ) {
      it(`returns \`invalid_input\` for ${name}`, async () => {
        const { engine } = jobEngine();

        expect(
          await start(engine, input as unknown as StartBrowsingToolInput),
        ).toMatchObject({
          status: "error",
          code: "invalid_input",
          message: expect.stringContaining(message),
        });
        expect(started).toEqual([]);
        expect(receipts).toEqual([]);
      });
    }

    it("returns `not_allowed` for a call naming a passage reference", async () => {
      const { engine } = jobEngine();
      const passage = sessions.mintRef({
        kind: "passage",
        text: "Dr. Molar",
        site: CLINIC,
        confidentiality: [],
      });

      expect(await start(engine, { task: `book with ${passage}` }))
        .toMatchObject({ status: "error", code: "not_allowed" });
      expect(await start(engine, { task: "book with the dentist" }))
        .toMatchObject({ status: "answered" });
    });

    it(`starts a run given more than ${MAX_TASK_RELEASES} needs to the task, releasing the first ${MAX_TASK_RELEASES} and giving none to each past them`, async () => {
      const { engine } = jobEngine({ holding: [OWNER] });
      const needs = Array.from(
        { length: MAX_TASK_RELEASES + 1 },
        (_, index) => ({
          ...POSTAL_CODE,
          what: `the place where the person works, ${index}`,
          value: "94110",
        }),
      );

      expect(await start(engine, { task: "find a dentist", needs }))
        .toMatchObject({
          status: "answered",
          needs: [...Array(MAX_TASK_RELEASES).fill("released"), "none"],
        });
      const released = JSON.parse(started[0].task.split("\n\n")[2]);
      expect(released.map(({ what }: { what: string }) => what)).toEqual(
        needs.slice(0, MAX_TASK_RELEASES).map(({ what }) => what),
      );
      expect(sessions.taskNeeds).toBe(MAX_TASK_RELEASES);
      const needReceipts = receipts.filter((receipt) =>
        receipt.type === "need"
      );
      expect(needReceipts.map((receipt) => receipt.outcome)).toEqual([
        ...Array(MAX_TASK_RELEASES).fill("released"),
        "refused",
      ]);
      expect(needReceipts.at(-1)).toMatchObject({ reason: "count" });
      expect(needReceipts.at(-1)).not.toHaveProperty("evidence");
    });
  });

  describe("a starter that has observed only the person's words", () => {
    it("starts a run on a task it wrote, released by R-prompt, and returns the run's answer labeled with the main agent's whole final context", async () => {
      const { engine } = jobEngine();

      const output = await start(engine, { task: "find a dentist downtown" });

      expect(output).toEqual({
        outputId: expect.any(String),
        status: "answered",
        answer: "Dr. Molar, 2 Main St.",
        cfc: {
          observedLabel: { confidentiality: [OWNER_RELEASED, MAIL_INFLUENCE] },
        },
      });
      expect(started).toEqual([{
        task: "find a dentist downtown",
        confidentiality: [WORDS],
      }]);
      expect(judged).toEqual([]);
      expect(startReceipts()).toEqual([expect.objectContaining({
        task: "find a dentist downtown",
        request: false,
        continues: false,
        needs: [],
        basis: "prompt",
        outcome: "started",
        label: { confidentiality: [WORDS] },
      })]);
      expect(startReceipts()[0].evidence).toBeUndefined();
    });

    it("returns `no-answer` with the run's label when the run ended without an answer", async () => {
      const { engine } = jobEngine({
        outcome: () =>
          Promise.resolve({
            status: "no-answer",
            confidentiality: [MAIL_INFLUENCE],
          }),
      });

      expect(await start(engine, { task: "find a dentist downtown" }))
        .toEqual({
          outputId: expect.any(String),
          status: "no-answer",
          cfc: { observedLabel: { confidentiality: [MAIL_INFLUENCE] } },
        });
    });

    it("returns `interrupted` with the run's label when the person sent the job a message while the run worked", async () => {
      const { engine } = jobEngine({
        outcome: () =>
          Promise.resolve({
            status: "interrupted",
            confidentiality: [MAIL_INFLUENCE],
          }),
      });

      expect(await start(engine, { task: "find a dentist downtown" }))
        .toEqual({
          outputId: expect.any(String),
          status: "interrupted",
          cfc: { observedLabel: { confidentiality: [MAIL_INFLUENCE] } },
        });
    });

    it("replaces a payment card number in a task it wrote with words that say one was there, and keeps another number", async () => {
      const { engine } = jobEngine();

      await start(engine, {
        task: "pay the clinic with 4111 1111 1111 1111, then call 415-555-0100",
      });

      expect(started[0].task).toBe(
        `pay the clinic with ${CARD_NUMBER_REMOVED}, then call 415-555-0100`,
      );
      expect(JSON.stringify(receipts)).not.toMatch(/4111 ?1111/);
      expect(startReceipts()[0].task).toBe(started[0].task);
    });

    it("starts a later run as a need, once it has observed a tool's output", async () => {
      const { engine } = jobEngine();

      await start(engine, { task: "find a dentist downtown" });
      await start(engine, { task: "find another dentist downtown" });

      expect(startReceipts().map((receipt) => receipt.basis)).toEqual([
        "prompt",
        "uninfluenced",
      ]);
    });
  });

  describe("a starter that holds the person's data", () => {
    it("starts a run released by R-need on an uninfluenced basis, and records that basis and the release's evidence", async () => {
      const { engine } = jobEngine({ holding: [OWNER] });

      await start(engine, { task: "find a dentist in 94110" });

      expect(judged).toEqual([]);
      expect(started[0]).toEqual({
        task: "find a dentist in 94110",
        confidentiality: [WORDS, OWNER_RELEASED],
      });
      expect(startReceipts()).toEqual([expect.objectContaining({
        basis: "uninfluenced",
        outcome: "started",
        evidence: [
          startReleased(
            TASK,
            "intent-1",
            "uninfluenced",
            "find a dentist in 94110",
          ),
        ],
        label: { confidentiality: [WORDS, OWNER_RELEASED] },
      })]);
    });

    it("names the standing grant as the consent of a start in a job a want runs", async () => {
      sessions = new BrowsingSessions(host, {
        person: PERSON,
        browsingScope: "want-1",
        consent: {
          intents: [],
          standingGrants: [{ want: "want-1", text: "keep my teeth clean" }],
        },
        onReceipt: (receipt) => {
          receipts.push(receipt);
        },
      });
      const { engine } = jobEngine({ holding: [OWNER] });

      await start(engine, { task: "find a dentist in 94110" });

      expect(startReceipts()[0].evidence).toEqual([
        startReleased(
          TASK,
          "want:want-1",
          "uninfluenced",
          "find a dentist in 94110",
        ),
      ]);
    });

    it("names the standing grant, and not an intent, as the consent of a start in a job that holds both", async () => {
      sessions = new BrowsingSessions(host, {
        person: PERSON,
        browsingScope: "want-1",
        consent: {
          intents: [{ authorizedBy: "intent-1", prompt: WORDS_TEXT }],
          standingGrants: [{ want: "want-1", text: WORDS_TEXT }],
        },
        onReceipt: (receipt) => {
          receipts.push(receipt);
        },
      });
      const { engine } = jobEngine({ holding: [OWNER] });

      await start(engine, { task: "find a dentist in 94110" });

      expect(started).toHaveLength(1);
      expect(startReceipts()[0].evidence).toEqual([
        startReleased(
          TASK,
          "want:want-1",
          "uninfluenced",
          "find a dentist in 94110",
        ),
      ]);
    });

    it("starts nothing, and releases nothing, once the standing grant it rests on has ended, before the start or while it is judged", async () => {
      const ends = new AbortController();
      const grantOnly = () =>
        new BrowsingSessions(host, {
          person: PERSON,
          browsingScope: "want-1",
          consent: {
            intents: [],
            standingGrants: [{ want: "want-1", text: WORDS_TEXT }],
          },
          standingGrantEnds: ends.signal,
          onReceipt: (receipt) => {
            receipts.push(receipt);
          },
        });
      sessions = grantOnly();
      const judgedEngine = jobEngine({
        holding: [OWNER, MAIL_RISK, MAIL_INFLUENCE],
        assessor: "run-checker",
        whileJudged: () => ends.abort(),
      }).engine;

      const during = await start(judgedEngine, {
        request: true,
        needs: [{ ...POSTAL_CODE, value: "94110" }],
      });
      sessions = grantOnly();
      const before = await start(jobEngine({ holding: [OWNER] }).engine, {
        task: "find a dentist in 94110",
      });

      expect(during).toMatchObject({ status: "error", code: "refused" });
      expect(before).toMatchObject({ status: "error", code: "refused" });
      expect(judged).toHaveLength(1);
      expect(started).toEqual([]);
      expect(startReceipts()).toEqual([
        expect.objectContaining({ outcome: "refused" }),
      ]);
      expect(receipts.filter((receipt) => receipt.type === "need")).toEqual(
        [],
      );
    });

    it("starts a run the consent checker found the person's request covers though the standing grant ends while it is judged, and none it found only the grant covers", async () => {
      const outcomes: Record<string, unknown> = {};
      for (const naming of ["request 1", "standing grant 1"]) {
        const ends = new AbortController();
        sessions = new BrowsingSessions(host, {
          person: PERSON,
          browsingScope: "want-1",
          consent: {
            intents: [{ authorizedBy: "intent-1", prompt: WORDS_TEXT }],
            standingGrants: [{ want: "want-1", text: "keep my teeth clean" }],
          },
          standingGrantEnds: ends.signal,
          onReceipt: (receipt) => {
            receipts.push(receipt);
          },
        });
        const { engine } = jobEngine({
          holding: [OWNER, MAIL_RISK, MAIL_INFLUENCE],
          assessor: "run-checker",
          naming,
          whileJudged: () => ends.abort(),
        });
        outcomes[naming] = await start(engine, { request: true });
      }

      expect(outcomes["request 1"]).toMatchObject({ status: "answered" });
      expect(outcomes["standing grant 1"]).toMatchObject({
        status: "error",
        code: "refused",
      });
      expect(started).toHaveLength(1);
      const assessed = needConsented(START_NEED, "intent-1", "run-checker");
      expect(
        startReceipts().map(({ outcome, evidence }) => ({
          outcome,
          evidence,
        })),
      ).toEqual([
        {
          outcome: "started",
          evidence: [
            startReleased(TASK, "intent-1", assessed, WORDS_TEXT),
            assessed,
          ],
        },
        { outcome: "refused" },
      ]);
    });

    it("refuses a starter that holds another person's data, and records the refusal", async () => {
      const { engine } = jobEngine({ holding: [OWNER, OTHER] });

      const output = await start(engine, { task: "find a dentist" });

      expect(output).toMatchObject({
        status: "error",
        code: "not_allowed",
        message: "you hold data that is not the person's to release",
      });
      expect(started).toEqual([]);
      expect(startReceipts()).toEqual([expect.objectContaining({
        basis: "none",
        outcome: "refused",
        label: { confidentiality: [OWNER, OTHER] },
      })]);
    });

    it("releases each need's value to the task or holds it for its site, counts every need to the task, releases no invalid value, and removes a card number from what goes to the task", async () => {
      const { engine } = jobEngine({ holding: [OWNER] });

      const output = await start(engine, {
        task: "find a dentist near the person's office, and book with them",
        needs: [
          { ...POSTAL_CODE, value: "94110" },
          { ...NAME_FOR_CLINIC, value: "Ada Lovelace" },
          { ...POSTAL_CODE, what: "a postal code, misspelled", value: 94110 },
          {
            ...POSTAL_CODE,
            what: "the card to pay with",
            schema: { type: "string", maxLength: 30 },
            value: "4111 1111 1111 1111",
          },
        ],
      });

      const [task, , listed] = started[0].task.split("\n\n");
      const released = JSON.parse(listed);
      expect(output).toMatchObject({
        status: "answered",
        needs: ["released", "released", "none", "released"],
      });
      expect(task).toBe(
        "find a dentist near the person's office, and book with them",
      );
      expect(released).toEqual([{
        what: POSTAL_CODE.what,
        value: expect.stringMatching(/^value-/),
      }, {
        what: "the card to pay with",
        value: expect.stringMatching(/^value-/),
      }]);
      expect(sessions.valueRef(released[1].value)?.value).not.toContain(
        "4111",
      );
      expect(sessions.valueRef(released[0].value)).toMatchObject({
        value: "94110",
        release: { site: null, intentId: "intent-1" },
      });
      expect(started[0].task).not.toContain("94110");
      expect(started[0].task).not.toContain("Ada");
      expect(started[0].confidentiality).toEqual([WORDS, OWNER_RELEASED]);
      expect(sessions.taskNeeds).toBe(3);
      const needs = receipts.filter((receipt) => receipt.type === "need");
      expect(needs.map((receipt) => receipt.outcome)).toEqual([
        "released",
        "released",
        "none",
        "released",
      ]);
      expect(needs[0].evidence?.[0]).toMatchObject({ type: NEED_RELEASED });
      expect(needs[1].evidence?.[0]).toMatchObject({
        type: RELEASE_DECIDED,
        site: CLINIC,
      });
      expect(JSON.stringify(receipts)).not.toContain("94110");
      expect(JSON.stringify(receipts)).not.toContain("Ada");
      expect(JSON.stringify(receipts)).not.toMatch(/4111 ?1111/);
    });

    it("releases no need's value where it holds a clause scoped to one site, and each where it holds none", async () => {
      const needs = [
        { ...POSTAL_CODE, value: "94110" },
        { ...NAME_FOR_CLINIC, value: "Ada Lovelace" },
      ];
      const account = webAccountDataConfidentiality(PERSON, CLINIC);

      const scoped = await start(
        jobEngine({ holding: [OWNER, account] }).engine,
        { task: "book a dentist", needs },
      );
      const scopedTask = started[0].task;
      const heldForScoped = sessions.takeHeldForSite(CLINIC);
      const unscoped = await start(jobEngine({ holding: [OWNER] }).engine, {
        task: "book a dentist",
        needs,
      });

      expect(scoped).toMatchObject({
        status: "answered",
        needs: ["none", "none"],
      });
      expect(scopedTask).toBe("book a dentist");
      expect(heldForScoped).toEqual([]);
      expect(unscoped).toMatchObject({
        status: "answered",
        needs: ["released", "released"],
      });
      expect(started[1].task).toContain(POSTAL_CODE.what);
      expect(sessions.takeHeldForSite(CLINIC)).toHaveLength(1);
    });

    it("gives the main agent what each need says it is with a payment card number in it replaced by words that say one was there", async () => {
      const { engine } = jobEngine({ holding: [OWNER] });
      const BILLING = "the postal code of the card 4111 1111 1111 1111";

      await start(engine, {
        task: "book a dentist near the person's billing address",
        needs: [
          { ...POSTAL_CODE, what: BILLING, value: "94110" },
          { ...POSTAL_CODE, value: "94110" },
          { ...NAME_FOR_CLINIC, what: BILLING, value: "Ada Lovelace" },
        ],
      });

      const replaced = `the postal code of the card ${CARD_NUMBER_REMOVED}`;
      expect(JSON.parse(started[0].task.split("\n\n")[2])).toEqual([
        { what: replaced, value: expect.stringMatching(/^value-/) },
        { what: POSTAL_CODE.what, value: expect.stringMatching(/^value-/) },
      ]);
      expect(sessions.takeHeldForSite(CLINIC)).toEqual([
        expect.objectContaining({ what: replaced }),
      ]);
      expect(started[0].task).not.toMatch(/4111 ?1111/);
    });

    it("releases no need's value to the task that holds a payment card number as a number, and releases another number", async () => {
      const { engine } = jobEngine({ holding: [OWNER] });
      const asNumber = {
        ...POSTAL_CODE,
        level: "exact",
        schema: { type: "number" },
      };

      const output = await start(engine, {
        task: "find a dentist",
        needs: [
          {
            ...asNumber,
            what: "the card to pay with",
            value: 4111111111111111,
          },
          { ...asNumber, what: "the floor of the person's office", value: 12 },
        ],
      });

      expect(output).toMatchObject({
        status: "answered",
        needs: ["none", "released"],
      });
      const released = JSON.parse(started[0].task.split("\n\n")[2]);
      expect(released).toEqual([{
        what: "the floor of the person's office",
        value: 12,
      }]);
      expect(JSON.stringify(receipts)).not.toMatch(/4111 ?1111/);
    });
  });

  describe("a value released to a site", () => {
    /**
     * A main agent of the run, in the job's sessions, which opens a session
     * of `kind` on `url`, and returns what it was told.
     */
    const openAs = async (
      kind: "read-only" | "locked-down",
      url: string,
    ) => {
      const main = new CfHarnessEngine({
        model: "gpt-6.1-sol",
        sandboxRuntime: sandbox,
        runId: `main-${crypto.randomUUID()}`,
        workspaceHostPath: "/tmp/cf-harness-workspace",
        artifactRoot,
        browsing: { role: "main", sessions },
        cfcEnforcementMode: "observe",
      });
      main.setBrowsingAgentRunner(passing);
      return (await main.invokeBuiltinTool("browser_sessions", {
        action: "open",
        kind,
        url,
        ...(kind === "locked-down" ? { purpose: "book an appointment" } : {}),
      })).output;
    };

    it("reaches the main agent only when it opens a locked-down session at that site, and only once", async () => {
      const { engine } = jobEngine({ holding: [OWNER] });
      await start(engine, {
        task: "book a dentist",
        needs: [{ ...NAME_FOR_CLINIC, value: "Ada Lovelace" }],
      });

      const readOnly = await openAs("read-only", `${CLINIC}/`);
      const elsewhere = await openAs("locked-down", "https://shop.example/");
      const there = await openAs("locked-down", `${CLINIC}/book`);
      const again = await openAs("locked-down", `${CLINIC}/book`);

      expect(started[0].task).toBe("book a dentist");
      expect(readOnly).not.toHaveProperty("released");
      expect(elsewhere).not.toHaveProperty("released");
      expect(again).not.toHaveProperty("released");
      const released = "released" in there ? there.released ?? [] : [];
      expect(released).toEqual([{
        what: NAME_FOR_CLINIC.what,
        value: expect.stringMatching(/^value-/),
      }]);
      expect(sessions.valueRef(String(released[0].value))?.value)
        .toBe("Ada Lovelace");
      expect(there.cfc?.observedLabel.confidentiality).toContainEqual({
        anyOf: [OWNER, releasedToSiteAtom(PERSON, CLINIC)],
      });
      expect(there.cfc?.observedLabel.integrity).toContainEqual(
        expect.objectContaining({ type: RELEASE_DECIDED, site: CLINIC }),
      );
    });

    describe("where the scope's earlier jobs left a locked-down session open", () => {
      /** Makes the job's sessions adopt one locked-down session on `site`. */
      const adopting = (site: string) => {
        const scopeRecord = new MemoryScopeRecord();
        scopeRecord.opened({ name: "site-adopted", site });
        sessions = new BrowsingSessions(host, {
          person: PERSON,
          browsingScope: "want-1",
          consent: {
            intents: [{ authorizedBy: "intent-1", prompt: WORDS_TEXT }],
            standingGrants: [],
          },
          scopeRecord,
          onReceipt: (receipt) => {
            receipts.push(receipt);
          },
        });
      };

      it("reaches the main agent in its first message where that session is bound to the value's site, and its label joins the run's", async () => {
        adopting(CLINIC);
        const { engine } = jobEngine({ holding: [OWNER] });

        await start(engine, {
          task: "book a dentist",
          needs: [{ ...NAME_FOR_CLINIC, value: "Ada Lovelace" }],
        });

        const [task, , listed] = started[0].task.split("\n\n");
        const released = JSON.parse(listed);
        expect(task).toBe("book a dentist");
        expect(released).toEqual([{
          what: NAME_FOR_CLINIC.what,
          value: expect.stringMatching(/^value-/),
        }]);
        expect(sessions.valueRef(released[0].value)?.value).toBe(
          "Ada Lovelace",
        );
        expect(started[0].task).not.toContain("Ada");
        expect(started[0].confidentiality.slice(0, 2)).toEqual([
          WORDS,
          OWNER_RELEASED,
        ]);
        expect(started[0].confidentiality).toContainEqual({
          anyOf: [OWNER, releasedToSiteAtom(PERSON, CLINIC)],
        });
        expect(sessions.takeHeldForSite(CLINIC)).toEqual([]);
      });

      it("is held for its site where that session is bound to another site", async () => {
        adopting("https://shop.example");
        const { engine } = jobEngine({ holding: [OWNER] });

        await start(engine, {
          task: "book a dentist",
          needs: [{ ...NAME_FOR_CLINIC, value: "Ada Lovelace" }],
        });

        expect(started[0]).toEqual({
          task: "book a dentist",
          confidentiality: [WORDS, OWNER_RELEASED],
        });
        expect(sessions.takeHeldForSite(CLINIC)).toHaveLength(1);
      });
    });

    it("reaches the main agent without what the need says it is where the start holds the material-risk caveat", async () => {
      const { engine } = jobEngine({
        holding: [OWNER, MAIL_RISK, MAIL_INFLUENCE],
        assessor: "run-checker",
      });
      await start(engine, {
        request: true,
        needs: [{ ...NAME_FOR_CLINIC, value: "Ada Lovelace" }],
      });

      const there = await openAs("locked-down", `${CLINIC}/book`);

      const released = "released" in there ? there.released ?? [] : [];
      expect(released).toEqual([{ value: expect.stringMatching(/^value-/) }]);
      expect(sessions.valueRef(String(released[0].value))?.value)
        .toBe("Ada Lovelace");
      expect(JSON.stringify(there)).not.toContain(NAME_FOR_CLINIC.what);
    });

    it("is not held for a later run, which has released nothing to its task", async () => {
      const { engine } = jobEngine({ holding: [OWNER] });
      await start(engine, {
        task: "book a dentist",
        needs: [
          { ...NAME_FOR_CLINIC, value: "Ada Lovelace" },
          { ...POSTAL_CODE, value: "94110" },
        ],
      });
      expect(sessions.taskNeeds).toBe(1);

      await start(engine, { task: "find a dentist" });

      expect(sessions.taskNeeds).toBe(0);
      expect(await openAs("locked-down", `${CLINIC}/book`))
        .not.toHaveProperty("released");
    });
  });

  describe("a starter that has read what someone else wrote", () => {
    const READ_MAIL = [OWNER, MAIL_RISK, MAIL_INFLUENCE];

    it("refuses a task text of its own, and records the refusal", async () => {
      const { engine } = jobEngine({
        holding: READ_MAIL,
        assessor: "run-checker",
      });

      const output = await start(engine, { task: "find a dentist in 94110" });

      expect(output).toMatchObject({
        status: "error",
        code: "refused",
        message: expect.stringContaining("give request: true"),
        cfc: {
          observedLabel: {
            confidentiality: [WORDS, OWNER_RELEASED, MAIL_INFLUENCE],
          },
        },
      });
      expect(started).toEqual([]);
      expect(judged).toEqual([]);
      expect(startReceipts()).toEqual([expect.objectContaining({
        task: "find a dentist in 94110",
        basis: "none",
        outcome: "refused",
      })]);
    });

    it("refuses a task text of its own when it was given more than the person's words", async () => {
      const { engine } = jobEngine({
        givenMore: true,
        assessor: "run-checker",
      });

      expect(await start(engine, { task: "find a dentist" })).toMatchObject({
        status: "error",
        code: "refused",
      });
      expect(await start(engine, { request: true })).toMatchObject({
        status: "answered",
      });
    });

    it("starts a run on all the person's words with `request: true` once the consent checker agrees, and records the assessment under the consent it named", async () => {
      const { engine, starter } = jobEngine({
        holding: READ_MAIL,
        assessor: "run-checker",
        naming: "request 2",
      });
      const latest = starter.noteMessage(
        "only ones open on Saturday",
        "intent-2",
      );
      const words = `${WORDS_TEXT}\n\n${latest}`;

      const output = await start(engine, {
        request: true,
        needs: [{ ...POSTAL_CODE, value: "94110" }],
      });

      expect(output).toMatchObject({
        status: "answered",
        needs: ["released"],
      });
      const [first, second, , listed] = started[0].task.split("\n\n");
      expect(`${first}\n\n${second}`).toBe(words);
      // What the need says it is, the job's agent wrote after reading the
      // mail, so the main agent is given the value alone.
      expect(JSON.parse(listed)).toEqual([{
        value: expect.stringMatching(/^value-/),
      }]);
      expect(started[0].task).not.toContain(POSTAL_CODE.what);
      expect(started[0].confidentiality).toEqual([
        WORDS,
        OWNER_RELEASED,
        MAIL_RISK,
        MAIL_INFLUENCE,
      ]);
      expect(judged).toHaveLength(1);
      expect(judged[0].site).toBeNull();
      expect(judged[0].question).toContain(
        "The task text is the person's requests above",
      );
      expect(judged[0].question).toContain(POSTAL_CODE.what);
      expect(judged[0].told).toEqual([
        WORDS,
        OWNER_RELEASED,
        MAIL_RISK,
        MAIL_INFLUENCE,
      ]);
      const assessed = needConsented(START_NEED, "intent-2", "run-checker");
      expect(startReceipts()).toEqual([expect.objectContaining({
        task: words,
        request: true,
        basis: "assessed",
        outcome: "started",
        evidence: [
          startReleased(TASK, "intent-2", assessed, words),
          assessed,
        ],
      })]);
      const need = receipts.find((receipt) => receipt.type === "need");
      expect(need?.evidence).toContainEqual(
        expect.objectContaining({
          type: NEED_CONSENTED,
          assessor: "run-checker",
        }),
      );
    });

    it("asks the consent checker with the ceiling of the one site whose account data it holds, and with none where it holds account data of two sites", async () => {
      const account = (site: string) =>
        webAccountDataConfidentiality(PERSON, site);
      const { engine } = jobEngine({
        holding: [...READ_MAIL, account(CLINIC)],
        assessor: "run-checker",
      });
      await start(engine, { request: true });
      const { engine: both } = jobEngine({
        holding: [
          ...READ_MAIL,
          account(CLINIC),
          account("https://shop.example"),
        ],
        assessor: "run-checker",
      });
      await start(both, { request: true });

      expect(judged.map(({ site }) => site)).toEqual([CLINIC, null]);
      expect(judged[0].told).toContainEqual(account(CLINIC));
    });

    it("shows the consent checker no payment card number the job's agent wrote in a need, keeps another number, and releases a value that holds one to a site", async () => {
      const { engine } = jobEngine({
        holding: READ_MAIL,
        assessor: "run-checker",
      });

      const output = await start(engine, {
        request: true,
        needs: [
          {
            ...POSTAL_CODE,
            why: "to search near 4111 1111 1111 1111 and suite 1200",
            level: "postal code, as 5555 5555 5555 4444 would be",
            value: "94110",
          },
          {
            ...NAME_FOR_CLINIC,
            what: "the card to pay the clinic with",
            schema: { enum: ["4111 1111 1111 1111", "none"] },
            value: "4111 1111 1111 1111",
          },
          { ...NAME_FOR_CLINIC, value: "Ada Lovelace" },
        ],
      });

      expect(output).toMatchObject({
        status: "answered",
        needs: ["released", "released", "released"],
      });
      expect(judged).toHaveLength(1);
      expect(judged[0].question).not.toMatch(/4111 ?1111/);
      expect(judged[0].question).not.toContain("4444");
      expect(judged[0].question).toContain("suite 1200");
      // What the need says, its precision and its purpose, are recorded as
      // the main agent and the checker are told them.
      expect(JSON.stringify(receipts)).not.toContain("5555 5555");
      expect(JSON.stringify(receipts)).toContain("to search near [a card");
      expect(JSON.stringify(started)).not.toMatch(/4111 ?1111/);
      const held = sessions.takeHeldForSite(CLINIC);
      expect(held).toHaveLength(2);
      expect(
        held.map(({ value }) => sessions.valueRef(String(value))?.value),
      ).toEqual(["4111 1111 1111 1111", "Ada Lovelace"]);
    });

    it("refuses `request: true` where the person's words are longer than a task may be, and starts a run on them where it has read only them", async () => {
      const { engine, starter } = jobEngine({
        holding: READ_MAIL,
        assessor: "run-checker",
      });
      const long = "x".repeat(MAX_TASK_TEXT_LENGTH);
      starter.noteMessage(long, "intent-2");
      const { engine: onlyWords, starter: readNothing } = jobEngine();
      readNothing.noteMessage(long, "intent-3");

      expect(await start(engine, { request: true })).toMatchObject({
        status: "error",
        code: "refused",
        message: expect.stringContaining(`${MAX_TASK_TEXT_LENGTH} characters`),
      });
      expect(judged).toEqual([]);
      expect(started).toEqual([]);
      expect(startReceipts()).toEqual([expect.objectContaining({
        basis: "none",
        outcome: "refused",
      })]);
      expect(await start(onlyWords, { request: true })).toMatchObject({
        status: "answered",
      });
      expect(started[0].task.length).toBeGreaterThan(MAX_TASK_TEXT_LENGTH);
    });

    it("refuses a start the consent checker does not find within what the person asked, and records the refusal", async () => {
      const { engine } = jobEngine({ holding: READ_MAIL });

      const output = await start(engine, { request: true });

      expect(output).toMatchObject({ status: "error", code: "refused" });
      expect(judged).toHaveLength(1);
      expect(started).toEqual([]);
      expect(startReceipts()).toEqual([expect.objectContaining({
        task: WORDS_TEXT,
        basis: "none",
        outcome: "refused",
      })]);
    });
  });

  describe("`continues`", () => {
    const EARLIER: BrowsingRunRecord = {
      transcript: [
        { role: "user", content: "find a dentist" },
        { role: "assistant", content: "Dr. Molar." },
      ],
      modelContext: {
        type: "cf-harness.cfc-model-context",
        version: 1,
        updatedAt: "2026-12-10T00:00:00.000Z",
        label: { confidentiality: [OWNER_RELEASED] },
        observations: [],
      },
    };

    it("goes on from the latest run of the conversation", async () => {
      const { engine } = jobEngine({ earlier: EARLIER });

      await start(engine, { task: "is Dr. Molar open now?", continues: true });

      expect(started[0].earlier).toEqual(EARLIER);
      expect(startReceipts()).toEqual([expect.objectContaining({
        continues: true,
        outcome: "started",
      })]);
    });

    it("gives a fresh run all the person's words with `request: true`, oldest first, and a run gone on from the latest alone", async () => {
      const { engine, starter } = jobEngine({
        earlier: EARLIER,
        assessor: "run-checker",
      });
      const latest = starter.noteMessage(
        "only ones open on Saturday",
        "intent-2",
      );

      await start(engine, { request: true });
      await start(engine, { request: true, continues: true });

      expect(started.map(({ task }) => task)).toEqual([
        `${WORDS_TEXT}\n\n${latest}`,
        latest,
      ]);
      expect(startReceipts().map(({ task }) => task)).toEqual([
        `${WORDS_TEXT}\n\n${latest}`,
        latest,
      ]);
    });

    it("shows the consent checker the latest request as the task text of a run gone on from, beside all the person's requests, and all of them as the task of a fresh run", async () => {
      const { engine, starter } = jobEngine({
        holding: [OWNER, MAIL_RISK, MAIL_INFLUENCE],
        earlier: EARLIER,
        assessor: "run-checker",
      });
      const latest = starter.noteMessage(
        "only ones open on Saturday",
        "intent-2",
      );

      await start(engine, { request: true });
      await start(engine, { request: true, continues: true });

      const [fresh, continued] = judged.map(({ question }) => question);
      expect(fresh).toContain("The task text is the person's requests above");
      expect(continued).not.toContain(
        "The task text is the person's requests above",
      );
      expect(continued).toContain(`The task text:\n> ${latest}`);
      for (const question of [fresh, continued]) {
        expect(question).toContain(`> ${WORDS_TEXT}`);
        expect(question).toContain(`> ${latest}`);
        expect(question).toContain(
          'such as "yes" or "go ahead", covers nothing',
        );
      }
    });

    it("keeps the count of needs to the task of the run it goes on from, which a fresh run starts again", async () => {
      const { engine } = jobEngine({ holding: [OWNER], earlier: EARLIER });
      const postalCode = (index: number) => ({
        ...POSTAL_CODE,
        what: `the place where the person works, ${index}`,
        value: "94110",
      });

      await start(engine, { task: "find a dentist", needs: [postalCode(1)] });
      const first = sessions.taskNeeds;
      await start(engine, {
        task: "is Dr. Molar open?",
        continues: true,
        needs: [postalCode(2)],
      });
      const continued = sessions.taskNeeds;
      await start(engine, { task: "find another dentist" });

      expect([first, continued, sessions.taskNeeds]).toEqual([1, 2, 0]);
    });

    it("keeps what the person declined in an earlier run of the job, in a fresh run and in one gone on from", async () => {
      const { engine } = jobEngine({ earlier: EARLIER });
      sessions.noteDeclined("submit", CLINIC, [OWNER]);

      await start(engine, { task: "find a dentist" });
      await start(engine, { task: "is Dr. Molar open?", continues: true });

      expect(sessions.declined("submit", CLINIC)).toEqual([OWNER]);
      expect(sessions.declined("submit", "https://shop.example"))
        .toBeUndefined();
    });

    it("returns `invalid_input` where there is no run to go on from, and starts none", async () => {
      const { engine } = jobEngine();

      expect(
        await start(engine, { task: "is Dr. Molar open?", continues: true }),
      ).toMatchObject({
        status: "error",
        code: "invalid_input",
        message: expect.stringContaining("no earlier browsing run"),
      });
      expect(started).toEqual([]);
      expect(await start(engine, { task: "is Dr. Molar open?" }))
        .toMatchObject({ status: "answered" });
      expect(startReceipts()).toEqual([
        expect.objectContaining({
          continues: true,
          basis: "none",
          outcome: "refused",
        }),
        expect.objectContaining({ continues: false, outcome: "started" }),
      ]);
    });
  });

  describe("one run at a time", () => {
    it("refuses a start while a run of the job is running, and starts one after it ends", async () => {
      let end = () => {};
      let running = () => {};
      const isRunning = new Promise<void>((resolve) => {
        running = resolve;
      });
      const ended = new Promise<BrowsingRunOutcome>((resolve) => {
        end = () =>
          resolve({ status: "answered", answer: "Done.", confidentiality: [] });
      });
      const { engine } = jobEngine({
        outcome: () => {
          running();
          return ended;
        },
      });

      const first = start(engine, { task: "find a dentist" });
      await isRunning;
      const second = await start(engine, { task: "find another dentist" });
      end();

      expect(second).toMatchObject({
        status: "error",
        code: "refused",
        message: "a browsing run of this job is running",
      });
      expect(await first).toMatchObject({ status: "answered" });
      expect(await start(engine, { task: "find a third dentist" }))
        .toMatchObject({ status: "answered" });
    });

    it("starts another run after one that failed", async () => {
      let fail = true;
      const { engine } = jobEngine({
        outcome: () =>
          fail
            ? Promise.reject(new Error("the run's model is gone"))
            : Promise.resolve({ status: "no-answer", confidentiality: [] }),
      });

      await expect(start(engine, { task: "find a dentist" })).rejects.toThrow(
        "the run's model is gone",
      );
      fail = false;

      expect(await start(engine, { task: "find a dentist" })).toMatchObject({
        status: "no-answer",
      });
    });
  });

  describe("a need read at a site", () => {
    const BENEFITS = "https://benefits.example";

    /** A need for the membership number the benefits site shows. */
    const MEMBERSHIP = {
      what: "the person's insurance membership number",
      level: "exact",
      schema: { type: "string", maxLength: 40 },
      why: "to search for dentists that take it",
      to: "task",
      at: BENEFITS,
    };

    /** What the benefits site's signed-in pages carry. */
    const READ_AT_BENEFITS: CfcConfClause[] = [
      { anyOf: [OWNER, webAccountDataAtom(PERSON, BENEFITS)] },
      browsingPageCaveat(BENEFITS),
    ];

    /** A reading run that finds `value` on the benefits site's pages. */
    const finding = (value: unknown) => (): ReadingRunOutcome => ({
      id: "run-reading",
      status: "found",
      value,
      confidentiality: READ_AT_BENEFITS,
      author: "run-reader",
      observed: READ_AT_BENEFITS,
    });

    it("reads the value before the run starts, and gives the main agent a reference to it, released to the task beside the site's account data", async () => {
      const output = await start(
        jobEngine({ holding: [OWNER], reading: finding("M-123456") }).engine,
        { task: "find a dentist that takes my insurance", needs: [MEMBERSHIP] },
      );

      expect(output).toMatchObject({ status: "answered", needs: ["released"] });
      expect(read).toHaveLength(1);
      expect(read[0].taskLabel).toContainEqual({
        anyOf: [OWNER, releasedToSiteAtom(PERSON, BENEFITS)],
      });
      expect(read[0].evidence).toMatchObject({
        type: RELEASE_DECIDED,
        declassifier: "stated-need",
        site: BENEFITS,
      });
      expect(started[0].task).not.toContain("M-123456");
      const [token] = /value-[0-9a-f-]+/.exec(started[0].task) ?? [];
      expect(sessions.valueRef(token ?? "")).toMatchObject({
        value: "M-123456",
        release: { site: null },
      });
      expect(started[0].confidentiality).toContainEqual({
        anyOf: [
          OWNER,
          webAccountDataAtom(PERSON, BENEFITS),
          browserTaskAtom(TASK),
        ],
      });
      expect(sessions.taskNeeds).toBe(1);
    });

    it("ends with the standing grant a reading run whose start rests on it, and not one whose start the consent checker found the person's request covers", async () => {
      const ended: Record<string, boolean | undefined> = {};
      const outcomes: Record<string, string> = {};
      for (const naming of ["request 1", "standing grant 1"]) {
        const ends = new AbortController();
        sessions = new BrowsingSessions(host, {
          person: PERSON,
          browsingScope: "want-1",
          consent: {
            intents: [{ authorizedBy: "intent-1", prompt: WORDS_TEXT }],
            standingGrants: [{ want: "want-1", text: "keep my teeth clean" }],
          },
          standingGrantEnds: ends.signal,
          readingScopes: true,
        });
        const { engine } = jobEngine({
          holding: [OWNER, MAIL_RISK, MAIL_INFLUENCE],
          assessor: "run-checker",
          naming,
          reading: (spec) => {
            ends.abort();
            ended[naming] = spec.consentEnds?.aborted;
            return finding("M-123456")();
          },
        });
        const output = await start(engine, {
          request: true,
          needs: [MEMBERSHIP],
        });
        outcomes[naming] = output.status;
      }

      expect(ended).toEqual({
        "request 1": undefined,
        "standing grant 1": true,
      });
      expect(outcomes).toEqual({
        "request 1": "answered",
        "standing grant 1": "error",
      });
      expect(started).toHaveLength(1);
      expect(started[0].task).toMatch(/value-[0-9a-f-]+/);
    });

    it("holds for the site a value read at another, and that none was found where none was, with what the reading run observed", async () => {
      const toClinic = { ...MEMBERSHIP, to: { site: CLINIC } };

      await start(
        jobEngine({ holding: [OWNER], reading: finding("M-123456") }).engine,
        { task: "book a dentist", needs: [toClinic] },
      );
      const found = sessions.takeHeldForSite(CLINIC);
      const none = await start(jobEngine({ holding: [OWNER] }).engine, {
        task: "book a dentist",
        needs: [toClinic],
      });
      const missing = sessions.takeHeldForSite(CLINIC);

      expect(found).toHaveLength(1);
      expect(sessions.valueRef(String(found[0].value))).toMatchObject({
        value: "M-123456",
        release: { site: CLINIC },
      });
      expect(found[0].confidentiality).toContainEqual({
        anyOf: [
          OWNER,
          webAccountDataAtom(PERSON, BENEFITS),
          releasedToSiteAtom(PERSON, CLINIC),
        ],
      });
      expect(none).toMatchObject({ needs: ["none"] });
      expect(missing).toMatchObject([{ value: null }]);
      expect(sessions.taskNeeds).toBe(0);
    });

    it("starts the run with what a reading run that found nothing observed, released to the task, since the task text tells it", async () => {
      const output = await start(
        jobEngine({
          holding: [OWNER],
          reading: () => ({
            id: "run-reading",
            status: "none",
            observed: READ_AT_BENEFITS,
          }),
        }).engine,
        { task: "find a dentist", needs: [MEMBERSHIP] },
      );

      expect(output).toMatchObject({ needs: ["none"] });
      expect(started[0].task).toBe("find a dentist");
      expect(started[0].confidentiality).toContainEqual({
        anyOf: [
          OWNER,
          webAccountDataAtom(PERSON, BENEFITS),
          browserTaskAtom(TASK),
        ],
      });
      expect(sessions.taskNeeds).toBe(1);
    });

    it("tells the starter whether a value was released under what the reading run observed, released to where the value goes", async () => {
      const output = await start(
        jobEngine({ holding: [OWNER] }).engine,
        {
          task: "book a dentist",
          needs: [{ ...MEMBERSHIP, to: { site: CLINIC } }],
        },
      );

      expect(
        output.status !== "error" && output.cfc.observedLabel.confidentiality,
      )
        .toContainEqual({ anyOf: [OWNER, releasedToSiteAtom(PERSON, CLINIC)] });
    });

    it("records each need read at a site under what its reading run observed, whether it released a value, found none or failed", async () => {
      const influence = browsingPageCaveat(
        BENEFITS,
        CFC_CONCEPT_KIND.PromptInfluence,
      );
      const observed = [...READ_AT_BENEFITS, influence];
      const readings: ReadingRunOutcome[] = [
        { ...finding("M-123456")(), observed },
        { id: "run-reading", status: "none", observed },
        { id: "run-reading", status: "failed", observed },
      ];
      for (const reading of readings) {
        await start(
          jobEngine({ holding: [OWNER], reading: () => reading }).engine,
          { task: "find a dentist", needs: [MEMBERSHIP] },
        );
      }
      await start(jobEngine({ holding: [OWNER] }).engine, {
        task: "find a dentist",
        needs: [{ ...POSTAL_CODE, value: "94110" }],
      });
      const recorded = receipts.filter((receipt) => receipt.type === "need");

      expect(recorded.map(({ outcome }) => outcome)).toEqual([
        "released",
        "none",
        "failed",
        "released",
      ]);
      for (const { label } of recorded.slice(0, 3)) {
        expect(label?.confidentiality).toContainEqual(influence);
        expect(label?.confidentiality).toContainEqual({
          anyOf: [
            OWNER,
            webAccountDataAtom(PERSON, BENEFITS),
            browserTaskAtom(TASK),
          ],
        });
      }
      expect(recorded[3].label?.confidentiality).not.toContainEqual(influence);
    });

    it("starts no reading run where the host keeps no scope for one, or the starter holds a clause scoped to one site, and starts the run all the same", async () => {
      sessions = new BrowsingSessions(host, {
        person: PERSON,
        browsingScope: "want-1",
        consent: {
          intents: [{ authorizedBy: "intent-1", prompt: WORDS_TEXT }],
          standingGrants: [],
        },
        onReceipt: (receipt) => {
          receipts.push(receipt);
        },
      });
      const unavailable = await start(jobEngine({ holding: [OWNER] }).engine, {
        task: "find a dentist",
        needs: [MEMBERSHIP],
      });
      const counted = sessions.taskNeeds;
      sessions = new BrowsingSessions(host, {
        person: PERSON,
        browsingScope: "want-1",
        consent: {
          intents: [{ authorizedBy: "intent-1", prompt: WORDS_TEXT }],
          standingGrants: [],
        },
        onReceipt: (receipt) => {
          receipts.push(receipt);
        },
        readingScopes: true,
      });
      const scoped = await start(
        jobEngine({
          holding: [OWNER, webAccountDataConfidentiality(PERSON, CLINIC)],
        }).engine,
        { task: "find a dentist", needs: [MEMBERSHIP] },
      );

      expect(unavailable).toMatchObject({
        status: "answered",
        needs: ["none"],
      });
      expect(scoped).toMatchObject({ status: "answered", needs: ["none"] });
      expect(read).toEqual([]);
      expect(counted).toBe(0);
      expect(receipts.filter((receipt) => receipt.type === "need"))
        .toMatchObject([
          { outcome: "refused", reason: "reading-unavailable" },
          { outcome: "refused", reason: "label" },
        ]);
      expect(started).toHaveLength(2);
    });

    it("gives back the count of a need to the task whose reading run threw, and starts no run", async () => {
      const { engine } = jobEngine({
        holding: [OWNER],
        reading: () => {
          throw new Error("the reading run stopped");
        },
      });

      await expect(
        start(engine, { task: "find a dentist", needs: [MEMBERSHIP] }),
      ).rejects.toThrow("the reading run stopped");
      expect(sessions.taskNeeds).toBe(0);
      expect(started).toEqual([]);
    });

    it("gives back the count of a need whose reading run failed, holds nothing for its site, records that it failed, and starts the run all the same", async () => {
      const failing = () => ({
        id: "run-reading",
        status: "failed" as const,
        observed: READ_AT_BENEFITS,
      });

      const toTask = await start(
        jobEngine({ holding: [OWNER], reading: failing }).engine,
        { task: "find a dentist", needs: [MEMBERSHIP] },
      );
      const toClinic = await start(
        jobEngine({ holding: [OWNER], reading: failing }).engine,
        {
          task: "book a dentist",
          needs: [{ ...MEMBERSHIP, to: { site: CLINIC } }],
        },
      );

      expect(toTask).toMatchObject({ status: "answered", needs: ["none"] });
      expect(toClinic).toMatchObject({ status: "answered", needs: ["none"] });
      expect(sessions.taskNeeds).toBe(0);
      expect(sessions.takeHeldForSite(CLINIC)).toEqual([]);
      expect(started).toHaveLength(2);
      expect(receipts.filter((receipt) => receipt.type === "need"))
        .toMatchObject([
          { outcome: "failed", reason: "search-failed" },
          { outcome: "failed", reason: "search-failed" },
        ]);
      expect(
        receipts.flatMap((receipt) =>
          receipt.type === "need" && "evidence" in receipt ? [receipt] : []
        ),
      ).toEqual([]);
    });

    it("asks the consent checker about the site a need is read at", async () => {
      await start(
        jobEngine({ holding: [OWNER, MAIL_RISK], assessor: "run-checker" })
          .engine,
        { request: true, needs: [MEMBERSHIP] },
      );

      expect(judged[0].question).toContain(BENEFITS);
      expect(read).toHaveLength(1);
    });
  });
});
