/**
 * `state_need`: the main agent states that the task needs something of the
 * person's, in its own words, and the harness answers the need (CFC
 * §13.13.19.13). Code refuses no need for what it asks for. The steps:
 *
 * 1. A need for the task needs a basis before anything is searched: the main
 *    agent's context holds nothing that someone else wrote, or the consent
 *    checker assesses the need against the person's words. A run counts at
 *    most eight needs to its task that come to an outcome, none included.
 * 2. The command host searches the person's data with the need's `what`.
 * 3. A finder, a model with no tool but its answer, reads the need and the
 *    hits, and answers with the value the need names, or with none.
 * 4. Code brings the value to the need's level where it has a rule for that,
 *    validates it against the need's schema, and releases it: to the task,
 *    or to the site of one locked-down session.
 *
 * A need that names a site with `at`, whose signed-in session shows the
 * value, is answered by a reading run at that site in place of steps 2 and 3
 * (CFC BD36). Its text goes to that site, so code requires a host that keeps
 * the scopes reading runs work in, a context whose every clause is the
 * person's to add to and that is scoped to no other site, and a basis,
 * whether the need goes to the task or to a site, before the run starts. What
 * the run gives is held by reference, whatever its form.
 *
 * The main agent never observes a hit. Of a search that answered with the
 * person's own data it learns one of two outcomes: a value was released, or
 * none was, whatever the reason. A search that did not complete, that the
 * command host refused, or that read data which is not the person's alone is
 * an error and no outcome, as it is for `loom_search_released`. Once a
 * standing grant the need rests on has ended, a need whose search read the
 * person's sources comes to the error `consent-ended` instead of an outcome,
 * and keeps its count. A need rests on the consent the consent checker names
 * as covering it, or, where no checker judged it, on the run's standing grant
 * while it holds one. Of a value that a search found, released to the task, the
 * main agent reads the closed forms, and holds every other string by a value
 * reference. It holds so every form of one released to a site.
 */

import type { JSONSchema } from "@commonfabric/api";
import { cfcAtom } from "@commonfabric/api/cfc";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import {
  consentVerdictOf,
  finderQuestion,
  needConsentQuestion,
} from "../browsing/agents.ts";
import { caveatsAlone, personRelease } from "../browsing/declassifiers.ts";
import {
  digestOfValue,
  generalizeToLevel,
  heldNeedValue,
  MAX_TASK_RELEASES,
  type NeedBasis,
  needBasisOf,
  needConsented,
  needDecided,
  needReleased,
  NONE_DIGEST,
  parseNeed,
  releaseNeedToSite,
  releaseNeedToTask,
  STATED_NEED,
  withoutCardNumbers,
} from "../browsing/needs.ts";
import type { RunReadingRun } from "../browsing/reading.ts";
import {
  BROWSING_CONSENT_ENDED,
  BROWSING_GRANT_ENDED,
} from "../browsing/sessions.ts";
import { confinedSite } from "../browsing/starter.ts";
import {
  browserTaskAtom,
  browsingInertLabel,
  joinClauses,
  releasedToSiteAtom,
} from "../cfc-browsing.ts";
import type {
  BrowsingNeedReason,
  BrowsingSourceLeftOut,
} from "../contracts/browsing-receipt.ts";
import {
  type CfcConfClause,
  clausesEqual,
  type IFCLabel,
  parseIfcLabel,
} from "../labels.ts";
import {
  type HarnessLoomCommandsConfig,
  runLoomCommand,
} from "../loom-commands.ts";
import { LOOM_SEARCH_COMMAND, NO_SOURCE_CODE } from "./loom-search-released.ts";
import type { HarnessToolDefinition } from "./types.ts";

/**
 * How a need is answered: by a search of the person's data, or by a reading
 * run at the site it names (CFC BD36).
 */
type NeedSource =
  | { search: HarnessLoomCommandsConfig }
  | { read: RunReadingRun; site: string };

/**
 * Like {@link NeedSource}, once a need read at a site has passed the label
 * test, with the label of its text released to that site.
 */
type NeedAnswering =
  | { search: HarnessLoomCommandsConfig }
  | { read: RunReadingRun; site: string; taskLabel: CfcConfClause[] };

/** The most hits search gives, all of which the finder reads. */
const SEARCH_MAX_HITS = 100;

/** What a `state_need` call carries. */
export interface StateNeedToolInput {
  what?: string;
  level?: string;
  schema?: unknown;
  why?: string;
  to?: string;
  at?: string;
}

/** A source a need's search did not ask, by the id CFS gives it, and why. */
type SourceLeftOut = BrowsingSourceLeftOut;

/** What `state_need` returns. */
export type StateNeedToolOutput =
  | {
    outputId: string;
    status: "released";

    /**
     * The value: closed forms as they are, and each other string as a value
     * reference.
     */
    value: unknown;
    cfc: { observedLabel: IFCLabel };
  }
  | {
    outputId: string;

    /** No value was released, for a reason the answer does not give. */
    status: "none";

    /**
     * The sources of the person's that the search did not ask, because the
     * person switched them off or never connected them. Absent where there
     * are none.
     */
    leftOut?: SourceLeftOut[];
    cfc: { observedLabel: IFCLabel };
  }
  | {
    outputId: string;
    status: "error";
    code: "invalid_input" | "not_allowed" | "refused" | "failed";
    message: string;
    cfc?: { observedLabel: IFCLabel };
  };

const INPUT_SCHEMA: JSONSchema = {
  type: "object",
  properties: {
    what: {
      type: "string",
      description:
        "What the task needs of the person's, in your words, such as: the place where the person works.",
    },
    level: {
      type: "string",
      description:
        "The coarsest precision that serves the task, such as: postal code, month, exact.",
    },
    schema: {
      type: "object",
      description:
        'The form of the value, as JSON Schema, as narrow as serves the task: boolean, number or integer, {"type":"string","format":"date"}, {"enum":[...]}, a string with a maxLength (and a pattern if you can give one), an object with its properties and additionalProperties false, or an array with its items. Every string needs a maxLength. A pattern is at most 1000 characters, and an array whose items hold a string with a pattern, directly or in an object or array inside them, needs a maxItems.',
    },
    why: {
      type: "string",
      description: "What the task uses it for.",
    },
    to: {
      type: "string",
      description:
        'Where the value goes: "task", for every site the task visits, or the name of the one locked-down session whose site it is for.',
    },
    at: {
      type: "string",
      description:
        "Only where the value is in the person's account at a site and not in their data: that https site, such as https://benefits.example. A run of its own reads it there, signed in as the person, and the site learns what you ask for. You hold the value by reference, whatever its form.",
    },
  },
  required: ["what", "level", "schema", "why", "to"],
  additionalProperties: false,
};

export const stateNeedTool: HarnessToolDefinition<
  StateNeedToolInput,
  StateNeedToolOutput
> = {
  descriptor: {
    toolId: "state_need",
    title: "State Need",
    description:
      "State that the task needs something of the person's that their words name and do not contain, and have it found in their data and released at the precision and in the form you state: to the task, or to one locked-down session's site. State a need only where a reasonable person who gave this task would expect that data to be used for it and would not be surprised. You learn whether a value was released. Of one found in their data and released to the task, you read its booleans, numbers, dates and listed strings, and hold any other string as a value reference. One released to a session's site, or read at a site with at, you hold as value references alone.",
    effectClass: "side-effect",
    inputSchema: INPUT_SCHEMA,
    tags: ["loom", "browsing"],
  },
  async invoke(context, input) {
    const outputId = context.nextOutputId("state_need");
    const fail = (
      code: Extract<StateNeedToolOutput, { status: "error" }>["code"],
      message: string,
      read?: readonly CfcConfClause[],
    ): StateNeedToolOutput => ({
      outputId,
      status: "error",
      code,
      message,
      ...(read !== undefined
        ? { cfc: { observedLabel: browsingInertLabel(read) } }
        : {}),
    });
    const access = context.browsing;
    if (access?.role !== "main") {
      return fail("not_allowed", "state_need belongs to the main agent");
    }
    if (access.sessions.namesPassage(JSON.stringify(input))) {
      return fail(
        "not_allowed",
        "a passage reference goes only into your answer to the person",
      );
    }
    // A need is answered by a search of the person's data, or, where it
    // names a site to read at, by a reading run there.
    const { loomCommands, runReadingRun, runBrowsingAgent } = context;
    const source: NeedSource | undefined = input.at === undefined
      ? loomCommands === undefined ? undefined : { search: loomCommands }
      : runReadingRun === undefined
      ? undefined
      : { read: runReadingRun, site: input.at };
    if (runBrowsingAgent === undefined || source === undefined) {
      return fail(
        "not_allowed",
        input.at === undefined
          ? "this run cannot search the person's data for a need"
          : "this run cannot read a need's value at a site",
      );
    }
    const { sessions } = access;
    const { person, task, consent } = sessions;
    // A need rests on the consent the run holds as it is stated, so a
    // standing grant it may rest on that ends before the release releases
    // nothing.
    let grant = sessions.standingGrantEnds;
    const grantEnded = () => grant?.aborted === true;
    if (!sessions.consented) {
      return fail("refused", BROWSING_CONSENT_ENDED);
    }
    let to: "task" | { site: string } = "task";
    if (input.to !== "task") {
      const session = typeof input.to === "string"
        ? sessions.session(input.to)
        : undefined;
      if (session?.kind !== "locked-down" || session.site === null) {
        return fail(
          "invalid_input",
          'to is "task" or names the locked-down session the value is for',
        );
      }
      to = { site: session.site };
    }
    const parsed = parseNeed({
      what: input.what,
      level: input.level,
      schema: input.schema,
      why: input.why,
      to,
      ...(input.at !== undefined ? { at: { site: input.at } } : {}),
    });
    if (parsed.error !== undefined) {
      return fail("invalid_input", parsed.error);
    }
    const { need, schema } = parsed;
    const site = need.to === "task" ? null : need.to.site;
    // A release rests on the consent the consent checker names. One that no
    // checker judged, made while the run holds a standing grant, may rest on
    // the grant, and so ends with it.
    const [standing] = consent.standingGrants;
    let intentId = standing !== undefined
      ? `want:${standing.want}`
      : consent.intents[consent.intents.length - 1].authorizedBy;
    const pc = context.toolInputCfcLabel?.confidentiality ?? [];
    // A need for the task that has no basis is refused before anything is
    // searched, so the refusal tells only of the need and of what its agent
    // had read. A receipt carries the label of what the tool tells the agent,
    // since it records the same outcome.
    const record = (
      confidentiality: readonly CfcConfClause[],
      result:
        | {
          outcome: "released" | "none";
          evidence?: unknown[];
          leftOut?: SourceLeftOut[];
        }
        | { outcome: "refused" | "failed"; reason: BrowsingNeedReason },
    ) =>
      sessions.receipt({
        type: "need",
        at: new Date().toISOString(),
        run: context.runId,
        need,
        ...result,
        label: { confidentiality: [...confidentiality] },
      });
    const uncounted = async (): Promise<StateNeedToolOutput> => {
      await record([], { outcome: "refused", reason: "count" });
      return fail(
        "refused",
        `this run has counted ${MAX_TASK_RELEASES} needs to its task, and counts no more`,
      );
    };
    // A need read at a site sends its text there, as a value released to that
    // site, so the stating agent's context must be the person's to release
    // there, and the host must keep the scope the reading run works in. A
    // context scoped to another site, that site's account data among it, is
    // not (CFC S1): the rule `start_browsing` keeps, by `confinedSite()`.
    let answering: NeedAnswering;
    if ("read" in source) {
      if (!sessions.readsInScopes) {
        await record([], { outcome: "refused", reason: "reading-unavailable" });
        return fail(
          "refused",
          "this run's browser host cannot read a value at a site",
        );
      }
      const confined = confinedSite(pc);
      const taskLabel = confined !== undefined && confined !== source.site
        ? undefined
        : personRelease(
          pc,
          person,
          releasedToSiteAtom(person, source.site),
        ) ?? (pc.every(caveatsAlone) ? [...pc] : undefined);
      if (taskLabel === undefined) {
        await record([], { outcome: "refused", reason: "label" });
        return fail(
          "not_allowed",
          "you hold what is not the person's alone to release to that site, so nothing you ask for goes there",
        );
      }
      answering = { ...source, taskLabel };
    } else {
      answering = source;
    }
    let basis: NeedBasis | undefined;
    // Every need to the task that comes to an outcome counts, none included.
    // It is counted once its basis is settled and before anything is
    // searched, and the count is given back where no outcome comes of it.
    // A need read at a site has a basis whatever its destination.
    let counted: number | undefined;
    if (site === null || "read" in answering) {
      if (site === null && sessions.needs.taskNeeds >= MAX_TASK_RELEASES) {
        return uncounted();
      }
      basis = needBasisOf(pc);
      if (basis === undefined) {
        const outcome = await runBrowsingAgent({
          role: "consent-checker",
          site: null,
          question: needConsentQuestion(consent, need),
          consent,
        }, context.signal);
        const verdict = consentVerdictOf(
          consent,
          outcome,
          (id) => sessions.holdsConsent(id),
        );
        if (verdict === undefined) {
          await record(outcome.confidentiality, {
            outcome: "refused",
            reason: "no-basis",
          });
          return fail(
            "refused",
            "you hold what pages or other people wrote, and the consent checker did not find this need within what the person asked for",
            outcome.confidentiality,
          );
        }
        // SPEC-PENDING https://github.com/commonfabric/specs/pull/126
        intentId = verdict.consent.intentId;
        if (!verdict.consent.grant) grant = undefined;
        basis = needConsented(need, intentId, verdict.assessor);
      }
    }
    if (site === null) {
      // SPEC-PENDING https://github.com/commonfabric/specs/pull/126
      counted = sessions.needs.claimTaskNeed();
      if (counted === undefined) return uncounted();
    }
    // A need keeps its count once its search reaches anything that depends
    // on the person's data, an outcome or an error after the search read
    // their sources, since either tells the agent something of that data. A
    // search that told nothing, or a step that threw, gives the count back.
    let reached = false;
    try {
      const alternative = site === null
        ? browserTaskAtom(task)
        : releasedToSiteAtom(person, site);
      // Whether a value was released is a fact about the person's data, which
      // the rule that releases the value releases too. Where a searched clause
      // is not the person's to add to, the outcome keeps it, and goes nowhere.
      // The stating agent's context is carried as it is, never released.
      // SPEC-PENDING https://github.com/commonfabric/specs/pull/126
      const outcomeLabel = (
        searched: readonly CfcConfClause[],
      ): CfcConfClause[] => {
        const whole: CfcConfClause[] = [cfcAtom.user(person)];
        joinClauses(whole, searched);
        const outcome = personRelease(whole, person, alternative) ?? whole;
        joinClauses(outcome, pc);
        return outcome;
      };
      // Nothing released says the person has no such data in the sources the
      // search asked, so the answer and its receipt name those it did not.
      const none = async (
        leftOut: readonly SourceLeftOut[],
        searched: readonly CfcConfClause[] = [],
      ): Promise<StateNeedToolOutput> => {
        if (grantEnded()) return consentEnded(searched);
        reached = true;
        const named = leftOut.length === 0 ? {} : { leftOut: [...leftOut] };
        const confidentiality = outcomeLabel(searched);
        // The outcome none is released by evidence as a value is, bound to the
        // digest that no value has.
        const evidence = site !== null
          ? [needDecided(site, intentId, NONE_DIGEST)]
          : basis === undefined
          ? []
          : needReleased(need, task, intentId, basis, NONE_DIGEST);
        await record(confidentiality, { outcome: "none", ...named, evidence });
        // The recorded decision keeps its count. Delivery still needs consent.
        if (grantEnded()) {
          return fail("refused", BROWSING_GRANT_ENDED, confidentiality);
        }
        const { integrity = [], ...observed } = browsingInertLabel(
          confidentiality,
        );
        return {
          outputId,
          status: "none",
          ...named,
          cfc: {
            observedLabel: {
              ...observed,
              integrity: [
                ...integrity,
                ...evidence.map((atom) => ({ ...atom })),
              ],
            },
          },
        };
      };
      // A search that gave no answer is no outcome of the need: the tool says
      // so, under the label an outcome has, with what a reading run that
      // failed observed, released as an outcome is.
      const unsearched = async (
        code: "refused" | "failed",
        reason: BrowsingNeedReason,
        message: string,
        observed: readonly CfcConfClause[] = [],
      ): Promise<StateNeedToolOutput> => {
        const confidentiality: CfcConfClause[] = [{
          anyOf: [cfcAtom.user(person), alternative],
        }];
        if (observed.length > 0) {
          joinClauses(confidentiality, outcomeLabel(observed));
        }
        await record(confidentiality, { outcome: code, reason });
        return fail(code, message, confidentiality);
      };
      // A refusal once the search read the person's sources depends on what
      // it read, which it carries unreleased, and keeps the need's count.
      const refusedAfterReading = async (
        reason: BrowsingNeedReason,
        message: string,
        read: readonly CfcConfClause[],
      ): Promise<StateNeedToolOutput> => {
        reached = true;
        const confidentiality = [
          { anyOf: [cfcAtom.user(person), alternative] },
          ...read,
        ];
        await record(confidentiality, { outcome: "refused", reason });
        return fail("refused", message, confidentiality);
      };
      // Each outcome rests on the standing grant the run may hold, so none
      // comes once it has ended, whichever it would have been.
      const consentEnded = (read: readonly CfcConfClause[]) =>
        refusedAfterReading("consent-ended", BROWSING_GRANT_ENDED, read);
      // A value released, as the main agent holds it: by reference, and
      // every form so where it goes to one site or was read at one.
      // That it was released carries, beside the value's label, all that a
      // reading run observed in coming to it, released as the value is.
      const holding = async (
        released:
          | NonNullable<ReturnType<typeof releaseNeedToTask>>
          | NonNullable<ReturnType<typeof releaseNeedToSite>>,
        read: readonly CfcConfClause[] = [],
      ): Promise<StateNeedToolOutput> => {
        const whole: CfcConfClause[] = [
          { anyOf: [cfcAtom.user(person), alternative] },
        ];
        joinClauses(whole, released.confidentiality);
        if (read.length > 0) joinClauses(whole, outcomeLabel(read));
        joinClauses(whole, pc);
        const referenced = [...released.confidentiality];
        joinClauses(referenced, pc);
        reached = true;
        await record(whole, {
          outcome: "released",
          evidence: [...released.integrity],
        });
        if (grantEnded()) return fail("refused", BROWSING_GRANT_ENDED, whole);
        const held = heldNeedValue(
          schema,
          released.value,
          (text) =>
            sessions.mintRef({
              kind: "value",
              value: text,
              content: JSON.stringify(text),
              description: `the person's data for a stated need, released for ${
                site ?? "this task"
              }`,
              confidentiality: referenced,
              release: { site, by: STATED_NEED, intentId },
            }),
          // The main agent enters a value released to one site blind, and
          // reads none of a value a page wrote.
          // SPEC-PENDING https://github.com/commonfabric/specs/pull/126
          site !== null || "read" in answering,
        );
        // The closed forms are from sets code checked, and every other string
        // stays behind its reference, so what the main agent reads is inert.
        const { integrity = [], ...observed } = browsingInertLabel(whole);
        return {
          outputId,
          status: "released",
          value: held,
          cfc: {
            observedLabel: {
              ...observed,
              integrity: [
                ...integrity,
                ...released.integrity.map((atom) => ({ ...atom })),
              ],
            },
          },
        };
      };
      // A need read at a site is answered by a reading run there, which
      // gives one value or none.
      if ("read" in answering) {
        const { site: at, taskLabel } = answering;
        const read = await answering.read({
          need: { ...need, at: { site: at } },
          schema,
          taskLabel,
          evidence: needDecided(at, intentId, digestOfValue(need)),
          intentId,
          ...(grant !== undefined ? { consentEnds: grant } : {}),
        }, context.signal);
        // A run that failed read nothing that answers the need, which then
        // has no outcome, as for a search that did not complete. One that did
        // not fail read the person's account, so the need keeps its count.
        if (read.status === "failed") {
          return unsearched(
            "failed",
            "search-failed",
            "the reading run did not complete",
            read.observed,
          );
        }
        reached = true;
        if (read.status === "none") return none([], read.observed);
        if (grantEnded()) return consentEnded(read.observed);
        const { value, evidence: generalized } = generalizeToLevel(
          site === null ? withoutCardNumbers(read.value) : read.value,
          need.level,
          read.author,
          read.value,
        );
        const released = site === null
          ? releaseNeedToTask({
            need,
            value,
            generalized,
            confidentiality: read.confidentiality,
            task,
            intentId,
            basis,
            counted: counted ?? MAX_TASK_RELEASES,
          })
          : releaseNeedToSite({
            need,
            value,
            generalized,
            confidentiality: read.confidentiality,
            person,
            intentId,
          });
        return released === undefined
          ? none([], read.observed)
          : holding(released, read.observed);
      }
      const answer = await runLoomCommand(answering.search, {
        command: LOOM_SEARCH_COMMAND,
        args: { query: need.what, peek: true, limit: SEARCH_MAX_HITS },
      }, context.signal);
      if (answer.status !== "ok") {
        return unsearched(
          "failed",
          "search-failed",
          "the search did not complete",
        );
      }
      // A host that says it refused is believed, and one that sends no hits has
      // answered nothing.
      const { body } = answer;
      const outputs = isObjectNotArray(body.outputs) ? body.outputs : {};
      if (body.ok === false || !Array.isArray(outputs.hits)) {
        return body.code === NO_SOURCE_CODE
          ? unsearched(
            "refused",
            "no-source",
            "no connected source can be searched",
          )
          : unsearched(
            "refused",
            "search-refused",
            "the command host refused the search",
          );
      }
      const hits: unknown[] = [];
      const searched: CfcConfClause[] = [];
      for (const hit of outputs.hits) {
        const read = hitOf(hit);
        if (read === undefined) {
          // A hit that says nothing of whose it is leaves nothing to say of
          // any: the answer may depend on it, and goes nowhere.
          return refusedAfterReading(
            "unlabeled-hit",
            "the search answered with an unlabeled hit",
            [cfcAtom.user(person)],
          );
        }
        hits.push(read.shown);
        joinClauses(searched, read.confidentiality);
      }
      // Nothing found says the person has no such data only where every source
      // the search asked was read: the value may be in one that was not.
      const { unread, leftOut } = sourcesOf(outputs);
      const notRead = async (
        searched: readonly CfcConfClause[] = [],
      ): Promise<StateNeedToolOutput> => {
        const [reason, message] = unread === "all"
          ? ["source-unread", "no source the search asked was read"] as const
          : [
            "source-unanswered",
            "a source the search asked was not read",
          ] as const;
        if (grantEnded()) return consentEnded(searched);
        reached = true;
        const confidentiality = outcomeLabel(searched);
        await record(confidentiality, { outcome: "failed", reason });
        return fail("failed", message, confidentiality);
      };
      if (hits.length === 0) {
        if (unread !== "none") return notRead();
        return none(leftOut);
      }
      // The command host searches only the person's own sources for a browsing
      // run. The harness does not rest on that: a hit that is someone else's
      // too is refused here, and the answer keeps its clauses, so no finder
      // reads it and nothing is released.
      if (personRelease(searched, person, alternative) === undefined) {
        return refusedAfterReading(
          "not-the-persons-alone",
          "the search read data that is not the person's alone",
          searched,
        );
      }
      const finder = await runBrowsingAgent({
        role: "finder",
        question: finderQuestion(need, hits),
        shown: searched,
        need,
        schema,
      }, context.signal);
      // The finder starts from the main agent's context, which is carried as
      // it is and released by nothing: only what was searched, and what the
      // finder read beyond that context, goes to the release.
      const derived = [...searched];
      joinClauses(
        derived,
        finder.confidentiality.filter((clause) =>
          !pc.some((held) => clausesEqual(held, clause))
        ),
      );
      const candidate = finder.status === "answered" &&
          isObjectNotArray(finder.value) && finder.value.found === true
        ? { value: finder.value.value }
        : undefined;
      if (candidate === undefined) {
        if (unread !== "none") return notRead(derived);
        return none(leftOut, derived);
      }
      if (grantEnded()) return consentEnded(derived);
      // Nothing released to the task holds a payment card number
      // (CFC §13.13.19.15), so the value is bound to its evidence without one.
      const { value, evidence: generalized } = generalizeToLevel(
        site === null ? withoutCardNumbers(candidate.value) : candidate.value,
        need.level,
        finder.id,
        hits,
      );
      const released = site === null
        ? releaseNeedToTask({
          need,
          value,
          generalized,
          confidentiality: derived,
          task,
          intentId,
          basis,
          counted: counted ?? MAX_TASK_RELEASES,
        })
        : releaseNeedToSite({
          need,
          value,
          generalized,
          confidentiality: derived,
          person,
          intentId,
        });
      // A value the release does not take is no value found, as above.
      if (released === undefined) {
        return unread === "none" ? none(leftOut, derived) : notRead(derived);
      }
      return holding(released);
    } finally {
      if (counted !== undefined && !reached) sessions.needs.releaseTaskNeed();
    }
  },
};

/**
 * The statuses with which CFS's search says a source was not asked: it was
 * left out of the sources the search named, or cannot be searched.
 */
const UNASKED = new Set([
  "skipped:filtered_out",
  "skipped:not_searchable",
  "skipped:scaffold",
  "skipped:not_indexed",
]);

/**
 * The retrieval index's own row, and the note it carries when the stores
 * were searched in its place: the row then says which tier served, and the
 * stores' own rows say what was read.
 */
const INDEX_SOURCE = "loom.retrieval-index";
const FALLBACK_SERVED = "umbrella_fallback_served";

/**
 * The `warning:` reasons with which a source says it was read, and the notes
 * a source that was read may carry, each whole or by the part before its
 * first colon. A source that answered from an index behind its store
 * (`warning:index_lagging`), dropped hits (`warning:malformed_hits`) or
 * excluded every row by a time window (`filter_axis:none`) was not read in
 * full, and is not here.
 */
const READ_WARNINGS = new Set(["filter_ignored"]);
const READ_NOTES = new Set([
  "filter_ignored",
  "operator_ignored",
  "filter_axis:observed",
  "indexed_through",
  "not in the index",
  FALLBACK_SERVED,
  "chat_metadata_unavailable",
  "replies_unreadable",
]);

/**
 * The notes with which a source says the person left it out of what is
 * searched, and how the tool names each: the person switched the source off,
 * or never connected it, so that it has no store. A store that is connected
 * and did not open says `source_store_error` or raises, and is not here; nor
 * is `no_instance_state_dir`, which says the search could not see the
 * instance's stores at all.
 */
const LEFT_OUT_NOTES: ReadonlyMap<string, SourceLeftOut["reason"]> = new Map([
  ["operator_disabled", "switched-off"],
  ["no_db_path", "not-connected"],
  ["no_catalog", "not-connected"],
]);

/**
 * The form of a source id the tool names in an answer: a connector's id, and
 * no sentence.
 */
const SOURCE_ID = /^[a-z0-9][a-z0-9._-]{0,63}$/;

/** The part of `text` before its first colon, and the rest. */
const headOf = (text: string): [string, string] => {
  const colon = text.indexOf(":");
  return colon < 0 ? [text, ""] : [text.slice(0, colon), text.slice(colon + 1)];
};

/**
 * Helper for {@link unreadSources}, which reads one `source_status` row of
 * CFS's search (`connectors/search.py` there) as of a source that was asked
 * and read, one that was asked and not read, or one that was not asked.
 *
 * A source was read where its row says so in a form this module knows: `ok`,
 * a `note:` or a `warning:` of {@link READ_WARNINGS}, with no note outside
 * {@link READ_NOTES} and its hits not cut short. Every other row of a source that was asked reads as not
 * read, so a status or note CFS adds later leaves `failed` where `none` may be
 * due, and never `none` where a source was not read. The count of hits does
 * not enter: a connector's row carries the worst status of its collections,
 * so one with hits and a failing status holds a collection that was not read.
 */
const sourceReading = (
  id: string,
  row: unknown,
): "read" | "unread" | "unasked" | SourceLeftOut["reason"] => {
  if (!isObjectNotArray(row) || typeof row.status !== "string") return "unread";
  // Notes that are no list say nothing the tool can read, and the hits a
  // source cut short may hold the need.
  if (
    (row.notes !== undefined && !Array.isArray(row.notes)) ||
    row.truncated === true
  ) {
    return "unread";
  }
  const notes: unknown[] = [...(row.notes ?? [])];
  if (
    UNASKED.has(row.status) ||
    (id === INDEX_SOURCE && notes.includes(FALLBACK_SERVED))
  ) {
    return "unasked";
  }
  const [form, reason] = headOf(row.status);
  if (form === "warning") {
    if (!READ_WARNINGS.has(headOf(reason)[0])) return "unread";
  } else if (form === "note") {
    for (const note of reason.split("+")) notes.push(note);
  } else if (row.status !== "ok") {
    return "unread";
  }
  let leftOut: SourceLeftOut["reason"] | undefined;
  for (const note of notes) {
    if (typeof note !== "string") return "unread";
    const why = LEFT_OUT_NOTES.get(note);
    if (why !== undefined) {
      leftOut ??= why;
    } else if (!READ_NOTES.has(note) && !READ_NOTES.has(headOf(note)[0])) {
      return "unread";
    }
  }
  if (leftOut === undefined) return "read";
  // A source left out is named in the answer, so its id is a connector's.
  return SOURCE_ID.test(id) ? leftOut : "unread";
};

/**
 * Helper for {@link stateNeedTool}, which says of the sources of a search,
 * from its outputs, how many of those it asked were not read (`none` of
 * them, `some` or `all`), and which it did not ask because the person left
 * them out, in the order of their ids. A search that names no source it read
 * has read none, and one that cut its hits short has not shown all it read.
 * The tool sees the sources that have a row: it rests on CFS to send a row
 * for every source it asked.
 */
const sourcesOf = (
  outputs: Record<string, unknown>,
): { unread: "none" | "some" | "all"; leftOut: SourceLeftOut[] } => {
  const { source_status: sourceStatus } = outputs;
  const leftOut: SourceLeftOut[] = [];
  let read = false;
  let unread = outputs.truncated === true;
  for (
    const [source, row] of isObjectNotArray(sourceStatus)
      ? Object.entries(sourceStatus)
      : []
  ) {
    const reading = sourceReading(source, row);
    if (reading === "read") read = true;
    else if (reading === "unread") unread = true;
    else if (reading !== "unasked") leftOut.push({ source, reason: reading });
  }
  leftOut.sort((a, b) => a.source < b.source ? -1 : 1);
  return { unread: !read ? "all" : unread ? "some" : "none", leftOut };
};

/**
 * Helper for {@link stateNeedTool}, which reads one hit of a search: what the
 * finder is shown of it, and its label, or `undefined` for what is no hit or
 * carries no label that says whose it is.
 */
const hitOf = (
  hit: unknown,
): { shown: unknown; confidentiality: CfcConfClause[] } | undefined => {
  if (!isObjectNotArray(hit) || typeof hit.sourceSystem !== "string") {
    return undefined;
  }
  let confidentiality: CfcConfClause[];
  try {
    confidentiality = [...parseIfcLabel(hit.ifc).confidentiality ?? []];
  } catch {
    return undefined;
  }
  if (confidentiality.length === 0) {
    return undefined;
  }
  const { sourceSystem, title, snippet, facts } = hit;
  return {
    shown: {
      sourceSystem,
      ...(typeof title === "string" ? { title } : {}),
      ...(typeof snippet === "string" ? { snippet } : {}),
      ...(isObjectNotArray(facts) ? { facts } : {}),
    },
    confidentiality,
  };
};
