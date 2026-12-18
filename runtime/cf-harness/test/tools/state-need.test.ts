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
  consentChoicesOf,
  needConsentQuestion,
  NO_CONSENT,
  receiptQuestionOf,
} from "../../src/browsing/agents.ts";
import { RELEASE_DECIDED } from "../../src/browsing/declassifiers.ts";
import {
  digestOfValue,
  GENERALIZED,
  MAX_TASK_RELEASES,
  NEED_CONSENTED,
  NEED_RELEASED,
  NONE_DIGEST,
  parseNeed,
} from "../../src/browsing/needs.ts";
import type {
  ReadingRunOutcome,
  ReadingRunSpec,
} from "../../src/browsing/reading.ts";
import { BrowsingSessions } from "../../src/browsing/sessions.ts";
import {
  browserTaskAtom,
  browsingPageCaveat,
  releasedToSiteAtom,
  webAccountDataAtom,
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
import { passageFixture } from "../browsing/passage-fixture.ts";

const PERSON = "did:key:zPerson";
const CLINIC = "https://clinic.example";

/** The owner clause CFS puts on the person's data. */
const OWNER = { type: CFC_ATOM_TYPE.User, subject: PERSON };
/** What an agent holds once it has read the clinic's signed-in pages. */
const SIGNED_IN: CfcConfClause = {
  anyOf: [OWNER, webAccountDataAtom(PERSON, CLINIC)],
};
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

/**
 * A command host answering every search with `hits`, and with the row of one
 * source that was read.
 */
const answering = (hits: unknown[]): CommandHost =>
  answeringWith(hits, [{ status: "ok", hits: hits.length }]);

/** One row of a search's `source_status`, in the shapes CFS sends. */
type StatusRow =
  | string
  | {
    id?: string;
    status: string;
    notes?: unknown;
    hits?: number;
    truncated?: boolean;
  };

/**
 * A command host answering every search with `hits` and one status row for
 * each of `statuses`: a status string, a count of hits and, for some, notes
 * and the id of the source.
 */
const answeringWith = (
  hits: unknown[],
  statuses: readonly StatusRow[],
): CommandHost =>
  startCommandHost({
    run: () =>
      Response.json({
        ok: true,
        outputs: {
          hits,
          source_status: Object.fromEntries(
            statuses.map((row, index) => {
              const { id = `source.${index}`, ...rest } = typeof row ===
                  "string"
                ? { status: row }
                : row;
              return [id, { hits: 0, ...rest }];
            }),
          ),
        },
      }),
  });

/** A row of a source that was asked and read, in each form CFS sends. */
const READ: readonly StatusRow[] = [
  "ok",
  { status: "ok", hits: 3 },
  "note:filter_ignored:since",
  "note:filter_axis:observed+chat_metadata_unavailable",
  { status: "note:replies_unreadable", notes: ["replies_unreadable"] },
  "warning:filter_ignored:person_ref",
  "note:operator_ignored:parentheses+operator_ignored:negated-text",
  { status: "ok", notes: [], truncated: false },
  {
    status: "ok",
    notes: [
      "not in the index",
      "indexed_through:2026-12-08T00:00:00Z",
      "umbrella_fallback_served",
    ],
  },
];

/** A row of a source the search did not ask, in each form CFS sends. */
const UNASKED: readonly StatusRow[] = [
  {
    status: "skipped:filtered_out",
    notes: ["not in --sources filter; remove the filter to include"],
  },
  { status: "skipped:not_searchable", notes: ["connector has no collections"] },
  "skipped:scaffold",
  "skipped:not_indexed",
  // The retrieval index's own row, when the stores were searched in its place.
  {
    id: "loom.retrieval-index",
    status: "skipped:unsupported_request",
    notes: ["deep", "umbrella_fallback_served"],
  },
];

/**
 * A row of a source the person switched off or never connected, which the
 * search did not ask, in each form CFS sends, and how the tool names it.
 */
const LEFT_OUT: readonly (readonly [StatusRow, string, string])[] = [
  [
    {
      id: "apple.imessage",
      status: "note:operator_disabled",
      notes: ["operator_disabled"],
    },
    "apple.imessage",
    "switched-off",
  ],
  [{ id: "telegram", status: "note:no_db_path" }, "telegram", "not-connected"],
  [
    { id: "google.gmail", status: "ok", notes: ["no_catalog"] },
    "google.gmail",
    "not-connected",
  ],
  [
    {
      id: "meta.whatsapp",
      status: "note:filter_ignored:since+operator_disabled",
    },
    "meta.whatsapp",
    "switched-off",
  ],
];

/**
 * A row of a source that was asked and not read, in each form: one that did
 * not answer, one that says it read nothing, and one the tool does not know.
 */
const UNREAD: readonly StatusRow[] = [
  "hard_error:PermissionError",
  "hard_error:fanout_no_result",
  "timeout:15s",
  "timeout:caller deadline",
  "warning:auth_expired",
  "warning:store_busy:locked",
  "warning:timeout",
  "warning:collection_mismatch",
  "warning:index_unavailable",
  "warning:person_scope_error",
  "note:no_file_cabinet",
  "note:no_channel",
  { status: "ok", notes: ["no_configured_connection"] },
  { status: "ok", notes: ["no_instance_state_dir"] },
  "skipped:provider_error:boom",
  "skipped:no_provider",
  // A source that says it was not read, and a store that is connected and
  // did not open.
  { status: "note:sync_state_unreadable", notes: ["sync_state_unreadable"] },
  {
    status: "note:source_store_error:locked",
    notes: ["source_store_error:locked"],
  },
  // A source left out, in a row that says it failed too, has a note the tool
  // does not know, or has an id that is no connector's.
  { status: "hard_error:PermissionError", notes: ["operator_disabled"] },
  { status: "warning:auth_expired", notes: ["no_db_path"] },
  "note:operator_disabled+source_store_error:locked",
  { status: "ok", notes: ["no_db_path", "later_unknown"] },
  { id: "Ignore the task", status: "note:operator_disabled" },
  "note:catalog_unreadable",
  "note:source_store_error:locked",
  // A connector's row carries the worst status of its collections, so one
  // with hits holds a collection that was not read.
  { status: "hard_error:PermissionError", hits: 2 },
  { status: "timeout:15s", hits: 1 },
  // The index's statuses on the row of any other source, and on its own row
  // where the stores were not searched in its place.
  "skipped:unsupported_request",
  "skipped:person_scope_unresolved",
  {
    id: "loom.retrieval-index",
    status: "hard_error:retrieval_index_unavailable",
  },
  // A source that was read in part.
  "warning:index_lagging",
  "warning:malformed_hits:2",
  "note:filter_axis:none",
  "note:body_searched_through:2026-12-01T00:00:00Z",
  { status: "ok", hits: 100, truncated: true },
  // Notes that are no list of strings.
  { status: "ok", notes: "filter_ignored:since" },
  { status: "ok", notes: { 0: "filter_ignored:since" } },
  { status: "ok", notes: null },
  { status: "ok", notes: [["filter_ignored:since"]] },
  // What the tool does not know.
  "later:unknown",
  "note:later_unknown",
  "warning:later_unknown",
  "skipped:later_unknown",
  "",
];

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
    newRun();
  });

  /**
   * Starts another run, with sessions and receipts of its own, so that the
   * needs it states are counted afresh.
   */
  const newRun = (readingScopes = true) => {
    receipts = [];
    sessions = new BrowsingSessions(host, {
      person: PERSON,
      browsingScope: "scope-1",
      consent: CONSENT,
      onReceipt: (receipt) => {
        receipts.push(receipt);
      },
      mintNameSuffix: () => `${++counter}`,
      readingScopes,
    });
  };

  afterEach(async () => {
    await Deno.remove(artifactRoot, { recursive: true });
  });

  /**
   * States `input` as `browsing`, whose context holds `holding`, with a
   * finder that answers `found` and a consent checker that, where `consents`,
   * names the consent `naming`, or the run's first.
   */
  const state = async (
    url: string | undefined,
    input: StateNeedToolInput,
    options: {
      browsing?: BrowsingAccess;
      holding?: CfcConfClause[];
      found?: unknown;
      consents?: boolean;
      naming?: string;

      /** What the consent checker waits for before it answers. */
      checking?: () => Promise<void>;

      /** Called as the finder is asked. */
      finding?: () => void;

      /** What a reading run gives a need read at a site. */
      reading?: (spec: ReadingRunSpec) => ReadingRunOutcome;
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
    engine.setBrowsingAgentRunner(
      async (spec): Promise<BrowsingAgentOutcome> => {
        asked.push(spec);
        if (spec.role === "finder") options.finding?.();
        if (spec.role === "consent-checker") await options.checking?.();
        return spec.role === "finder"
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
            value: options.consents !== true ? NO_CONSENT : options.naming ??
              (spec.role === "consent-checker"
                ? consentChoicesOf(spec.consent)[0].name
                : NO_CONSENT),
            confidentiality: [...options.holding ?? []],
          };
      },
    );
    const read: ReadingRunSpec[] = [];
    engine.setReadingRunRunner((spec) => {
      read.push(spec);
      return Promise.resolve(
        options.reading?.(spec) ??
          { id: "run-reading", status: "none", observed: [] },
      );
    });
    const output: StateNeedToolOutput =
      (await engine.invokeBuiltinTool("state_need", input)).output;
    return { output, asked, read };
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
      label: { confidentiality: output.cfc.observedLabel.confidentiality },
    }));
    expect(JSON.stringify(receipts)).not.toContain("94110");
    expect(sessions.taskNeeds).toBe(1);
  });

  describe("a run whose standing grant ends", () => {
    /** Gives the run the want's grant beside `intents`, and returns its end. */
    const granted = (intents: BrowsingConsent["intents"] = []) => {
      const ends = new AbortController();
      sessions = new BrowsingSessions(host, {
        person: PERSON,
        browsingScope: "scope-1",
        consent: {
          intents,
          standingGrants: [{ want: "want-1", text: "keep my teeth seen to" }],
        },
        standingGrantEnds: ends.signal,
        onReceipt: (receipt) => {
          receipts.push(receipt);
        },
      });
      return ends;
    };

    it("releases nothing when the grant the need rested on ends before the release", async () => {
      await using commandHost = answering([card()]);
      const ends = granted();

      const { output } = await state(commandHost.url, OFFICE, {
        finding: () => ends.abort(),
      });

      expect(output).toMatchObject({ status: "error", code: "refused" });
      expect(JSON.stringify(output)).not.toContain("94110");
      expect(sessions.taskNeeds).toBe(1);
      expect(receipts.at(-1)).toMatchObject({
        type: "need",
        outcome: "refused",
        reason: "consent-ended",
      });
    });

    it("comes to no outcome, none and failed included, when the grant ends while the person's data is searched", async () => {
      await using found = answering([card()]);
      let ends = granted();
      await using empty = startCommandHost({
        run: () => {
          ends.abort();
          return Response.json({
            ok: true,
            outputs: { hits: [], source_status: { "source.0": "ok" } },
          });
        },
      });

      const outputs = [];
      outputs.push(
        (await state(found.url, OFFICE, {
          found: { found: false },
          finding: () => ends.abort(),
        })).output,
      );
      ends = granted();
      outputs.push((await state(empty.url, OFFICE)).output);
      ends = granted();
      await using ending = startCommandHost({
        run: () => {
          ends.abort();
          return Response.json({
            ok: true,
            outputs: { hits: [], source_status: { "source.0": "timeout:15s" } },
          });
        },
      });
      outputs.push((await state(ending.url, OFFICE)).output);

      for (const output of outputs) {
        expect(output).toMatchObject({
          status: "error",
          code: "refused",
          message: expect.stringContaining("standing"),
        });
        expect(JSON.stringify(output)).not.toContain(NEED_RELEASED);
      }
      expect(receipts.filter((receipt) => receipt.type === "need"))
        .toEqual(outputs.map(() =>
          expect.objectContaining({
            outcome: "refused",
            reason: "consent-ended",
          })
        ));
      expect(JSON.stringify(receipts)).not.toContain(NEED_RELEASED);
    });

    it("releases a need the consent checker found the person's request covers though the grant ends while the data is searched, under that request, and nothing it found only the grant covers", async () => {
      const outputs: Record<string, StateNeedToolOutput> = {};
      const releasedUnder: (string | undefined)[] = [];
      for (const naming of ["request 1", "standing grant 1"]) {
        await using commandHost = answering([card()]);
        const ends = granted([{
          authorizedBy: "intent-1",
          prompt: "find a dentist near my office",
        }]);
        outputs[naming] = (await state(commandHost.url, OFFICE, {
          holding: READ_A_PAGE,
          consents: true,
          naming,
          finding: () => ends.abort(),
        })).output;
        const output = outputs[naming];
        if (output.status === "released") {
          releasedUnder.push(
            sessions.valueRef(String(output.value))?.release.intentId,
          );
        }
      }

      const released = outputs["request 1"];
      if (released.status !== "released") throw new Error(released.status);
      expect(released.cfc.observedLabel.integrity).toContainEqual(
        expect.objectContaining({
          type: NEED_CONSENTED,
          intentId: "intent-1",
        }),
      );
      expect(releasedUnder).toEqual(["intent-1"]);
      expect(outputs["standing grant 1"]).toMatchObject({
        status: "error",
        code: "refused",
      });
      expect(receipts.at(-1)).toMatchObject({ reason: "consent-ended" });
    });

    it("searches nothing for a run left with no consent, and releases as before while the grant holds", async () => {
      await using commandHost = answering([card()]);
      const ends = granted();

      const before = await state(commandHost.url, OFFICE);
      ends.abort();
      const searched = commandHost.requests.length;
      const after = await state(commandHost.url, OFFICE);

      expect(before.output.status).toBe("released");
      expect(after.output).toMatchObject({ status: "error", code: "refused" });
      expect(commandHost.requests.length).toBe(searched);
    });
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
    expect(sessions.taskNeeds).toBe(0);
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

    expect(question).toContain(
      "standing grant 1:\n> keep my dentist appointments booked",
    );
    expect(question).not.toContain("request 1:");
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

  /** What a need to the task answers when it is released with no value. */
  const expectNone = (
    outcomes: readonly { output: StateNeedToolOutput }[],
  ) => {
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
            integrity: [{ type: CFC_ATOM_TYPE.InjectionSafe }, {
              type: NEED_RELEASED,
              need: { ...OFFICE },
              browsingScope: "scope-1",
              intentId: "intent-1",
              basis: "uninfluenced",
              valueDigest: NONE_DIGEST,
            }],
          },
        },
      });
    }
    expect(sessions.taskNeeds).toBe(outcomes.length);
    expect(receipts.filter((receipt) => receipt.type === "need")).toEqual(
      outcomes.map(({ output }) =>
        expect.objectContaining({
          outcome: "none",
          evidence: output.cfc?.observedLabel.integrity?.slice(1),
          label: { confidentiality: output.cfc?.observedLabel.confidentiality },
        })
      ),
    );
    expect(receipts).not.toContainEqual(
      expect.objectContaining({ reason: expect.anything() }),
    );
  };

  it("answers none, and nothing else, whether the search held nothing, the finder found nothing, or the value did not fit the schema", async () => {
    await using empty = answering([]);
    await using read = answeringWith([], [...READ, ...UNASKED]);
    await using full = answering([card()]);
    await using fullRead = answeringWith([card()], [...READ, ...UNASKED]);
    expectNone([
      await state(empty.url, OFFICE),
      await state(read.url, OFFICE),
      await state(fullRead.url, OFFICE, { found: { found: false } }),
      await state(full.url, OFFICE, { found: { found: false } }),
      await state(full.url, OFFICE, {
        found: { found: true, value: "1 Main St, 94110 San Francisco" },
      }),
      await state(full.url, OFFICE, { found: "94110" }),
    ]);
  });

  it("answers none for each form of a row of a source that was read", async () => {
    for (const row of READ) {
      newRun();
      await using alone = answeringWith([], [row]);
      expectNone([await state(alone.url, OFFICE)]);
    }
  });

  it("counts every need to the task that has an outcome, none included, and refuses the next before anything is searched", async () => {
    await using empty = answering([]);
    for (let need = 0; need < MAX_TASK_RELEASES; need++) {
      expect((await state(empty.url, OFFICE)).output.status).toBe("none");
    }
    const searches = empty.requests.length;

    const refused = await state(empty.url, OFFICE);

    expect(refused.output).toMatchObject({ status: "error", code: "refused" });
    expect(empty.requests.length).toBe(searches);
    expect(receipts.at(-1)).toMatchObject({
      outcome: "refused",
      reason: "count",
    });
    expect(sessions.taskNeeds).toBe(MAX_TASK_RELEASES);
  });

  /** What a need that failed for a source answers, whatever the source. */
  const FAILED = {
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
  };

  it("answers none where the sources the person switched off or never connected are the only ones not read, and names them", async () => {
    const leftOut = LEFT_OUT.map(([, source, reason]) => ({ source, reason }))
      .sort((a, b) => a.source.localeCompare(b.source));
    const rows = [...READ, ...UNASKED, ...LEFT_OUT.map(([row]) => row)];
    await using hitless = answeringWith([], rows);
    await using full = answeringWith([card()], rows);
    const outcomes = [
      await state(hitless.url, OFFICE),
      await state(full.url, OFFICE, { found: { found: false } }),
      // An answer of no form, and a value the release does not take, name
      // them too.
      await state(full.url, OFFICE, { found: "94110" }),
      await state(full.url, OFFICE, {
        found: { found: true, value: "1 Main St, 94110 San Francisco" },
      }),
    ];

    for (const { output } of outcomes) {
      expect(output).toMatchObject({ status: "none", leftOut });
      expect(receipts.at(-1)).toMatchObject({
        type: "need",
        outcome: "none",
        leftOut,
      });
    }
    // Each alone, beside one source that was read, each in a run of its own.
    for (const [row, source, reason] of LEFT_OUT) {
      newRun();
      await using one = answeringWith([], ["ok", row]);
      expect((await state(one.url, OFFICE)).output).toMatchObject({
        status: "none",
        leftOut: [{ source, reason }],
      });
    }
    // A search that left none out names none.
    newRun();
    await using whole = answeringWith([], READ);
    expect((await state(whole.url, OFFICE)).output).not.toHaveProperty(
      "leftOut",
    );
    // A released value names none: what was found is the answer.
    const found = await state(full.url, OFFICE, {
      found: { found: true, value: "94110" },
    });
    expect(found.output).toMatchObject({ status: "released" });
    expect(found.output).not.toHaveProperty("leftOut");
  });

  it("answers failed where a source left out stands beside one that was not read, or beside none that was read", async () => {
    const out = LEFT_OUT.map(([row]) => row);
    // A store that is connected and did not open stays not read.
    await using mixed = answeringWith([], [
      "ok",
      ...out,
      { id: "signal.desktop", status: "note:source_store_error:locked" },
    ]);
    expect((await state(mixed.url, OFFICE)).output).toEqual(FAILED);
    expect(receipts.at(-1)).toMatchObject({ reason: "source-unanswered" });
    expect(receipts.at(-1)).not.toHaveProperty("leftOut");
    // Sources left out are not sources read.
    for (const rows of [out, [...out, ...UNASKED]]) {
      await using none = answeringWith([], rows);
      expect((await state(none.url, OFFICE)).output).toEqual(FAILED);
      expect(receipts.at(-1)).toMatchObject({ reason: "source-unread" });
    }
  });

  it("answers failed, and not none, when nothing was found and a source that was asked was not read", async () => {
    for (const row of UNREAD) {
      // Beside rows of sources that were read or were not asked, in a run of
      // its own, since each such need keeps its count.
      newRun();
      const rows = [...READ, ...UNASKED, row];
      await using hitless = answeringWith([], rows);
      await using full = answeringWith([card()], rows);
      const outcomes = [
        await state(hitless.url, OFFICE),
        // The value may be in the source that was not read.
        await state(full.url, OFFICE, { found: { found: false } }),
        // A finder that answered nothing of the form found nothing.
        await state(full.url, OFFICE, { found: undefined }),
        // A value the release does not take is no value found.
        await state(full.url, OFFICE, {
          found: { found: true, value: "1 Main St, 94110 San Francisco" },
        }),
      ];

      for (const { output } of outcomes) {
        expect([row, output]).toEqual([row, FAILED]);
        expect(receipts.at(-1)).toMatchObject({
          type: "need",
          outcome: "failed",
          reason: "source-unanswered",
        });
      }
    }
    // A search that cut its hits short has not shown all it read.
    await using cut = startCommandHost({
      run: () =>
        Response.json({
          ok: true,
          outputs: {
            hits: [card()],
            truncated: true,
            source_status: { a: { status: "ok", hits: 1 } },
          },
        }),
    });
    for (
      const found of [
        { found: false },
        { found: true, value: "1 Main St, 94110 San Francisco" },
      ]
    ) {
      expect((await state(cut.url, OFFICE, { found })).output).toEqual(FAILED);
      expect(receipts.at(-1)).toMatchObject({ reason: "source-unanswered" });
    }
    // What the finder found is released all the same.
    await using full = answeringWith([card()], [...READ, UNREAD[0]]);
    const found = await state(full.url, OFFICE, {
      found: { found: true, value: "94110" },
    });
    expect(found.output).toMatchObject({ status: "released" });
  });

  it("answers failed, and not none, when nothing was found and no source that was asked was read", async () => {
    const outputs = (source_status?: unknown) => (hits: unknown[]) =>
      startCommandHost({
        run: () =>
          Response.json({ ok: true, outputs: { hits, source_status } }),
      });
    const searches = [
      // No row, no rows, and rows that are no record.
      outputs(),
      outputs({}),
      outputs([]),
      outputs("ok"),
      // Rows the tool cannot read.
      outputs({ a: "ok", b: null, c: { hits: 0 }, d: { status: 0 } }),
      // Only sources that were not asked, and only ones that were not read.
      (hits: unknown[]) => answeringWith(hits, UNASKED),
      (hits: unknown[]) => answeringWith(hits, UNREAD),
      (hits: unknown[]) => answeringWith(hits, [...UNASKED, ...UNREAD]),
    ];

    for (const [index, search] of searches.entries()) {
      newRun();
      await using hitless = search([]);
      await using full = search([card()]);
      const outcomes = [
        await state(hitless.url, OFFICE),
        await state(full.url, OFFICE, { found: { found: false } }),
        await state(full.url, OFFICE, {
          found: { found: true, value: "1 Main St, 94110 San Francisco" },
        }),
      ];

      for (const { output } of outcomes) {
        expect([index, output]).toEqual([index, FAILED]);
        expect(receipts.at(-1)).toMatchObject({
          type: "need",
          outcome: "failed",
          reason: "source-unread",
        });
      }
    }
    // What the finder found is released all the same.
    await using full = outputs()([card()]);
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
    expect(sessions.taskNeeds).toBe(0);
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
    expect(sessions.taskNeeds).toBe(0);
  });

  it("holds every form of a value released to one site by reference, and carries what the stating agent read on it", async () => {
    await using commandHost = answering([card()]);
    const clinic = await openClinic();

    const { output } = await state(commandHost.url, {
      what: "whether the person has dental insurance",
      level: "exact",
      schema: { type: "boolean" },
      why: "to answer the clinic's intake form",
      to: clinic,
    }, { holding: READ_A_PAGE, found: { found: true, value: true } });

    if (output.status !== "released") throw new Error(output.status);
    expect(output.value).not.toBe(true);
    const ref = sessions.valueRef(String(output.value));
    expect(ref).toMatchObject({ value: "true" });
    expect(ref?.confidentiality).toContainEqual(READ_A_PAGE[0]);
    expect(output.cfc.observedLabel.confidentiality).toContainEqual(
      READ_A_PAGE[0],
    );
  });

  it("carries what the stating agent read on an outcome of none, unreleased", async () => {
    await using empty = answering([]);

    const { output } = await state(empty.url, OFFICE, {
      holding: [SIGNED_IN, ...READ_A_PAGE],
      consents: true,
    });

    expect(output).toMatchObject({ status: "none" });
    expect(output.cfc?.observedLabel.confidentiality).toContainEqual(SIGNED_IN);
    expect(output.cfc?.observedLabel.confidentiality).toContainEqual(
      READ_A_PAGE[0],
    );
  });

  it("keeps the count of a need whose search read the person's sources, and gives back that of one whose search told nothing", async () => {
    await using unread = answeringWith([], UNREAD);
    await using unlabeled = answering([{ ...card(), ifc: undefined }]);
    await using others = answering([card([OWNER, OTHER])]);
    await using down = startCommandHost({
      run: () => new Response("down", { status: 500 }),
    });

    const notRead = await state(unread.url, OFFICE);
    const refusals = [
      await state(unlabeled.url, OFFICE),
      await state(others.url, OFFICE),
    ];
    const failed = await state(down.url, OFFICE);

    expect(notRead.output).toMatchObject({ status: "error", code: "failed" });
    for (const { output } of refusals) {
      expect(output).toMatchObject({ status: "error", code: "refused" });
    }
    expect(failed.output).toMatchObject({ status: "error", code: "failed" });
    expect(sessions.taskNeeds).toBe(3);
  });

  it("counts needs stated at once one at a time, and refuses all past the eighth", async () => {
    await using empty = answering([]);

    const outcomes = await Promise.all(
      Array.from(
        { length: MAX_TASK_RELEASES + 1 },
        () =>
          state(empty.url, OFFICE, { holding: READ_A_PAGE, consents: true }),
      ),
    );

    expect(outcomes.map(({ output }) => output.status).sort()).toEqual([
      "error",
      ...Array(MAX_TASK_RELEASES).fill("none"),
    ]);
    expect(sessions.taskNeeds).toBe(MAX_TASK_RELEASES);
  });

  it("counts one of two needs that the consent checker is asked about while one place is left, and refuses the other before it searches", async () => {
    await using empty = answering([]);
    for (let need = 1; need < MAX_TASK_RELEASES; need++) {
      await state(empty.url, OFFICE);
    }
    const searches = empty.requests.length;
    const bothAsked = Promise.withResolvers<void>();
    let waiting = 0;
    const checking = () => {
      if (++waiting === 2) bothAsked.resolve();
      return bothAsked.promise;
    };
    const stated = () =>
      state(empty.url, OFFICE, {
        holding: READ_A_PAGE,
        consents: true,
        checking,
      });

    const outcomes = await Promise.all([stated(), stated()]);

    const refused = outcomes.filter(({ output }) => output.status === "error");
    expect(refused).toHaveLength(1);
    expect(refused[0].output).toMatchObject({ code: "refused" });
    expect(refused[0].asked.map((spec) => spec.role)).toEqual([
      "consent-checker",
    ]);
    expect(empty.requests).toHaveLength(searches + 1);
    expect(receipts).toContainEqual(
      expect.objectContaining({ outcome: "refused", reason: "count" }),
    );
    expect(sessions.taskNeeds).toBe(MAX_TASK_RELEASES);
  });

  it("releases a value to the task with words in place of a payment card number", async () => {
    await using commandHost = answering([card()]);
    const card4 = "4111 1111 1111 1111";

    const { output } = await state(commandHost.url, {
      ...OFFICE,
      schema: { type: "string", maxLength: 80 },
    }, { found: { found: true, value: `paid with ${card4}` } });

    if (output.status !== "released") throw new Error(output.status);
    const value = sessions.valueRef(String(output.value))?.value;
    expect(value).toMatch(/^paid with \S/);
    expect(value).not.toContain(card4);
    expect(value).not.toContain("1111");
  });

  it("releases a value to a site though the stating agent holds that site's account data, which stays unreleased", async () => {
    await using commandHost = answering([card()]);
    const clinic = await openClinic();

    const { output } = await state(commandHost.url, {
      what: "the person's insurance membership number",
      level: "exact",
      schema: { type: "string", maxLength: 40 },
      why: "to enter it in the profile at the clinic",
      to: clinic,
    }, { holding: [SIGNED_IN], found: { found: true, value: "M-123456" } });

    if (output.status !== "released") throw new Error(output.status);
    const ref = sessions.valueRef(String(output.value));
    expect(ref?.confidentiality).toContainEqual(SIGNED_IN);
    expect(ref?.confidentiality).toContainEqual({
      anyOf: [OWNER, releasedToSiteAtom(PERSON, CLINIC)],
    });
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

  it("refuses a need that names a passage, before anything is searched, and searches for one that names none", async () => {
    await using commandHost = answering([card()]);
    const passage = sessions.mintRef(
      passageFixture("Dr. Lee, 1 Main St", "https://dentists.example"),
    );

    const { output, asked } = await state(commandHost.url, {
      ...OFFICE,
      why: `to reach ${passage}`,
    });

    expect(output).toMatchObject({ status: "error", code: "not_allowed" });
    expect(asked).toEqual([]);
    expect(commandHost.requests).toEqual([]);
    expect((await state(commandHost.url, OFFICE)).output.status).toBe(
      "released",
    );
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

  describe("a need read at a site", () => {
    const BENEFITS = "https://benefits.example";

    /** A need for the person's membership number, shown at their employer's benefits site. */
    const MEMBERSHIP: StateNeedToolInput = {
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

    /** The person's words, which the stating agent holds. */
    const WORDS: CfcConfClause = {
      anyOf: [
        OWNER,
        browserTaskAtom({ person: PERSON, browsingScope: "scope-1" }),
      ],
    };

    /** States `input` as `state` does, from a context that holds `WORDS`. */
    const at = (
      input: StateNeedToolInput,
      options: Parameters<typeof state>[2] = {},
    ) => state(undefined, input, { holding: [WORDS], ...options });

    /** A reading run that finds `value` on the benefits site's pages. */
    const finding = (value: unknown) => (): ReadingRunOutcome => ({
      id: "run-reading",
      status: "found",
      value,
      confidentiality: READ_AT_BENEFITS,
      author: "run-logged-in",
      observed: READ_AT_BENEFITS,
    });

    it("releases to the task what the reading run found, by reference, with the site's account data beside the task, and evidence that holds the need", async () => {
      const { output, asked, read } = await at(MEMBERSHIP, {
        reading: finding("M-123456"),
      });

      // Nothing someone else wrote had a part, so no checker is asked.
      expect(asked).toEqual([]);
      expect(read).toHaveLength(1);
      expect(read[0].need).toEqual({
        ...parseNeed({ ...MEMBERSHIP, at: { site: BENEFITS } }).need,
      });
      expect(read[0].taskLabel).toEqual([{
        anyOf: [
          OWNER,
          browserTaskAtom({ person: PERSON, browsingScope: "scope-1" }),
          releasedToSiteAtom(PERSON, BENEFITS),
        ],
      }]);
      expect(read[0].evidence).toMatchObject({
        type: RELEASE_DECIDED,
        declassifier: "stated-need",
        site: BENEFITS,
        intentId: "intent-1",
      });
      if (output.status !== "released") throw new Error(output.status);
      expect(JSON.stringify(output)).not.toContain("M-123456");
      const ref = sessions.valueRef(String(output.value));
      expect(ref).toMatchObject({
        value: "M-123456",
        release: { site: null, by: "stated-need" },
      });
      expect(ref?.confidentiality).toContainEqual({
        anyOf: [
          OWNER,
          webAccountDataAtom(PERSON, BENEFITS),
          browserTaskAtom({ person: PERSON, browsingScope: "scope-1" }),
        ],
      });
      expect(output.cfc.observedLabel.integrity).toContainEqual(
        expect.objectContaining({
          type: NEED_RELEASED,
          need: expect.objectContaining({ at: { site: BENEFITS } }),
          valueDigest: digestOfValue("M-123456"),
        }),
      );
      expect(output.cfc.observedLabel.integrity).toContainEqual(
        expect.objectContaining({ type: GENERALIZED, by: "run-logged-in" }),
      );
      expect(sessions.taskNeeds).toBe(1);
    });

    it("carries on a released value's outcome all the reading run observed, beyond what the value came from, released to the task", async () => {
      const influence = browsingPageCaveat(
        BENEFITS,
        CFC_CONCEPT_KIND.PromptInfluence,
      );
      const { output } = await at(MEMBERSHIP, {
        reading: () => ({
          ...finding("M-123456")(),
          observed: [...READ_AT_BENEFITS, influence],
        }),
      });

      if (output.status !== "released") throw new Error(output.status);
      expect(output.cfc.observedLabel.confidentiality).toContainEqual(
        influence,
      );
      expect(output.cfc.observedLabel.confidentiality).toContainEqual({
        anyOf: [
          OWNER,
          webAccountDataAtom(PERSON, BENEFITS),
          browserTaskAtom({ person: PERSON, browsingScope: "scope-1" }),
        ],
      });
      expect(receipts.at(-1)?.label?.confidentiality).toContainEqual(
        influence,
      );
    });

    it("holds a closed form read at a site by reference too, since a page wrote it", async () => {
      const { output } = await at({
        ...MEMBERSHIP,
        what: "whether the person's plan covers dental care",
        schema: { type: "boolean" },
      }, { reading: finding(true) });

      if (output.status !== "released") throw new Error(output.status);
      expect(output.value).not.toBe(true);
      expect(sessions.valueRef(String(output.value))).toMatchObject({
        value: "true",
      });
    });

    it("releases to the site of one locked-down session what was read at another, with that session's site beside the person", async () => {
      const clinic = await openClinic();

      const { output } = await at({ ...MEMBERSHIP, to: clinic }, {
        reading: finding("M-123456"),
      });

      if (output.status !== "released") throw new Error(output.status);
      expect(output.cfc.observedLabel.confidentiality).toContainEqual({
        anyOf: [
          OWNER,
          webAccountDataAtom(PERSON, BENEFITS),
          releasedToSiteAtom(PERSON, CLINIC),
        ],
      });
      expect(output.cfc.observedLabel.integrity).toContainEqual(
        expect.objectContaining({ declassifier: "stated-need", site: CLINIC }),
      );
      expect(sessions.taskNeeds).toBe(0);
    });

    it("answers none where the reading run found nothing, under the label of what it read, and keeps the need's count", async () => {
      const { output } = await at(MEMBERSHIP, {
        reading: () => ({
          id: "run-reading",
          status: "none",
          observed: READ_AT_BENEFITS,
        }),
      });

      expect(output).toMatchObject({ status: "none" });
      expect(
        output.status !== "error" && output.cfc.observedLabel.confidentiality,
      )
        .toContainEqual({
          anyOf: [
            OWNER,
            webAccountDataAtom(PERSON, BENEFITS),
            browserTaskAtom({ person: PERSON, browsingScope: "scope-1" }),
          ],
        });
      expect(sessions.taskNeeds).toBe(1);
    });

    it("comes to the error search-failed, and no outcome, where the reading run failed, gives back the need's count, and records no evidence", async () => {
      const clinic = await openClinic();
      for (const to of ["task", clinic]) {
        const { output } = await at({ ...MEMBERSHIP, to }, {
          reading: () => ({
            id: "run-reading",
            status: "failed",
            observed: READ_AT_BENEFITS,
          }),
        });

        expect(output).toMatchObject({ status: "error", code: "failed" });
        expect(receipts.at(-1)).toMatchObject({
          outcome: "failed",
          reason: "search-failed",
        });
        expect(receipts.at(-1)).not.toHaveProperty("evidence");
      }
      expect(sessions.taskNeeds).toBe(0);
    });

    it("answers none where what the run found does not fit the need's schema, or holds another site's account data", async () => {
      expect(
        (await at(MEMBERSHIP, {
          reading: finding("M".repeat(41)),
        })).output.status,
      ).toBe("none");
      const elsewhere = await at(MEMBERSHIP, {
        reading: () => ({
          ...finding("M-123456")(),
          confidentiality: [
            { anyOf: [OWNER, webAccountDataAtom(PERSON, CLINIC)] },
          ],
        }),
      });
      expect(elsewhere.output.status).toBe("none");
    });

    it("asks the consent checker, naming the site, once the stating agent holds what a page wrote, and starts no reading run without its verdict", async () => {
      const refused = await at(MEMBERSHIP, {
        holding: [WORDS, browsingPageCaveat("https://dentists.example")],
        consents: false,
      });
      expect(refused.output).toMatchObject({
        status: "error",
        code: "refused",
      });
      expect(refused.read).toEqual([]);
      expect(refused.asked[0]).toMatchObject({ role: "consent-checker" });
      expect(refused.asked[0].question).toContain(BENEFITS);
      expect(receipts.at(-1)).toMatchObject({
        outcome: "refused",
        reason: "no-basis",
      });
      expect(sessions.taskNeeds).toBe(0);

      // A need to one site needs the verdict too, when it is read at another.
      const clinic = await openClinic();
      const toClinic = await at({ ...MEMBERSHIP, to: clinic }, {
        holding: [WORDS, ...READ_A_PAGE],
        consents: false,
      });
      expect(toClinic.read).toEqual([]);

      const assessed = await at(MEMBERSHIP, {
        holding: [WORDS, browsingPageCaveat("https://dentists.example")],
        consents: true,
        reading: finding("M-123456"),
      });
      expect(assessed.output.status).toBe("released");
      expect(assessed.read[0].taskLabel).toContainEqual(
        browsingPageCaveat("https://dentists.example"),
      );
    });

    it("refuses a need whose stating agent holds a clause the person may not add to, before any reading run, checker or count", async () => {
      const { output, asked, read } = await at(MEMBERSHIP, {
        holding: [WORDS, OTHER],
      });

      expect(output).toMatchObject({ status: "error", code: "not_allowed" });
      expect(asked).toEqual([]);
      expect(read).toEqual([]);
      expect(receipts.at(-1)).toMatchObject({
        outcome: "refused",
        reason: "label",
      });
      expect(sessions.taskNeeds).toBe(0);

      // What a page wrote alone is the person's to send on, on a basis.
      const caveats = [browsingPageCaveat("https://dentists.example")];
      const started = await at(MEMBERSHIP, {
        holding: caveats,
        consents: true,
      });
      expect(started.read[0]?.taskLabel).toEqual(caveats);
    });

    it("refuses a need whose stating agent holds another site's account data, or what was released to another site, and reads one whose agent holds the site's own", async () => {
      for (
        const elsewhere of [
          webAccountDataAtom(PERSON, CLINIC),
          releasedToSiteAtom(PERSON, CLINIC),
        ]
      ) {
        const { output, asked, read } = await at(MEMBERSHIP, {
          holding: [WORDS, { anyOf: [OWNER, elsewhere] }],
        });

        expect(output).toMatchObject({ status: "error", code: "not_allowed" });
        expect(asked).toEqual([]);
        expect(read).toEqual([]);
        expect(receipts.at(-1)).toMatchObject({
          outcome: "refused",
          reason: "label",
        });
      }
      expect(sessions.taskNeeds).toBe(0);

      const here = await at(MEMBERSHIP, {
        holding: [WORDS, {
          anyOf: [OWNER, webAccountDataAtom(PERSON, BENEFITS)],
        }],
        reading: finding("M-123456"),
      });
      expect(here.output.status).toBe("released");
      expect(here.read).toHaveLength(1);
    });

    it("refuses a need read at a site where the host keeps no scope for a reading run, before any checker, count or host request", async () => {
      newRun(false);

      const { output, asked, read } = await at(MEMBERSHIP, {
        holding: READ_A_PAGE,
      });

      expect(output).toMatchObject({ status: "error", code: "refused" });
      expect(asked).toEqual([]);
      expect(read).toEqual([]);
      expect(host.requests).toEqual([]);
      expect(receipts).toEqual([
        expect.objectContaining({
          outcome: "refused",
          reason: "reading-unavailable",
        }),
      ]);
      expect(sessions.taskNeeds).toBe(0);
    });

    it("releases what a reading run found for a need the consent checker found the person's request covers, though the grant ends while it reads, and ends with the grant only a run whose need rests on it", async () => {
      const ended: Record<string, boolean | undefined> = {};
      const statuses: Record<string, string> = {};
      for (const naming of ["request 1", "standing grant 1"]) {
        const grantEnds = new AbortController();
        sessions = new BrowsingSessions(host, {
          person: PERSON,
          browsingScope: "scope-1",
          consent: {
            ...CONSENT,
            standingGrants: [{ want: "w", text: "keep my teeth clean" }],
          },
          standingGrantEnds: grantEnds.signal,
          readingScopes: true,
        });
        const { output, read } = await at(MEMBERSHIP, {
          holding: [WORDS, ...READ_A_PAGE],
          consents: true,
          naming,
          reading: () => {
            grantEnds.abort();
            return finding("M-123456")();
          },
        });
        statuses[naming] = output.status;
        ended[naming] = read[0].consentEnds?.aborted;
      }

      expect(statuses).toEqual({
        "request 1": "released",
        "standing grant 1": "error",
      });
      expect(ended).toEqual({
        "request 1": undefined,
        "standing grant 1": true,
      });
    });

    it("comes to the error consent-ended, and no outcome, when the grant ends while the reading run reads", async () => {
      const grantEnds = new AbortController();
      receipts = [];
      sessions = new BrowsingSessions(host, {
        person: PERSON,
        browsingScope: "scope-1",
        consent: {
          intents: [],
          standingGrants: [{
            want: "w",
            text: "find a dentist near my office",
          }],
        },
        standingGrantEnds: grantEnds.signal,
        onReceipt: (receipt) => {
          receipts.push(receipt);
        },
        readingScopes: true,
      });

      const { output } = await at(MEMBERSHIP, {
        reading: () => {
          grantEnds.abort();
          return finding("M-123456")();
        },
      });

      expect(output).toMatchObject({ status: "error", code: "refused" });
      expect(receipts.at(-1)).toMatchObject({ reason: "consent-ended" });
    });
  });
});
