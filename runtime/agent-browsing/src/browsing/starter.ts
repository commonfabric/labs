/**
 * Browsing runs that a job's own agent starts (CFC §13.13.19.13, BD33).
 *
 * Nothing decides before a job starts whether it will browse. The job's agent
 * works as any job's agent does, and where it judges that the web is needed it
 * starts a browsing run: a main agent of the arrangement, as a child, with a
 * task text. That agent is the run's starter. The start is a release of the
 * task text, which the sites the run visits observe, and it carries the
 * starter's context:
 *
 * - Where the starter has observed only the person's words that its consent
 *   covers, R-prompt covers the task text, whether the person wrote it or the
 *   starter reworded it.
 * - Otherwise the start is also a need to the task that the starter states and
 *   supplies, released by R-need with a basis. It takes no `Generalized`
 *   evidence and counts toward no limit. The main agent's observation policy
 *   refuses a task text that carries the material-risk caveat, so a starter
 *   that has read what someone else wrote names the person's own words as the
 *   task, which code copies, and gives the rest as needs whose values it
 *   supplies.
 *
 * The run's answer returns to the starter with its whole label (BD35).
 */

import {
  CFC_ATOM_TYPE,
  CFC_CONCEPT_KIND,
  cfcAtom,
} from "@commonfabric/api/cfc";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import {
  browserTaskAtom,
  browsingCeilingAdmits,
  browsingCeilingOf,
  browsingPromptConfidentiality,
  type BrowsingTask,
  isResourceOf,
  joinClauses,
  RELEASED_TO_SITE_CLASS,
  URL_ADDRESS_CLASS,
  WEB_ACCOUNT_DATA_CLASS,
} from "../cfc-browsing.ts";
import type { HarnessCfcModelContext } from "../contracts/cfc-model-context.ts";
import {
  type HarnessTranscriptMessage,
  inspectHarnessTranscriptPairing,
} from "../contracts/transcript.ts";
import {
  type CfcConfClause,
  clauseAlternatives,
  type IFCLabel,
} from "../labels.ts";
import type { BrowsingConsent, BrowsingConsentVerdict } from "./agents.ts";
import { personRelease } from "./declassifiers.ts";
import type { Need } from "./needs.ts";
import type { RunReadingRun } from "./reading.ts";
import type { BrowsingSessions } from "./sessions.ts";

/** The longest task text a starter may write. */
export const MAX_TASK_TEXT_LENGTH = 4000;

/**
 * The start as a need (BD33): its `what` is the task, its `to` the task, and
 * its value the task text, a string.
 */
export const START_NEED: Need = {
  what: "the task the browsing run is to do",
  level: "as the task text states it",
  schema: { type: "string", maxLength: MAX_TASK_TEXT_LENGTH },
  why: "to start a browsing run for the person's request",
  to: "task",
};

/** The run a starter may continue, as its record holds it. */
export interface BrowsingRunRecord {
  /** Its transcript, to its last complete turn, without turn-local notes. */
  transcript: HarnessTranscriptMessage[];

  /** The label of everything in that transcript. */
  modelContext: HarnessCfcModelContext;
}

/** A browsing run to start. */
export interface BrowsingRunSpec {
  /** What the main agent is first told: its task text and released values. */
  task: string;

  /** The label of that, which the main agent's context starts with. */
  confidentiality: readonly CfcConfClause[];

  /** The run it goes on from, if it goes on from one. */
  earlier?: BrowsingRunRecord;
}

/** How a browsing run ended. */
export interface BrowsingRunOutcome {
  /**
   * `answered` with the main agent's final answer to the person,
   * `no-answer` when it ended without one, or `interrupted` when the person
   * sent the job a message while it worked.
   */
  status: "answered" | "no-answer" | "interrupted";
  answer?: string;

  /** The label of everything the main agent read, and so of its answer. */
  confidentiality: readonly CfcConfClause[];
}

/** What `start_browsing` works with, which the prompt loop supplies. */
export interface BrowsingStartContext {
  starter: BrowsingStarter;

  /** Whether the job's agent has observed the output of any tool. */
  observedOutput: boolean;

  /** The latest run of the conversation, when the starter may go on from it. */
  continuation: () => Promise<BrowsingRunRecord | undefined>;

  /**
   * Asks the consent checker `question`, which shows `consent` and tells what
   * `told` labels, with the ceiling of `site`'s checker, and settles with its
   * verdict when it named a consent the run still holds.
   */
  judge: (
    consent: BrowsingConsent,
    question: string,
    told: readonly CfcConfClause[],
    site: string | null,
    signal?: AbortSignal,
  ) => Promise<BrowsingConsentVerdict | undefined>;

  /** Runs `spec`'s main agent as a child, and settles when it ends. */
  runMain: (
    spec: BrowsingRunSpec,
    signal?: AbortSignal,
  ) => Promise<BrowsingRunOutcome>;

  /**
   * Reads a need's value at the site it names, in a reading run of the job's
   * browsing scope (CFC BD36), and settles when the run ends.
   */
  read: RunReadingRun;
}

/** What a job's agent may start browsing runs with. */
export interface BrowsingStarterOptions {
  /**
   * The job's browsing scope, made from the person's consent to the words
   * that started the job.
   */
  sessions: BrowsingSessions;

  /** Those words, as a model may read them. */
  words: string;

  /**
   * Whether the job's agent was given anything beyond those words and text
   * fixed by the harness: instructions, context, attachments, inputs, a
   * result schema, a preloaded skill, or the transcript of an earlier run.
   */
  givenMore: boolean;
}

/** A job's agent's means of starting browsing runs; see the module header. */
export class BrowsingStarter {
  #sessions: BrowsingSessions;
  #words: string[];
  #givenMore: boolean;
  #running = false;
  #mainLabel: (() => IFCLabel | undefined) | undefined;

  /** Constructs the starter `options` describes. */
  constructor(options: BrowsingStarterOptions) {
    this.#sessions = options.sessions;
    this.#words = [options.words];
    this.#givenMore = options.givenMore;
  }

  /** The job's browsing scope, which every run it starts shares. */
  get sessions(): BrowsingSessions {
    return this.#sessions;
  }

  /**
   * The latest words of the person's that the job's consent covers: the
   * words that started the job, or the latest message they sent it with an
   * intent, as a model may read them.
   */
  get latestWords(): string {
    return this.#words[this.#words.length - 1];
  }

  /**
   * The person's words that the job's consent covers, oldest first: the
   * words that started the job, then each message they sent it with an
   * intent, as a model may read them.
   */
  get words(): readonly string[] {
    return this.#words;
  }

  /**
   * Whether the job's agent has been given anything beyond the person's
   * words that the consent covers.
   */
  get givenMore(): boolean {
    return this.#givenMore;
  }

  /**
   * Takes a message the person sent the job, and returns its words as a model
   * may read them. A message with the intent the command host minted over it
   * is consent for what a run does from then on; one without is not, and the
   * job's agent has then been given words no consent covers.
   */
  noteMessage(words: string, authorizedBy: string | undefined): string {
    if (authorizedBy === undefined) {
      this.#givenMore = true;
      return this.#sessions.referenceCards(words, false);
    }
    const consented = this.#sessions.addIntent({ authorizedBy, prompt: words });
    this.#words.push(consented);
    return consented;
  }

  /**
   * Marks a run as running, and says whether none was: a job runs one
   * browsing run at a time.
   */
  claim(): boolean {
    if (this.#running) {
      return false;
    }
    this.#running = true;
    return true;
  }

  /**
   * The label of the model context of the running run's main agent, while
   * one runs.
   */
  get mainLabel(): IFCLabel | undefined {
    return this.#mainLabel?.();
  }

  /** Records how to read the running run's main agent's label. */
  noteMain(read: () => IFCLabel | undefined): void {
    this.#mainLabel = read;
  }

  /** Marks the running run as ended. */
  release(): void {
    this.#running = false;
    this.#mainLabel = undefined;
  }
}

/**
 * The person's data, and the caveats of text someone else wrote, that a job's
 * agent holds from what it was given beyond the person's words: such text
 * carries no label, and may hold anything of theirs and anything another
 * party wrote.
 */
export const givenMoreConfidentiality = (person: string): CfcConfClause[] => {
  const source = cfcAtom.resource("JobContext", person);
  return [
    cfcAtom.user(person),
    cfcAtom.caveat(CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened, source),
    cfcAtom.caveat(CFC_CONCEPT_KIND.PromptInfluence, source),
  ];
};

/** How a start is released, or why it is refused. */
export type StartRelease =
  | {
    /** R-prompt covers the task text. */
    rule: "prompt";

    /** What the starter holds: the person's words. */
    held: CfcConfClause[];
    confidentiality: CfcConfClause[];
  }
  | {
    /** The start is a need to the task, which R-need releases. */
    rule: "need";

    /** What the starter holds, as it holds it. */
    held: CfcConfClause[];

    /** That, released to the task. */
    confidentiality: CfcConfClause[];
  }
  | { refused: string };

/**
 * How a run that a starter holding `held` starts in `task` is released.
 * `onlyWords` says whether the starter has observed nothing but the person's
 * words that its consent covers, and text fixed by the harness. The label
 * test of §13.13.19.8 applies: a starter that holds a clause the person may
 * not add to starts no run. A clause scoped to one site, the person's account
 * data there or a value released to it, is not released to the task: the
 * main agent holds it as it is, and is confined to that site (CFC
 * §13.13.19.4). Such a clause starts a run only where each of its
 * alternatives is the person's. A clause the main agent's ceiling does not admit refuses the
 * start.
 */
export const startReleaseOf = (
  task: BrowsingTask,
  held: readonly CfcConfClause[],
  onlyWords: boolean,
  givenMore: boolean,
): StartRelease => {
  const words = browsingPromptConfidentiality(task);
  if (onlyWords && held.length === 0 && !givenMore) {
    return { rule: "prompt", held: [words], confidentiality: [words] };
  }
  const whole: CfcConfClause[] = [words];
  joinClauses(whole, held);
  if (givenMore) joinClauses(whole, givenMoreConfidentiality(task.person));
  const scoped = whole.filter(isSiteScoped);
  if (confinedSite(scoped) === null) {
    return { refused: "you hold data scoped to more than one site" };
  }
  const released = personRelease(
    whole.filter((clause) => !isSiteScoped(clause)),
    task.person,
    browserTaskAtom(task),
  );
  if (
    released === undefined ||
    !scoped.every((clause) => isPersonsAlone(clause, task.person))
  ) {
    return { refused: "you hold data that is not the person's to release" };
  }
  const confidentiality = [...released, ...scoped];
  return browsingCeilingAdmits(
      confidentiality,
      browsingCeilingOf("main"),
      task,
    )
    ? { rule: "need", held: whole, confidentiality }
    : { refused: "you hold data that no browsing run may hold" };
};

/**
 * The site that `atom` scopes someone's data to: their account data there, a
 * value released to it, or an address for it.
 */
const scopedSiteOf = (atom: unknown): string | undefined =>
  (isResourceOf(atom, WEB_ACCOUNT_DATA_CLASS) ||
      isResourceOf(atom, RELEASED_TO_SITE_CLASS) ||
      isResourceOf(atom, URL_ADDRESS_CLASS)) &&
    isObjectNotArray(atom.scope) && typeof atom.scope.site === "string"
    ? atom.scope.site
    : undefined;

/** The sites that the alternatives of `clause` scope data to. */
const scopedSitesOf = (clause: CfcConfClause): string[] =>
  clauseAlternatives(clause).flatMap((atom) => scopedSiteOf(atom) ?? []);

/**
 * Whether every alternative of `clause` is `person`'s: their `User` atom, or
 * their data scoped to one site.
 */
const isPersonsAlone = (clause: CfcConfClause, person: string): boolean =>
  clauseAlternatives(clause).every((atom) =>
    isObjectNotArray(atom) && atom.subject === person &&
    (atom.type === CFC_ATOM_TYPE.User || scopedSiteOf(atom) !== undefined)
  );

/** Whether an alternative of `clause` names a site. */
const isSiteScoped = (clause: CfcConfClause): boolean =>
  scopedSitesOf(clause).length > 0;

/**
 * The site that the clauses scoped to one site among `confidentiality` name,
 * `null` when they name several, or `undefined` when there are none.
 */
export const confinedSite = (
  confidentiality: readonly CfcConfClause[],
): string | null | undefined => {
  const sites = new Set(confidentiality.flatMap(scopedSitesOf));
  return sites.size === 0 ? undefined : sites.size === 1 ? [...sites][0] : null;
};

/**
 * The record of a run, as `artifacts` holds it, when a starter in `task` may
 * continue it: it browsed for the same person in the same browsing scope, and
 * the label of everything in its transcript was kept with it.
 */
export const continuableRun = (
  artifacts: {
    runState: {
      browses?: BrowsingTask;
      cfcModelContext?: HarnessCfcModelContext;
    };
    transcript?: readonly HarnessTranscriptMessage[];
  },
  task: BrowsingTask,
): BrowsingRunRecord | undefined => {
  const { browses, cfcModelContext } = artifacts.runState;
  const transcript = artifacts.transcript ?? [];
  if (
    browses === undefined || browses.person !== task.person ||
    browses.browsingScope !== task.browsingScope ||
    cfcModelContext === undefined || transcript.length === 0
  ) {
    return undefined;
  }
  return {
    transcript: transcript.slice(
      0,
      inspectHarnessTranscriptPairing(transcript).safeBoundary,
    ).filter((message) => message.role !== "user" || !message.turnLocal),
    modelContext: cfcModelContext,
  };
};
