/**
 * What one run may do in its browsing scope: its role, the sessions it may
 * address, and, for a subagent, the answer it owes and what it has seen. The
 * tools read this, and nothing a model writes changes it.
 */

import type {
  BrowserHostPage,
  HarnessBrowserHost,
} from "../contracts/browser-host.ts";
import type { BrowsingReceipt } from "../contracts/browsing-receipt.ts";
import type { BrowsingStandingGrant } from "./agents.ts";
import type { Need, NeedSchema } from "./needs.ts";
import type { BrowsingScopeRecord } from "./scope-record.ts";
import { BrowsingSessions } from "./sessions.ts";
import type { TypedAnswerSchema } from "./typed-answer.ts";

/**
 * The answer a browsing subagent owes, and what it has seen that its answer
 * may name: the sites its results reported, and the URL references its
 * `get url` calls gave it.
 */
export class BrowsingAnswerSlot {
  #schema: TypedAnswerSchema;
  #answer: { value: unknown } | undefined;
  #sites = new Set<string>();
  #urlTokens = new Set<string>();

  /** Constructs a slot for an answer of `schema`. */
  constructor(schema: TypedAnswerSchema) {
    this.#schema = schema;
  }

  /** The schema the answer must match. */
  get schema(): TypedAnswerSchema {
    return this.#schema;
  }

  /** The accepted answer, once there is one. */
  get answer(): { value: unknown } | undefined {
    return this.#answer;
  }

  /** Records `value` as the answer; a later answer replaces it. */
  recordAnswer(value: unknown): void {
    this.#answer = { value };
  }

  /** Records the sites a result on `page` reported. */
  notePage(page: BrowserHostPage): void {
    for (const site of page.sites ?? []) this.#sites.add(site);
  }

  /** Records that the agent was given the URL reference `token`. */
  noteUrlToken(token: string): void {
    this.#urlTokens.add(token);
  }

  /** Whether a result the agent was shown reported `site`. */
  sawSite(site: string): boolean {
    return this.#sites.has(site);
  }

  /** Whether the agent was given the URL reference `token`. */
  holdsUrlToken(token: string): boolean {
    return this.#urlTokens.has(token);
  }
}

/** What a run may do in its browsing scope. */
export type BrowsingAccess =
  | {
    role: "main";
    sessions: BrowsingSessions;
  }
  | {
    role: "research";
    sessions: BrowsingSessions;

    /** The read-only session it was handed, if any. */
    handed?: string;
    answer: BrowsingAnswerSlot;
  }
  | {
    /**
     * A logged-in agent reads its session and may scroll it; a reader, which
     * was handed values released to the session's site, may not, since a
     * scroll would send them to the site; a checker judges one action.
     */
    role: "logged-in" | "reader" | "checker";
    sessions: BrowsingSessions;

    /** Its one locked-down session. */
    session: string;
    answer: BrowsingAnswerSlot;
  }
  | {
    role: "consent-checker";
    sessions: BrowsingSessions;
    answer: BrowsingAnswerSlot;
  }
  | {
    /**
     * The finder answers with `{ found: true, value }` or with
     * `{ found: false }`. `answer` accepts a value that fits its need's schema
     * once code has brought it to its need's level, and records the value as
     * the finder wrote it; `state_need` reduces and checks it again. Its
     * slot's own schema is not used.
     */
    role: "finder";
    sessions: BrowsingSessions;
    answer: BrowsingAnswerSlot;
    need: Need;
    schema: NeedSchema;
  };

/** What an embedder supplies for the main agent's browsing. */
export interface MainBrowsingInputs {
  /** The id of the intent minted from the person's prompt, if one was. */
  authorizedBy?: string;

  /** The person's standing grants. */
  standingGrants?: readonly BrowsingStandingGrant[];

  /** The person, as a DID: the subject of a locked-down session's label. */
  person?: string;

  /** The browsing scope, which the jobs of one conversation share. */
  browsingScope?: string;

  /** The record of that scope, kept for its later jobs. */
  scopeRecord?: BrowsingScopeRecord;

  /** Where the run's browsing receipts go. */
  onReceipt?: (receipt: BrowsingReceipt) => void | Promise<void>;
}

/**
 * The main agent's access to `host`'s sessions, from what the embedder
 * supplied, or `undefined` for a run that may not browse. `prompt` is what
 * starts the run when it is a direct command. A run may browse only when the
 * person consented to exactly those words, which are then released to the
 * browsing task: an `authorizedBy` intent was minted from them, or they are
 * the words of the want the standing grant names. A job runs at most one
 * want, so more than one standing grant counts as none.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/113
export const mainBrowsingAccess = (
  host: HarnessBrowserHost,
  inputs: MainBrowsingInputs,
  prompt: string | undefined,
): Extract<BrowsingAccess, { role: "main" }> | undefined => {
  const { authorizedBy, person } = inputs;
  const grants = inputs.standingGrants ?? [];
  const standingGrants = grants.length === 1 && grants[0].text === prompt
    ? grants
    : [];
  if (
    person === undefined || prompt === undefined ||
    (authorizedBy === undefined && standingGrants.length === 0)
  ) {
    return undefined;
  }
  return {
    role: "main",
    sessions: new BrowsingSessions(host, {
      person,
      ...(inputs.browsingScope !== undefined
        ? { browsingScope: inputs.browsingScope }
        : {}),
      ...(inputs.scopeRecord !== undefined
        ? { scopeRecord: inputs.scopeRecord }
        : {}),
      consent: {
        intents: authorizedBy !== undefined ? [{ authorizedBy, prompt }] : [],
        standingGrants,
      },
      ...(inputs.onReceipt !== undefined
        ? { onReceipt: inputs.onReceipt }
        : {}),
    }),
  };
};
