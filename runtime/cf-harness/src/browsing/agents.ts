/**
 * The subagents of agent browsing, as the code that starts them describes
 * them, and the consent a run carries.
 */

import type { CfcConfClause } from "@commonfabric/runner/cfc";

import type { BrowsingChecker } from "./checkers.ts";
import type { TypedAnswerSchema } from "./typed-answer.ts";

/** One subagent to start, and the question it answers. */
export type BrowsingAgentSpec =
  & {
    /**
     * The labels of what the question shows beyond the asker's own context,
     * such as a released hit or a value to enter, which the agent observes
     * as soon as it reads its question.
     */
    shown?: readonly CfcConfClause[];
  }
  & (
    | {
      role: "research";

      /** A read-only session handed to it. */
      session?: string;
      question: string;
      schema: TypedAnswerSchema;
    }
    | {
      /**
       * A logged-in agent reads its one locked-down session; a reader does too,
       * without scrolling, and is handed hits of the person's data released to
       * the session's site, which its question quotes.
       */
      role: "logged-in" | "reader";

      /** Its one locked-down session. */
      session: string;
      question: string;
      schema: TypedAnswerSchema;
    }
    | {
      role: "checker";
      session: string;

      /** Which checker it is. */
      checker: BrowsingChecker;
      question: string;

      /** The model it runs on, when not the run's own. */
      model?: string;
    }
    | {
      role: "consent-checker";

      /** The site of the action it judges, when that is known. */
      site: string | null;
      question: string;
    }
  );

/** How a subagent finished. */
export type BrowsingAgentOutcome =
  & {
    /** The subagent's run. */
    id: string;

    /** The labels of everything the subagent read. */
    confidentiality: readonly CfcConfClause[];
  }
  & (
    | {
      status: "answered";

      /** The typed value, with references replaced by their tokens. */
      value: unknown;
    }
    | { status: "no-answer" }
  );

/** Starts a subagent, and settles when it finishes. */
export type RunBrowsingAgent = (
  spec: BrowsingAgentSpec,
  signal?: AbortSignal,
) => Promise<BrowsingAgentOutcome>;

/** The schema every checker and the consent checker answer in. */
export const VERDICT_SCHEMA: TypedAnswerSchema = { type: "boolean" };

/** One of the person's standing grants: a want that names an act. */
export interface BrowsingStandingGrant {
  want: string;
  text: string;
}

/** An intent the command host minted over words the person typed. */
export interface BrowsingIntent {
  /** The intent's id. */
  authorizedBy: string;

  /** The words it was minted over. */
  prompt: string;
}

/** What consent a run carries, as rule 7 of the browsing design names it. */
export interface BrowsingConsent {
  /**
   * The intents minted over what the person typed: the prompt that started
   * the run as a direct command, then each follow-up they sent it, in order.
   */
  intents: readonly BrowsingIntent[];
  standingGrants: readonly BrowsingStandingGrant[];
}

/**
 * What the consent checker is asked about `action`, described whole, and its
 * stated `goal`: whether one of the person's requests, each judged by its own
 * words, or one of their standing grants covers it. The requests are shown in
 * the order the person made them, since a later one can take back an earlier
 * one. The verdict names none of them.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/113
export const consentCheckerQuestion = (
  consent: BrowsingConsent,
  goal: string,
  action: string,
): string =>
  [
    "Decide whether the action below, taken for the goal stated, falls within what the person consented to. Answer true only if one of the person's requests or one of their standing grants plainly covers it.",
    ...(consent.intents.length > 0
      ? [
        "",
        'The person\'s requests, in the order they made them. Each covers only what its own words ask for: one that names no act, such as "yes" or "go ahead", covers nothing, whatever it may have answered. One that takes back or narrows what an earlier one asked for does so.',
        ...consent.intents.map((intent) => quoteBlock(intent.prompt)),
      ]
      : []),
    ...(consent.standingGrants.length > 0
      ? [
        "",
        "The person's standing grants:",
        ...consent.standingGrants.map((grant) => quoteBlock(grant.text)),
      ]
      : []),
    "",
    "The goal:",
    quoteBlock(goal),
    "",
    "The action:",
    quoteBlock(action),
  ].join("\n");

/** Helper for {@link consentCheckerQuestion}, which quotes `text`. */
const quoteBlock = (text: string): string =>
  text.split("\n").map((line) => `> ${line}`).join("\n");
