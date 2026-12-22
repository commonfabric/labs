/**
 * `start_browsing`: a job's agent starts a browsing run, a main agent of agent
 * browsing as its child, and gets the run's answer back with its whole label
 * (CFC §13.13.19.13, BD33; §13.13.19.14, BD35). Nothing decided before the job
 * started whether it would browse: the agent judges, under fixed guidance,
 * that the web would help with what the person asked.
 *
 * What stays in code:
 *
 * - A run starts only under the job's consent: its intent, or the standing
 *   grant of the want it runs.
 * - The label test: an agent that holds a clause the person may not add to
 *   starts no run.
 * - Where the agent has observed only the person's words that the consent
 *   covers, R-prompt covers the task text. Otherwise the start is a need to
 *   the task, released by R-need, with a basis: nothing someone else wrote is
 *   in the agent's context, or the consent checker judged the start.
 * - The main agent's observation policy refuses a task text that carries the
 *   material-risk caveat. An agent that has read what someone else wrote
 *   therefore names the person's own words as the task (`request`), which
 *   code copies, and gives what the task needs of the person's as needs whose
 *   values it supplies (BD31's `from`).
 * - The start, its task text, its needs and its basis are recorded.
 * - A need may name a site, `at`, whose signed-in session shows its value
 *   (BD36). A reading run reads it there before the run starts, on the
 *   start's basis, where the starter's context passes the label test for
 *   that site; the main agent is given it by reference whatever its form.
 *
 * The run's answer is the main agent's answer to the person. The agent passes
 * it on whole: a passage reference in it resolves only for the person's
 * display (BD34).
 */

import type { JSONSchema } from "@commonfabric/api";
import { cfcAtom } from "@commonfabric/api/cfc";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import { startConsentQuestion } from "../browsing/agents.ts";
import { cardNumbersIn, replaceCardNumbers } from "../browsing/card-numbers.ts";
import { caveatsAlone, personRelease } from "../browsing/declassifiers.ts";
import {
  CARD_NUMBER_REMOVED,
  digestOfValue,
  generalizeToLevel,
  heldNeedValue,
  MAX_TASK_RELEASES,
  type Need,
  type NeedBasis,
  needBasisOf,
  needConsented,
  needDecided,
  needReleased,
  type NeedSchema,
  NONE_DIGEST,
  parseNeed,
  releaseNeedToSite,
  releaseNeedToTask,
  STATED_NEED,
  validateNeedValue,
  withoutCardNumbers,
} from "../browsing/needs.ts";
import {
  BROWSING_CONSENT_ENDED,
  BROWSING_GRANT_ENDED,
} from "../browsing/sessions.ts";
import {
  confinedSite,
  MAX_TASK_TEXT_LENGTH,
  START_NEED,
  startReleaseOf,
} from "../browsing/starter.ts";
import {
  browserTaskAtom,
  browsingHoldsMaterialRisk,
  browsingInertLabel,
  joinClauses,
  releasedToSiteAtom,
} from "../cfc-browsing.ts";
import type { BrowsingStartReceipt } from "../contracts/browsing-receipt.ts";
import { type CfcConfClause, clausesEqual, type IFCLabel } from "../labels.ts";
import type { HarnessToolDefinition } from "./types.ts";

/**
 * A need of the task's, as a call states it, with the value the starter found
 * or the site to read it at: one of `value` and `at`, and not both.
 */
export interface StartBrowsingNeedInput {
  what?: string;
  level?: string;
  schema?: unknown;
  why?: string;
  to?: unknown;

  /**
   * The value, as the starter found it, at the need's level. The main agent
   * reads its closed forms where it goes to the task.
   */
  value?: unknown;

  /**
   * In place of `value`: the site whose signed-in session shows it, where a
   * reading run reads it before the browsing run starts. The main agent is
   * given it by reference, whatever its form.
   */
  at?: unknown;
}

/** What a `start_browsing` call carries. */
export interface StartBrowsingToolInput {
  task?: string;
  request?: boolean;
  needs?: StartBrowsingNeedInput[];
  continues?: boolean;
}

/** What `start_browsing` returns. */
export type StartBrowsingToolOutput =
  | {
    outputId: string;

    /**
     * `answered` with the main agent's answer to the person, `no-answer` when
     * the run ended without one, or `interrupted` when the person sent the job
     * a message, which the agent reads next.
     */
    status: "answered" | "no-answer" | "interrupted";
    answer?: string;

    /** Whether each need's value was released, in the order given. */
    needs?: ("released" | "none")[];
    cfc: { observedLabel: IFCLabel };
  }
  | {
    outputId: string;
    status: "error";
    code: "invalid_input" | "not_allowed" | "refused";
    message: string;
    cfc?: { observedLabel: IFCLabel };
  };

const NEED_SCHEMA: JSONSchema = {
  type: "object",
  properties: {
    what: {
      type: "string",
      description:
        "What of the person's the task needs, in your words, such as: the place where the person works.",
    },
    level: {
      type: "string",
      description:
        "The coarsest precision that serves the task, such as: postal code, month, exact.",
    },
    schema: {
      type: "object",
      description:
        'The form of the value, as JSON Schema, as narrow as serves the task: boolean, number or integer, {"type":"string","format":"date"}, {"enum":[...]}, a string with a maxLength, an object with its properties and additionalProperties false, or an array with its items. Every string needs a maxLength.',
    },
    why: { type: "string", description: "What the task uses it for." },
    to: {
      description:
        'Where the value goes: "task", for every site the run visits, or {"site": "https://…"} for one site, where the run enters it in a locked-down session.',
    },
    value: {
      description:
        "The value you found, at the need's level and in its schema's form.",
    },
    at: {
      type: "string",
      description:
        "In place of value, where the value is in the person's account at a site and not in what you found: that https site, such as https://benefits.example. A run of its own reads it there, signed in as the person, before the browsing run starts, and the site learns what you ask for.",
    },
  },
  required: ["what", "level", "schema", "why", "to"],
  additionalProperties: false,
};

const INPUT_SCHEMA: JSONSchema = {
  type: "object",
  properties: {
    task: {
      type: "string",
      description:
        "What the browsing run is to do, in words that hold nothing of the person's that the task does not need. Give this or request.",
    },
    request: {
      type: "boolean",
      description:
        "true to give the run the person's requests, as they wrote them, as its task: all of them for a new run, and the latest for one you go on from. Use it when you have read anything other than the person's words, such as their mail, files or a page.",
    },
    needs: {
      type: "array",
      items: NEED_SCHEMA,
      description:
        "What the task needs of the person's: each with the value you already found, or with the site whose signed-in account shows it (at), and at the coarsest precision and in the narrowest form that serve it.",
    },
    continues: {
      type: "boolean",
      description:
        "true to go on from the latest browsing run of this conversation, which then knows what it did before.",
    },
  },
  additionalProperties: false,
};

export const startBrowsingTool: HarnessToolDefinition<
  StartBrowsingToolInput,
  StartBrowsingToolOutput
> = {
  descriptor: {
    toolId: "start_browsing",
    title: "Start Browsing",
    description:
      "Start a browsing run: an agent that uses web sites for the person, in browser sessions they can inspect, and may sign in, fill in forms and act there with their consent. It does the task you give it and answers with what it found or did, which is its answer to the person. A message the person sends while it works stops it, and you read the message next. Start one where the web would help with what the person asked, and not where the task does not need it: would a reasonable person who gave this task be surprised that it went to the web? Look in the person's data first where the answer may be there.",
    effectClass: "side-effect",
    inputSchema: INPUT_SCHEMA,
    tags: ["browsing"],
  },
  // SPEC-PENDING https://github.com/commonfabric/specs/pull/126
  async invoke(context, input) {
    const outputId = context.nextOutputId("start_browsing");
    const fail = (
      code: Extract<StartBrowsingToolOutput, { status: "error" }>["code"],
      message: string,
      read?: readonly CfcConfClause[],
    ): StartBrowsingToolOutput => ({
      outputId,
      status: "error",
      code,
      message,
      ...(read !== undefined
        ? { cfc: { observedLabel: browsingInertLabel(read) } }
        : {}),
    });
    const start = context.browsingStart;
    if (start === undefined) {
      return fail("not_allowed", "this job cannot start a browsing run");
    }
    const { starter } = start;
    const { sessions } = starter;
    const { task, consent } = sessions;
    // A start rests on the consent the run holds as it is asked for, so a
    // standing grant it may rest on that ends before the start starts nothing.
    let grant = sessions.standingGrantEnds;
    const grantEnded = () => grant?.aborted === true;
    const request = input.request === true;
    const own = input.task;
    if (request === (own !== undefined)) {
      return fail("invalid_input", "give either a task or request: true");
    }
    if (
      own !== undefined &&
      (typeof own !== "string" || own.trim() === "" ||
        own.length > MAX_TASK_TEXT_LENGTH)
    ) {
      return fail(
        "invalid_input",
        `a task is words, at most ${MAX_TASK_TEXT_LENGTH} characters`,
      );
    }
    if (sessions.namesPassage(JSON.stringify(input))) {
      return fail(
        "not_allowed",
        "a passage reference goes only into the answer to the person",
      );
    }
    const stated = Array.isArray(input.needs) ? input.needs : [];
    if (input.needs !== undefined && !Array.isArray(input.needs)) {
      return fail("invalid_input", "needs is a list");
    }
    const needs: { need: Need; schema: NeedSchema; value: unknown }[] = [];
    for (const each of stated) {
      if (
        !isObjectNotArray(each) ||
        Object.hasOwn(each, "value") === Object.hasOwn(each, "at")
      ) {
        return fail(
          "invalid_input",
          "each need gives its value, or the site to read it at",
        );
      }
      // A card number in words the starter wrote reaches no record or agent.
      const words = (text: unknown) =>
        typeof text === "string" ? withoutCardNumbersIn(text) : text;
      const parsed = parseNeed({
        what: words(each.what),
        level: words(each.level),
        schema: each.schema,
        why: words(each.why),
        to: each.to,
        // The need names the value it was given by its digest, which binds
        // the release's evidence to it.
        ...(Object.hasOwn(each, "at")
          ? { at: { site: each.at } }
          : { from: `value-${digestOfValue(each.value)}` }),
      });
      if (parsed.error !== undefined) {
        return fail("invalid_input", parsed.error);
      }
      needs.push({ ...parsed, value: each.value });
    }
    const continues = input.continues === true;
    if (!starter.claim()) {
      return fail("refused", "a browsing run of this job is running");
    }
    try {
      const held = context.toolInputCfcLabel?.confidentiality ?? [];
      const release = startReleaseOf(
        task,
        held,
        !start.observedOutput,
        starter.givenMore,
      );
      // A payment card number the starter read in the person's data does not
      // reach the task: code copies the person's words, whose numbers are
      // already references, and replaces one in the starter's own words. A
      // fresh run is given all the person's words; one gone on from, the
      // latest, since it has the rest.
      const taskText = request
        ? continues ? starter.latestWords : starter.words.join("\n\n")
        : withoutCardNumbersIn(own ?? "");
      const startLabel = "refused" in release ? held : release.confidentiality;
      const record = (
        outcome: BrowsingStartReceipt["outcome"],
        basis: BrowsingStartReceipt["basis"],
        evidence?: readonly unknown[],
      ) =>
        sessions.receipt({
          type: "start",
          at: new Date().toISOString(),
          run: context.runId,
          task: taskText,
          request,
          continues,
          needs: needs.map(({ need }) => need),
          basis,
          ...(evidence !== undefined ? { evidence: [...evidence] } : {}),
          outcome,
          label: { confidentiality: [...startLabel] },
        });
      /** Records a refusal before the starter has evaluated any need. */
      const refuseStart = async (
        reason: "label" | "no-basis" | "consent-ended",
      ) => {
        await record("refused", "none");
        for (const { need } of needs) {
          await sessions.receipt({
            type: "need",
            at: new Date().toISOString(),
            run: context.runId,
            need,
            outcome: "refused",
            reason,
            label: { confidentiality: [...startLabel] },
          });
        }
      };

      if (!sessions.consented) {
        await refuseStart("consent-ended");
        return fail("refused", BROWSING_CONSENT_ENDED);
      }
      if ("refused" in release) {
        await refuseStart("label");
        return fail("not_allowed", release.refused, held);
      }
      if (
        release.rule === "need" && !request &&
        browsingHoldsMaterialRisk(release.confidentiality)
      ) {
        await refuseStart("no-basis");
        return fail(
          "refused",
          "you have read what someone other than the person wrote, so the run's task is the person's own words: give request: true, and what the task needs of theirs as needs",
          release.confidentiality,
        );
      }
      // R-need releases the task text as a value of the start's schema, which
      // the person's words copied as the task may outgrow.
      if (release.rule === "need" && taskText.length > MAX_TASK_TEXT_LENGTH) {
        await refuseStart("no-basis");
        return fail(
          "refused",
          `the person's words run past the ${MAX_TASK_TEXT_LENGTH} characters a task may hold once you have read anything but them`,
          release.confidentiality,
        );
      }
      const earlier = continues ? await start.continuation() : undefined;
      if (continues && earlier === undefined) {
        await refuseStart("no-basis");
        return fail(
          "invalid_input",
          "there is no earlier browsing run of this conversation to go on from",
        );
      }
      // A start, and each value released for it, rests on the consent the
      // consent checker names. One that no checker judged, made while the run
      // holds a standing grant, may rest on the grant, and so ends with it.
      const [standing] = consent.standingGrants;
      let intentId = standing !== undefined
        ? `want:${standing.want}`
        : consent.intents[consent.intents.length - 1].authorizedBy;
      // The start, and each need, rests on what the starter holds, or on one
      // assessment of them together, made before anything is released.
      let basis: NeedBasis | undefined = release.rule === "prompt"
        ? "uninfluenced"
        : needBasisOf(release.held);
      let assessor: string | undefined;
      if (basis === undefined) {
        const verdict = await start.judge(
          consent,
          // The needs' schemas, too, are the starter's words. A run gone on
          // from is given the latest request alone, which is judged as the
          // task text beside the others.
          withoutCardNumbersIn(startConsentQuestion(
            consent,
            request && !continues ? undefined : taskText,
            needs.map(({ need }) => need),
          )),
          release.confidentiality,
          confinedSite(release.confidentiality) ?? null,
          context.signal,
        );
        // SPEC-PENDING https://github.com/commonfabric/specs/pull/126
        if (verdict !== undefined) {
          assessor = verdict.assessor;
          intentId = verdict.consent.intentId;
          if (!verdict.consent.grant) grant = undefined;
        }
        if (assessor === undefined) {
          await refuseStart(grantEnded() ? "consent-ended" : "no-basis");
          return fail(
            "refused",
            "you hold what pages or other people wrote, and the consent checker did not find this run within what the person asked for",
            release.confidentiality,
          );
        }
        basis = needConsented(START_NEED, intentId, assessor);
      }
      if (grantEnded()) {
        await refuseStart("consent-ended");
        return fail("refused", BROWSING_GRANT_ENDED, release.confidentiality);
      }
      // A run gone on from keeps its count and what is held for its sites.
      const prepared = sessions.prepareRun(continues);
      // A starter holding site data may supply no need, even for that site.
      // The start retains its scope but grants no separate release (BD33).
      const confidentiality = release.held;
      const scoped = confinedSite(release.held) !== undefined;
      // What a need says it is, the starter wrote: the main agent reads it as
      // it reads a task text the starter wrote, and only where it may.
      const described = !browsingHoldsMaterialRisk(release.confidentiality);
      const outcomes: ("released" | "none")[] = [];
      const released: { what?: string; value: unknown }[] = [];
      const label = [...release.confidentiality];
      // What the starter learns of each need read at a site, whether a value
      // was released, carries what its reading run observed.
      const told: CfcConfClause[] = [];
      for (const each of needs) {
        const { need, schema } = each;
        const site = need.to === "task" ? null : need.to.site;
        const needBasis = basis === "uninfluenced" || assessor === undefined
          ? basis
          : needConsented(need, intentId, assessor);
        // Every need to the task counts, whatever its outcome, and one the run
        // can no longer count is refused. The agent learns only that no value
        // was released, and the receipt why.
        const counted = site === null
          ? prepared.needs.claimTaskNeed()
          : undefined;
        if (site === null && counted === undefined) {
          await sessions.receipt({
            type: "need",
            at: new Date().toISOString(),
            run: context.runId,
            need,
            outcome: "refused",
            reason: "count",
            label: { confidentiality: [...release.confidentiality] },
          });
          outcomes.push("none");
          continue;
        }
        // A need read at a site has its candidate from a reading run there,
        // which a starter that holds a clause scoped to one site starts none
        // of, since its text goes to that site.
        let candidate = each.value;
        let author = context.runId;
        let read: readonly CfcConfClause[] = confidentiality;
        let observed: CfcConfClause[] | undefined;
        // The need's outcome tells, beside what `released` labels, what its
        // reading run observed, and so does its receipt.
        const withObserved = (
          released: readonly CfcConfClause[],
        ): CfcConfClause[] => {
          const label = [...released];
          joinClauses(label, observed ?? []);
          return label;
        };
        if (need.at !== undefined) {
          const at = need.at.site;
          const taskLabel = scoped ? undefined : personRelease(
            release.held,
            task.person,
            releasedToSiteAtom(task.person, at),
          ) ??
            (release.held.every(caveatsAlone) ? [...release.held] : undefined);
          const reads = taskLabel !== undefined && sessions.readsInScopes &&
            !grantEnded();
          const reading = reads
            ? await start.read({
              need: { ...need, at: { site: at } },
              schema,
              taskLabel,
              evidence: needDecided(at, intentId, digestOfValue(need)),
              intentId,
              ...(grant !== undefined ? { consentEnds: grant } : {}),
            }, context.signal)
            : undefined;
          if (reading === undefined) {
            if (site === null) prepared.needs.releaseTaskNeed();
            await sessions.receipt({
              type: "need",
              at: new Date().toISOString(),
              run: context.runId,
              need,
              outcome: "refused",
              reason: !sessions.readsInScopes
                ? "reading-unavailable"
                : taskLabel === undefined
                ? "label"
                : "consent-ended",
              label: { confidentiality: [...release.confidentiality] },
            });
            outcomes.push("none");
            continue;
          }
          const whole = [cfcAtom.user(task.person), ...reading.observed];
          observed = personRelease(
            whole,
            task.person,
            site === null
              ? browserTaskAtom(task)
              : releasedToSiteAtom(task.person, site),
          ) ?? whole;
          joinClauses(told, observed);
          // A reading run that failed read nothing that answers the need,
          // which then has no outcome: it is not counted, and nothing is held
          // for its site.
          if (reading.status === "failed") {
            if (site === null) prepared.needs.releaseTaskNeed();
            await sessions.receipt({
              type: "need",
              at: new Date().toISOString(),
              run: context.runId,
              need,
              outcome: "failed",
              reason: "search-failed",
              label: { confidentiality: withObserved(release.confidentiality) },
            });
            outcomes.push("none");
            continue;
          }
          if (reading.status === "found") {
            candidate = reading.value;
            author = reading.author;
            read = reading.confidentiality;
          } else {
            candidate = undefined;
          }
        }
        const checked = need.at !== undefined && candidate === undefined
          ? { error: "none was found" }
          : validateNeedValue(schema, candidate);
        // Nothing released to the task holds a payment card number: one in a
        // string is replaced by words, and a value that holds one otherwise
        // is not released (CFC §13.13.19.15). A value for one site goes
        // there by the release's own rule, whatever it holds, as a value from
        // the person's stored data does.
        const toTask = site === null;
        const candidateValue = toTask
          ? withoutCardNumbers(checked.value)
          : checked.value;
        const generalized = scoped || checked.error !== undefined ||
            (toTask && holdsCardNumber(candidateValue)) || grantEnded()
          ? undefined
          : generalizeToLevel(
            candidateValue,
            need.level,
            author,
            checked.value,
          );
        const decided = generalized === undefined
          ? undefined
          : site === null
          ? releaseNeedToTask({
            need,
            value: generalized.value,
            generalized: generalized.evidence,
            confidentiality: read,
            task,
            intentId,
            basis: needBasis,
            counted: counted ?? MAX_TASK_RELEASES,
          })
          : releaseNeedToSite({
            need,
            value: generalized.value,
            generalized: generalized.evidence,
            confidentiality: read,
            person: task.person,
            intentId,
          });
        await sessions.receipt({
          type: "need",
          at: new Date().toISOString(),
          run: context.runId,
          need,
          outcome: decided === undefined ? "none" : "released",
          ...(decided !== undefined
            ? { evidence: [...decided.integrity] }
            : {}),
          label: {
            confidentiality: withObserved(
              decided?.confidentiality ?? release.confidentiality,
            ),
          },
        });
        outcomes.push(decided === undefined ? "none" : "released");
        // The outcome of a need read at a site reaches the main agent as a
        // value would: with the task's text, or with a session at its site.
        if (observed !== undefined && site === null) {
          joinClauses(label, observed);
        }
        if (decided === undefined) {
          if (observed !== undefined && site !== null) {
            prepared.needs.holdForSite(site, {
              ...(described ? { what: need.what } : {}),
              value: null,
              confidentiality: observed,
              integrity: [{ ...needDecided(site, intentId, NONE_DIGEST) }],
            });
          }
          continue;
        }
        const valueOf = (text: string) =>
          sessions.mintRef({
            kind: "value",
            value: text,
            content: JSON.stringify(text),
            description: `the person's data for a stated need, released for ${
              site ?? "this task"
            }`,
            confidentiality: decided.confidentiality,
            release: { site, by: STATED_NEED, intentId },
          });
        // A value released to one site is entered there blind, and one a
        // page wrote is read by no main agent.
        // SPEC-PENDING https://github.com/commonfabric/specs/pull/126
        const shown = heldNeedValue(
          schema,
          decided.value,
          valueOf,
          site !== null || need.at !== undefined,
        );
        const what = described ? { what: need.what } : {};
        // A value for a site the main agent already has a locked-down session
        // bound to, adopted from the scope's earlier jobs, it is given now.
        if (
          site === null ||
          sessions.sessions.some((record) =>
            record.kind === "locked-down" && record.site === site
          )
        ) {
          released.push({ ...what, value: shown });
          joinClauses(label, withObserved(decided.confidentiality));
        } else {
          prepared.needs.holdForSite(site, {
            ...what,
            value: shown,
            confidentiality: withObserved(decided.confidentiality),
            integrity: decided.integrity.map((atom) => ({ ...atom })),
          });
        }
      }
      const withdrawn = () => {
        joinClauses(label, told);
        return fail("refused", BROWSING_GRANT_ENDED, label);
      };
      if (grantEnded()) {
        await record("refused", "none");
        return withdrawn();
      }
      // Once the runner accepts the start, a message interrupts that run.
      // Its main history is then continuable even before its first model call.
      context.signal?.throwIfAborted();
      await record(
        "started",
        release.rule === "prompt"
          ? "prompt"
          : basis === "uninfluenced"
          ? "uninfluenced"
          : "assessed",
        release.rule === "prompt" ? undefined : [
          ...needReleased(
            START_NEED,
            task,
            intentId,
            basis,
            digestOfValue(taskText),
          ),
        ],
      );
      // Withdrawal during storage still bars delivery under the grant.
      if (grantEnded()) return withdrawn();
      prepared.commit();
      const outcome = await start.runMain({
        task: released.length === 0 ? taskText : [
          taskText,
          "Values of the person's released to this task, each string as a value reference:",
          JSON.stringify(released),
        ].join("\n\n"),
        // The start carries what the starter holds, every caveat included,
        // and the label of each value given with it.
        confidentiality: label,
        ...(earlier !== undefined ? { earlier } : {}),
      }, context.signal);
      return {
        outputId,
        status: outcome.status,
        ...(outcome.answer !== undefined ? { answer: outcome.answer } : {}),
        ...(outcomes.length > 0 ? { needs: outcomes } : {}),
        cfc: {
          observedLabel: {
            confidentiality: [
              ...outcome.confidentiality,
              ...told.filter((clause) =>
                !outcome.confidentiality.some((held) =>
                  clausesEqual(held, clause)
                )
              ),
            ],
          },
        },
      };
    } finally {
      starter.release();
    }
  },
};

/** Whether `value` holds a payment card number in any string or number. */
const holdsCardNumber = (value: unknown): boolean =>
  typeof value === "string" || typeof value === "number"
    ? cardNumbersIn(String(value)).length > 0
    : Array.isArray(value)
    ? value.some(holdsCardNumber)
    : isObjectNotArray(value) &&
      Object.entries(value).some(([key, entry]) =>
        holdsCardNumber(key) || holdsCardNumber(entry)
      );

/** `text` with each payment card number in it replaced by words. */
const withoutCardNumbersIn = (text: string): string =>
  replaceCardNumbers(text, () => CARD_NUMBER_REMOVED);
