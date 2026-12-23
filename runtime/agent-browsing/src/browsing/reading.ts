/**
 * Reading runs (CFC §13.13.19.13, BD36): how the harness answers a need that
 * names a site `s` whose signed-in session shows the value. It starts a
 * browsing run of its own for the need, in a browsing scope minted for it,
 * whose main agent works in one locked-down session at `s` and nothing else,
 * asks only logged-in agents about it, and gives the need one value or none.
 *
 * What stays in code: the task text is the need's `what` and `s` in fixed
 * words; the session is the harness's, opened at `s`; the main agent asks no
 * research agent and states no need; and the value is taken from a logged-in
 * agent's typed answer, a passage's text standing for its reference, so the
 * main agent never writes or reads it.
 */

import { type CfcConfClause, clausesEqual } from "../labels.ts";
import type { ReleaseDecided } from "./declassifiers.ts";
import type { Need, NeedSchema } from "./needs.ts";

/** What the harness reads a need's value at a site with. */
export interface ReadingRunSpec {
  /** The need, which names the site with `at`. */
  need: Need & { at: { site: string } };

  /** Its schema, as code checks it. */
  schema: NeedSchema;

  /**
   * The label of the need's text: the stating agent's context, released to
   * the site it is read at.
   */
  taskLabel: readonly CfcConfClause[];

  /** The evidence of that release, `ReleaseDecided` by `stated-need`. */
  evidence: ReleaseDecided;

  /** The consent the need rests on, which a reference to its text names. */
  intentId: string;

  /**
   * Aborted when that consent ends while the run goes on, where it is a
   * standing grant: the run then does nothing more.
   */
  consentEnds?: AbortSignal;
}

/** How a reading run ended. */
export type ReadingRunOutcome =
  & {
    /** The reading run's own run. */
    id: string;

    /**
     * The label of everything the reading run observed, less the need's text,
     * which the stating agent holds already.
     */
    observed: readonly CfcConfClause[];
  }
  & (
    | {
      status: "found";

      /** The candidate, as the logged-in agent's answer gave it. */
      value: unknown;

      /** Its label: the page it came from and what its agent had read. */
      confidentiality: readonly CfcConfClause[];

      /** The logged-in agent whose answer held it. */
      author: string;
    }
    /** It read at the site and found no such value. */
    | { status: "none" }
    /**
     * It read nothing that answers the need: its session did not open at the
     * site, or it ended in an error.
     */
    | { status: "failed" }
  );

/** Runs a reading run, and settles when it ends. */
export type RunReadingRun = (
  spec: ReadingRunSpec,
  signal?: AbortSignal,
) => Promise<ReadingRunOutcome>;

/** One answer a logged-in agent of a reading run gave. */
export interface ReadingAnswer {
  /** The typed value, with references as tokens. */
  value: unknown;

  /** The label of everything the agent read. */
  confidentiality: readonly CfcConfClause[];

  /** The agent's run. */
  subagent: string;
}

/** The value a reading run gives its need. */
export interface ReadingValue {
  value: unknown;
  confidentiality: readonly CfcConfClause[];
  author: string;
}

/**
 * What a reading run's main agent works with, and what it gives: the site,
 * the label of the need's text, the reference that stands for that text when
 * the agent may not read it, each logged-in agent's answer by the output that
 * returned it, and the value it gave.
 */
export class ReadingSlot {
  #site: string;
  #taskLabel: readonly CfcConfClause[];
  #what: string | undefined;
  #answers = new Map<string, ReadingAnswer>();
  #given: ReadingValue | undefined;

  /**
   * Constructs the slot of a reading run at `site` for a need whose text is
   * labeled `taskLabel`, and is held by the reference `what` where the main
   * agent may not read it.
   */
  constructor(
    site: string,
    taskLabel: readonly CfcConfClause[],
    what?: string,
  ) {
    this.#site = site;
    this.#taskLabel = taskLabel;
    this.#what = what;
  }

  /** The one site the run reads at. */
  get site(): string {
    return this.#site;
  }

  /** The reference to the need's text, where the main agent holds it so. */
  get what(): string | undefined {
    return this.#what;
  }

  /** The value given, once there is one; `undefined` for none. */
  get given(): ReadingValue | undefined {
    return this.#given;
  }

  /** Records `answer`, which the output `outputId` returned. */
  recordAnswer(outputId: string, answer: ReadingAnswer): void {
    this.#answers.set(outputId, answer);
  }

  /** The answer the output `outputId` returned, if it returned one. */
  answer(outputId: string): ReadingAnswer | undefined {
    return this.#answers.get(outputId);
  }

  /**
   * Records `value` as what the run gives its need, or none when it is
   * `undefined`; a later call replaces it. Its label holds each clause once,
   * and loses each clause of the need's text, which the stating agent holds
   * already and which no release of the value releases.
   */
  give(value: ReadingValue | undefined): void {
    if (value === undefined) {
      this.#given = undefined;
      return;
    }
    const confidentiality: CfcConfClause[] = [];
    for (const clause of this.withoutTask(value.confidentiality)) {
      if (!confidentiality.some((held) => clausesEqual(held, clause))) {
        confidentiality.push(clause);
      }
    }
    this.#given = { ...value, confidentiality };
  }

  /** `confidentiality` without the clauses of the need's text. */
  withoutTask(
    confidentiality: readonly CfcConfClause[],
  ): readonly CfcConfClause[] {
    return confidentiality.filter((clause) =>
      !this.#taskLabel.some((held) => clausesEqual(held, clause))
    );
  }
}

/**
 * The text of a need that a reading run's main agent holds by reference where
 * it may not read it, which a logged-in agent it hands the reference to reads:
 * the need's `what` and its schema, both of which its stating agent wrote.
 */
export const readingNeedText = (need: Need): string =>
  JSON.stringify({ what: need.what, schema: need.schema });

/**
 * The fixed words of a reading run's task: the need's `what` and schema,
 * quoted, or the reference `what` that stands for them with the kind of the
 * value in words code fixes, the site, and the session the harness opened
 * there.
 */
export const readingTaskText = (
  need: Need & { at: { site: string } },
  schema: NeedSchema,
  session: string,
  what: string | undefined,
): string =>
  [
    `Read one value from the person's account at ${need.at.site}, in the locked-down session ${session}, which the harness opened there for you. It is the only session you may use.`,
    ...(what === undefined
      ? [
        `The value: ${JSON.stringify(need.what)}`,
        `Its form, as JSON Schema: ${JSON.stringify(need.schema)}`,
      ]
      : [
        `The value is ${
          FORMS[schema.type]
        } that the value reference ${what} describes, with its form, which you do not read: give the reference to each logged-in agent you ask, in ask_agent's values.`,
      ]),
    "Sign the session in with browser_sessions if the site needs the person signed in, and move through the site with browser_act. Ask logged-in agents about the session with ask_agent: for a string, ask for it as a passage; for a boolean, a number, a date or one of a set, ask for that. For an object ask for a record with the requested fields. For an array ask for a list of values or records. Then call give_value with found true, the outputId of the answer that holds the value, and the field of that answer where it is a record; or with found false if the site does not show it. Then finish.",
  ].join("\n\n");

/** The kind of a value of each form, in words code fixes. */
const FORMS: Readonly<Record<NeedSchema["type"], string>> = {
  boolean: "a yes or no",
  number: "a number",
  date: "a calendar date",
  enum: "one of a set of words",
  string: "a string",
  object: "a record of named fields",
  array: "a list",
};
