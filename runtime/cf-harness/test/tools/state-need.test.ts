import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { CFC_ATOM_TYPE, CFC_CONCEPT_KIND } from "@commonfabric/api/cfc";
import type { CfcConfClause } from "@commonfabric/runner/cfc";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import {
  type BrowsingAccess,
  BrowsingAnswerSlot,
} from "../../src/browsing/access.ts";
import {
  type BrowsingAgentOutcome,
  type BrowsingAgentSpec,
  type BrowsingConsent,
  needConsentQuestion,
  receiptQuestionOf,
} from "../../src/browsing/agents.ts";
import { RELEASE_DECIDED } from "../../src/browsing/declassifiers.ts";
import {
  digestOfValue,
  GENERALIZED,
  MAX_TASK_RELEASES,
  NEED_CONSENTED,
  NEED_RELEASED,
  parseNeed,
} from "../../src/browsing/needs.ts";
import { BrowsingSessions } from "../../src/browsing/sessions.ts";
import {
  browserTaskAtom,
  browsingPageCaveat,
  releasedToSiteAtom,
} from "../../src/cfc-browsing.ts";
import type { BrowsingReceipt } from "../../src/contracts/browsing-receipt.ts";
import { CfHarnessEngine } from "../../src/engine.ts";
import type { SandboxRuntime } from "../../src/sandbox/types.ts";
import type {
  StateNeedToolInput,
  StateNeedToolOutput,
} from "../../src/tools/state-need.ts";
import { type CommandHost, startCommandHost } from "../support/command-host.ts";
import { FakeBrowserHost } from "../browsing/fake-browser-host.ts";

const PERSON = "did:key:zPerson";
const CLINIC = "https://clinic.example";

/** The owner clause CFS puts on the person's data. */
const OWNER = { type: CFC_ATOM_TYPE.User, subject: PERSON };
const OTHER = { type: CFC_ATOM_TYPE.User, subject: "did:key:zSomeoneElse" };

/** The consent of a run the person started with a direct command. */
const CONSENT: BrowsingConsent = {
  intents: [{
    authorizedBy: "intent-1",
    prompt: "find a dentist near my office",
  }],
  standingGrants: [],
};

/** What a main agent that has read a page holds. */
const READ_A_PAGE: CfcConfClause[] = [
  browsingPageCaveat(
    "https://dentists.example",
    CFC_CONCEPT_KIND.PromptInfluence,
  ),
];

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

/** A contact card of the person's own, as search gives it. */
const card = (confidentiality: unknown[] = [OWNER]) => ({
  sourceSystem: "apple.contacts",
  title: "Work",
  snippet: "Office: 1 Main St, 94110 San Francisco",
  ifc: { confidentiality },
});

/** A command host answering every search with `hits`. */
const answering = (hits: unknown[]): CommandHost =>
  startCommandHost({
    run: () => Response.json({ ok: true, outputs: { hits } }),
  });

/**
 * A command host answering every search with `hits` and one status row for
 * each of `statuses`, in the shapes CFS sends: a status string, a count of
 * hits and, for some, notes.
 */
const answeringWith = (
  hits: unknown[],
  statuses: readonly (
    | string
    | { status: string; notes?: readonly string[]; hits?: number }
  )[],
): CommandHost =>
  startCommandHost({
    run: () =>
      Response.json({
        ok: true,
        outputs: {
          hits,
          source_status: Object.fromEntries(
            statuses.map((row, index) => [
              `source.${index}`,
              typeof row === "string"
                ? { status: row, hits: 0 }
                : { hits: 0, ...row },
            ]),
          ),
        },
      }),
  });

/**
 * The rows CFS sends a browsing run for a search every source it asked
 * answered: the sources asked, and one row for each connector left out.
 */
const ANSWERED = [
  "ok",
  "note:operator_disabled",
  "warning:filter_ignored:person_ref",
  "skipped:filtered_out",
  "skipped:not_searchable",
  "skipped:scaffold",
  // A connector's row carries the worst status of its collections, so one
  // with hits has answered whatever its status.
  { status: "hard_error:PermissionError", hits: 2 },
  { status: "timeout:15s", hits: 1 },
] as const;

/** A row of a source that was asked and did not answer, in each form. */
const UNANSWERED = [
  "hard_error:PermissionError",
  "timeout:15s",
  "warning:auth_expired",
  "warning:store_busy:locked",
  "warning:timeout",
  "warning:collection_mismatch",
  "warning:index_unavailable",
  "note:no_db_path",
  "note:no_file_cabinet",
  "note:no_channel",
  { status: "ok", notes: ["no_configured_connection"] },
  { status: "ok", notes: ["no_instance_state_dir"] },
  "skipped:provider_error:boom",
  "skipped:no_provider",
] as const;

/** The need of "find a dentist near my office". */
const OFFICE: StateNeedToolInput = {
  what: "the place where the person works",
  level: "postal code",
  schema: { type: "string", pattern: "^[0-9]{5}$", maxLength: 5 },
  why: "to search for dentists nearby",
  to: "task",
};

describe("state_need", () => {
  let artifactRoot: string;
  let host: FakeBrowserHost;
  let sessions: BrowsingSessions;
  let receipts: BrowsingReceipt[];
  let counter: number;

  beforeEach(async () => {
    artifactRoot = await Deno.makeTempDir({ prefix: "cf-harness-need-" });
    host = new FakeBrowserHost();
    counter = 0;
    receipts = [];
    sessions = new BrowsingSessions(host, {
      person: PERSON,
      browsingScope: "scope-1",
      consent: CONSENT,
      onReceipt: (receipt) => {
        receipts.push(receipt);
      },
      mintNameSuffix: () => `${++counter}`,
    });
  });

  afterEach(async () => {
    await Deno.remove(artifactRoot, { recursive: true });
  });

  /**
   * States `input` as `browsing`, whose context holds `holding`, with a
   * finder that answers `found` and a consent checker that answers `consents`.
   */
  const state = async (
    url: string | undefined,
    input: StateNeedToolInput,
    options: {
      browsing?: BrowsingAccess;
      holding?: CfcConfClause[];
      found?: unknown;
      consents?: boolean;
    } = {},
  ) => {
    const engine = new CfHarnessEngine({
      ...(options.holding !== undefined
        ? {
          inheritedCfcModelContext: {
            type: "cf-harness.cfc-model-context",
            version: 1,
            updatedAt: "2026-12-07T00:00:00.000Z",
            label: { confidentiality: options.holding },
            observations: [],
          },
        }
        : {}),
      model: "gpt-6.1-sol",
      sandboxRuntime: sandbox,
      runId: `need-${crypto.randomUUID()}`,
      workspaceHostPath: "/tmp/cf-harness-workspace",
      artifactRoot,
      browsing: options.browsing ?? { role: "main", sessions },
      cfcEnforcementMode: "observe",
      ...(url !== undefined
        ? { loomCommands: { url, actor: "agent", runId: "job-1" } }
        : {}),
    });
    const asked: BrowsingAgentSpec[] = [];
    engine.setBrowsingAgentRunner((spec): Promise<BrowsingAgentOutcome> => {
      asked.push(spec);
      return Promise.resolve(
        spec.role === "finder"
          ? {
            id: "run-finder",
            status: "answered",
            value: "found" in options
              ? options.found
              : { found: true, value: "94110" },
            confidentiality: [...options.holding ?? [], ...spec.shown ?? []],
          }
          : {
            id: "run-checker",
            status: "answered",
            value: options.consents ?? false,
            confidentiality: [...options.holding ?? []],
          },
      );
    });
    const output: StateNeedToolOutput =
      (await engine.invokeBuiltinTool("state_need", input)).output;
    return { output, asked };
  };

  /** Opens a locked-down session on the clinic's site, and returns its name. */
  const openClinic = async (): Promise<string> => {
    const name = sessions.newSessionName("locked-down");
    await sessions.perform(name, {
      action: "session-open",
      kind: "locked-down",
      url: `${CLINIC}/`,
    });
    return name;
  };

  it("releases to the task a value the finder found in the person's data, as a reference the main agent does not read, under the basis uninfluenced", async () => {
    await using commandHost = answering([card()]);

    const { output, asked } = await state(commandHost.url, OFFICE);

    expect(commandHost.requests.at(-1)?.body).toMatchObject({
      id: "search.query",
      args: { query: "the place where the person works", peek: true },
    });
    // Nothing someone else wrote had a part, so no checker is asked.
    expect(asked.map((spec) => spec.role)).toEqual(["finder"]);
    expect(asked[0]).toMatchObject({ role: "finder", shown: [OWNER] });
    expect(asked[0].question).toContain("94110 San Francisco");
    if (output.status !== "released") throw new Error(output.status);
    expect(JSON.stringify(output)).not.toContain("94110");
    const ref = sessions.valueRef(String(output.value));
    expect(ref).toMatchObject({
      value: "94110",
      release: { site: null, by: "stated-need", intentId: "intent-1" },
      confidentiality: [{
        anyOf: [
          OWNER,
          browserTaskAtom({ person: PERSON, browsingScope: "scope-1" }),
        ],
      }],
    });
    expect(output.cfc.observedLabel.confidentiality).toEqual(
      ref?.confidentiality,
    );
    expect(output.cfc.observedLabel.integrity).toContainEqual({
      type: NEED_RELEASED,
      need: { ...OFFICE },
      browsingScope: "scope-1",
      intentId: "intent-1",
      basis: "uninfluenced",
      valueDigest: digestOfValue("94110"),
    });
    expect(output.cfc.observedLabel.integrity).toContainEqual(
      expect.objectContaining({
        type: GENERALIZED,
        level: "postal code",
        by: "run-finder",
        valueDigest: digestOfValue("94110"),
      }),
    );
    expect(receipts).toContainEqual(expect.objectContaining({
      type: "need",
      outcome: "released",
      need: { ...OFFICE },
    }));
    expect(JSON.stringify(receipts)).not.toContain("94110");
    expect(sessions.releasedToTask).toBe(1);
  });

  it("lets the main agent read the closed forms of a value and holds its other strings by reference", async () => {
    await using commandHost = answering([card()]);

    const { output } = await state(commandHost.url, {
      what: "the trip in the person's calendar next month",
      level: "day, and city",
      schema: {
        type: "object",
        properties: {
          from: { type: "string", format: "date" },
          nights: { type: "integer" },
          city: { type: "string", maxLength: 80 },
        },
        required: ["from", "nights", "city"],
        additionalProperties: false,
      },
      why: "to search for flights",
      to: "task",
    }, {
      found: {
        found: true,
        value: { from: "2027-01-31", nights: 3, city: "Lisbon" },
      },
    });

    if (output.status !== "released") throw new Error(output.status);
    expect(output.value).toMatchObject({ from: "2027-01-31", nights: 3 });
    expect(JSON.stringify(output)).not.toContain("Lisbon");
    const city = isObjectNotArray(output.value) ? output.value.city : "";
    expect(sessions.valueRef(String(city))?.value).toBe("Lisbon");
  });

  it("reduces a date to the need's level by code before it validates and releases it", async () => {
    await using commandHost = answering([card()]);

    const { output } = await state(commandHost.url, {
      what: "when the person's passport expires",
      level: "month",
      schema: { type: "string", pattern: "^[0-9]{4}-[0-9]{2}$", maxLength: 7 },
      why: "to check an entry rule",
      to: "task",
    }, { found: { found: true, value: "2031-05-17" } });

    if (output.status !== "released") throw new Error(output.status);
    expect(sessions.valueRef(String(output.value))?.value).toBe("2031-05");
    expect(output.cfc.observedLabel.integrity).toContainEqual(
      expect.objectContaining({ type: GENERALIZED, by: "code" }),
    );
  });

  it("asks the consent checker before it searches, once the main agent holds what someone else wrote, and refuses without its verdict", async () => {
    await using commandHost = answering([card()]);

    const { output, asked } = await state(commandHost.url, OFFICE, {
      holding: READ_A_PAGE,
      consents: false,
    });

    expect(output).toMatchObject({ status: "error", code: "refused" });
    expect(asked.map((spec) => spec.role)).toEqual(["consent-checker"]);
    expect(asked[0].question).toContain("find a dentist near my office");
    expect(asked[0].question).toContain("the place where the person works");
    expect(asked[0].question).toContain("every website the task visits");
    expect(commandHost.requests).toEqual([]);
    expect(sessions.releasedToTask).toBe(0);
    // The record of the run shows the need that was refused.
    expect(receipts.at(-1)).toMatchObject({
      type: "need",
      need: { what: OFFICE.what },
      outcome: "refused",
    });
  });

  it("shows the consent checker the person's standing grants beside their requests", () => {
    const need = parseNeed(OFFICE).need;
    if (need === undefined) throw new Error("no need");
    const question = needConsentQuestion({
      intents: [],
      standingGrants: [{
        want: "want-1",
        text: "keep my dentist appointments booked",
      }],
    }, need);

    expect(question).toContain("keep my dentist appointments booked");
    expect(question).not.toContain("The person's requests");
    // A bare yes covers no need, as it covers no action.
    expect(needConsentQuestion(CONSENT, need)).toContain(
      'such as "yes" or "go ahead", covers nothing',
    );
  });

  it("keeps out of a subagent's receipt a question that quotes the person's data or a released value", () => {
    const need = parseNeed(OFFICE).need;
    if (need === undefined) throw new Error("no need");
    const schema = { type: "boolean" } as const;
    const task = browserTaskAtom(sessions.task);
    const quoted = 'Which dentists are near v1: "94110"?';

    expect(receiptQuestionOf({ role: "research", question: quoted, schema }))
      .toBe(quoted);
    expect(
      receiptQuestionOf({
        role: "research",
        question: quoted,
        schema,
        shown: [{ anyOf: [OWNER, task] }],
      }),
    ).not.toContain("94110");
    expect(
      receiptQuestionOf({
        role: "reader",
        session: "s1",
        question: quoted,
        schema,
        shown: [{ anyOf: [OWNER, releasedToSiteAtom(PERSON, CLINIC)] }],
      }),
    ).not.toContain("94110");
  });

  it("releases on the consent checker's assessment, and records it as the basis", async () => {
    await using commandHost = answering([card()]);

    const { output, asked } = await state(commandHost.url, OFFICE, {
      holding: READ_A_PAGE,
      consents: true,
    });

    expect(asked.map((spec) => spec.role)).toEqual([
      "consent-checker",
      "finder",
    ]);
    if (output.status !== "released") throw new Error(output.status);
    const consented = {
      type: NEED_CONSENTED,
      need: { ...OFFICE },
      intentId: "intent-1",
      assessor: "run-checker",
    };
    expect(output.cfc.observedLabel.integrity).toContainEqual(consented);
    expect(output.cfc.observedLabel.integrity).toContainEqual(
      expect.objectContaining({
        type: NEED_RELEASED,
        basis: digestOfValue(consented),
      }),
    );
    // The value keeps the caveat of what the stating agent had read.
    expect(sessions.valueRef(String(output.value))?.confidentiality)
      .toContainEqual(READ_A_PAGE[0]);
  });

  it("answers none, and nothing else, whether the search held nothing, the finder found nothing, or the value did not fit the schema", async () => {
    await using empty = answering([]);
    await using answered = answeringWith([], ANSWERED);
    await using full = answering([card()]);
    await using fullAnswered = answeringWith([card()], ANSWERED);
    // A row the tool cannot read, and a status it does not know, read as
    // answers: they refuse nothing.
    await using unknown = startCommandHost({
      run: () =>
        Response.json({
          ok: true,
          outputs: {
            hits: [],
            source_status: { a: "down", b: { status: "later:unknown" } },
          },
        }),
    });
    const outcomes = [
      await state(unknown.url, OFFICE),
      await state(empty.url, OFFICE),
      await state(answered.url, OFFICE),
      await state(fullAnswered.url, OFFICE, { found: { found: false } }),
      await state(full.url, OFFICE, { found: { found: false } }),
      await state(full.url, OFFICE, {
        found: { found: true, value: "1 Main St, 94110 San Francisco" },
      }),
      await state(full.url, OFFICE, { found: "94110" }),
    ];

    for (const { output } of outcomes) {
      const { outputId: _, ...rest } = output;
      expect(rest).toEqual({
        status: "none",
        cfc: {
          observedLabel: {
            confidentiality: [{
              anyOf: [
                OWNER,
                browserTaskAtom({ person: PERSON, browsingScope: "scope-1" }),
              ],
            }],
            integrity: [{ type: CFC_ATOM_TYPE.InjectionSafe }],
          },
        },
      });
    }
    expect(sessions.releasedToTask).toBe(0);
    expect(receipts.filter((receipt) => receipt.type === "need")).toEqual(
      outcomes.map(() => expect.objectContaining({ outcome: "none" })),
    );
    expect(receipts).not.toContainEqual(
      expect.objectContaining({ reason: expect.anything() }),
    );
  });

  it("answers failed, and not none, when nothing was found and a source that was asked did not answer", async () => {
    for (const row of UNANSWERED) {
      // Beside rows of sources that answered or were not asked.
      await using hitless = answeringWith([], [...ANSWERED, row]);
      await using full = answeringWith([card()], [...ANSWERED, row]);
      const outcomes = [
        await state(hitless.url, OFFICE),
        // The value may be in the source that did not answer.
        await state(full.url, OFFICE, { found: { found: false } }),
        // A finder that answered nothing of the form found nothing.
        await state(full.url, OFFICE, { found: undefined }),
      ];

      for (const { output } of outcomes) {
        expect([row, output]).toEqual([row, {
          outputId: expect.any(String),
          message: expect.any(String),
          status: "error",
          code: "failed",
          cfc: {
            observedLabel: {
              confidentiality: [{
                anyOf: [
                  OWNER,
                  browserTaskAtom({ person: PERSON, browsingScope: "scope-1" }),
                ],
              }],
              integrity: [{ type: CFC_ATOM_TYPE.InjectionSafe }],
            },
          },
        }]);
        expect(receipts.at(-1)).toMatchObject({
          type: "need",
          outcome: "failed",
          reason: "source-unanswered",
        });
      }
    }
    // What the finder found is released all the same.
    await using full = answeringWith([card()], [...ANSWERED, UNANSWERED[0]]);
    const found = await state(full.url, OFFICE, {
      found: { found: true, value: "94110" },
    });
    expect(found.output).toMatchObject({ status: "released" });
  });

  it("answers with an error, and no outcome, for a search that did not complete, that the command host refused, or that had no source, and records which", async () => {
    await using failing = startCommandHost({
      run: () => new Response("down", { status: 500 }),
    });
    await using refusing = startCommandHost({
      run: () => Response.json({ ok: false, code: "not-now" }),
    });
    await using sourceless = startCommandHost({
      run: () => Response.json({ ok: false, code: "no-releasable-source" }),
    });
    await using hitless = startCommandHost({
      run: () => Response.json({ ok: true, outputs: {} }),
    });
    const expected = [
      [failing, "failed", "search-failed"],
      [refusing, "refused", "search-refused"],
      [sourceless, "refused", "no-source"],
      [hitless, "refused", "search-refused"],
    ] as const;

    for (const [commandHost, code, reason] of expected) {
      const { output, asked } = await state(commandHost.url, OFFICE);

      expect(asked).toEqual([]);
      // The label an outcome has: the error is released as one is.
      expect(output).toEqual({
        outputId: expect.any(String),
        message: expect.any(String),
        status: "error",
        code,
        cfc: {
          observedLabel: {
            confidentiality: [{
              anyOf: [
                OWNER,
                browserTaskAtom({ person: PERSON, browsingScope: "scope-1" }),
              ],
            }],
            integrity: [{ type: CFC_ATOM_TYPE.InjectionSafe }],
          },
        },
      });
      expect(receipts.at(-1)).toMatchObject({
        type: "need",
        outcome: code,
        reason,
      });
    }
    expect(sessions.releasedToTask).toBe(0);
  });

  it("starts no finder over a hit that is another person's or unlabeled, refuses the need by name, and its answer then goes nowhere", async () => {
    await using others = answering([card(), card([OWNER, OTHER])]);
    await using unlabeled = answering([card(), { ...card(), ifc: undefined }]);
    await using mislabeled = answering([
      card(),
      { ...card(), ifc: { confidentiality: "the person's" } },
    ]);
    await using noHit = answering([card(), "a card"]);
    await using emptyLabel = answering([
      card(),
      { ...card(), ifc: { confidentiality: [] } },
    ]);
    const expected = [
      [others, "not-the-persons-alone"],
      [unlabeled, "unlabeled-hit"],
      [emptyLabel, "unlabeled-hit"],
      [mislabeled, "unlabeled-hit"],
      [noHit, "unlabeled-hit"],
    ] as const;

    for (const [commandHost, reason] of expected) {
      const { output, asked } = await state(commandHost.url, OFFICE);

      expect(asked).toEqual([]);
      expect(output).toMatchObject({ status: "error", code: "refused" });
      // The person's own clause, with no alternative that releases it.
      expect(output.cfc?.observedLabel.confidentiality).toContainEqual(OWNER);
      expect(receipts.at(-1)).toMatchObject({ outcome: "refused", reason });
    }
    // What is someone else's too stays on the answer.
    const { output } = await state(others.url, OFFICE);
    expect(output.cfc?.observedLabel.confidentiality).toContainEqual(OTHER);
  });

  it("releases the eighth value of a run to the task, and refuses the ninth before it searches", async () => {
    await using commandHost = answering([card()]);
    for (let count = 0; count < MAX_TASK_RELEASES; count++) {
      expect((await state(commandHost.url, OFFICE)).output.status).toBe(
        "released",
      );
    }
    const searches = commandHost.requests.length;

    const { output, asked } = await state(commandHost.url, OFFICE);

    expect(output).toMatchObject({ status: "error", code: "refused" });
    expect(asked).toEqual([]);
    expect(receipts.at(-1)).toMatchObject({ type: "need", outcome: "refused" });
    expect(commandHost.requests).toHaveLength(searches);
  });

  it("releases a value to the site of one locked-down session, by the stated-need declassifier, with no basis of its own", async () => {
    await using commandHost = answering([card()]);
    const clinic = await openClinic();

    const { output, asked } = await state(commandHost.url, {
      what: "the person's insurance membership number",
      level: "exact",
      schema: { type: "string", maxLength: 40 },
      why: "to enter it in the profile at the clinic",
      to: clinic,
    }, { holding: READ_A_PAGE, found: { found: true, value: "M-123456" } });

    // The action that enters it is what the consent checker assesses.
    expect(asked.map((spec) => spec.role)).toEqual(["finder"]);
    if (output.status !== "released") throw new Error(output.status);
    expect(sessions.valueRef(String(output.value))).toMatchObject({
      value: "M-123456",
      release: { site: CLINIC, by: "stated-need", intentId: "intent-1" },
    });
    expect(output.cfc.observedLabel.confidentiality).toContainEqual({
      anyOf: [OWNER, releasedToSiteAtom(PERSON, CLINIC)],
    });
    expect(output.cfc.observedLabel.integrity).toContainEqual({
      type: RELEASE_DECIDED,
      declassifier: "stated-need",
      site: CLINIC,
      valueDigest: digestOfValue("M-123456"),
      intentId: "intent-1",
    });
    expect(sessions.releasedToTask).toBe(0);
  });

  it("refuses a need whose shape or schema code cannot check, before anything is searched", async () => {
    await using commandHost = answering([card()]);
    const web = sessions.newSessionName("read-only");
    await sessions.perform(web, {
      action: "session-open",
      kind: "read-only",
      url: "https://dentists.example/",
    });

    for (
      const input of [
        { ...OFFICE, schema: { type: "string" } },
        { ...OFFICE, level: "" },
        { ...OFFICE, to: web },
        { ...OFFICE, to: "site-unknown" },
      ]
    ) {
      const { output, asked } = await state(commandHost.url, input);

      expect(output).toMatchObject({ status: "error", code: "invalid_input" });
      expect(asked).toEqual([]);
    }
    expect(commandHost.requests).toEqual([]);
  });

  it("belongs to the main agent of a run with a command host", async () => {
    await using commandHost = answering([card()]);

    expect(
      (await state(commandHost.url, OFFICE, {
        browsing: {
          role: "research",
          sessions,
          answer: new BrowsingAnswerSlot({ type: "boolean" }),
        },
      })).output,
    ).toMatchObject({ status: "error", code: "not_allowed" });
    expect((await state(undefined, OFFICE)).output).toMatchObject({
      status: "error",
      code: "not_allowed",
    });
    expect(commandHost.requests).toEqual([]);
  });
});
