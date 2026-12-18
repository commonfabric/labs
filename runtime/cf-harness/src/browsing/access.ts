/**
 * What one run may do in its browsing scope: its role, the sessions it may
 * address, and, for a subagent, the answer it owes and what it has seen. The
 * tools read this, and nothing a model writes changes it.
 */

import type { CfcConfClause } from "@commonfabric/runner/cfc";

import type {
  BrowserHostPage,
  HarnessBrowserHost,
} from "../contracts/browser-host.ts";
import type { BrowsingReceipt } from "../contracts/browsing-receipt.ts";
import type { BrowsingStandingGrant } from "./agents.ts";
import type { Need, NeedSchema } from "./needs.ts";
import type { ReadingSlot } from "./reading.ts";
import type { BrowsingScopeRecord } from "./scope-record.ts";
import { BrowsingSessions } from "./sessions.ts";
import { MAX_PASSAGE_LENGTH, type TypedAnswerSchema } from "./typed-answer.ts";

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
  #texts: (BrowsingPageRead & { text: string })[] = [];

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

  /**
   * Records the sites a result on `page` reported.
   */
  notePage(page: BrowserHostPage): void {
    for (const site of page.sites ?? []) this.#sites.add(site);
  }

  /**
   * Records `text`, which a read of `page`'s content showed the agent at
   * `observedAt`, under `confidentiality`, so that a passage the agent
   * selects from it can be found, when the page is on one site and has no
   * frame of another, so that the text is that site's. `credentialed` says
   * whether the session is locked-down, and `written` whether an agent of the
   * run may have put text into the session. The page's address and whether it
   * loaded securely are the host's, as the result reported them; an address
   * the host gave by its origin alone is none.
   */
  notePageText(
    page: BrowserHostPage,
    text: string,
    confidentiality: readonly CfcConfClause[],
    { credentialed, observedAt, written }: {
      credentialed: boolean;
      observedAt: string;
      written: boolean;
    },
  ): void {
    const { site } = page;
    if (
      site !== null && site !== undefined &&
      (page.sites ?? [site]).every((each) => each === site)
    ) {
      // A host reports a document opened from a handle's value by its origin
      // alone, which is no address of the page.
      const shown = page.url.split("#")[0];
      const url = URL.parse(shown)?.origin === shown
        ? undefined
        : addressOf(page.url);
      this.#texts.push({
        text,
        site,
        confidentiality,
        ...(url !== undefined ? { url } : {}),
        ...(page.tls === true ? { secure: true as const } : {}),
        credentialed,
        observedAt,
        written,
      });
    }
  }

  /**
   * Where the agent was shown `passage`: the latest read whose text holds
   * it, white space aside, with the passage as that read shows it, its line
   * breaks included, and as it is compared, each run of white space one
   * space, or `undefined` when no read showed it. Where the read's white
   * space takes the passage as shown past {@link MAX_PASSAGE_LENGTH}, it is
   * kept as compared, which the agent's own text bounds.
   */
  passageSource(
    passage: string,
  ): (BrowsingPageRead & { passage: string; spaced: string }) | undefined {
    const wanted = spaced(passage);
    if (wanted === "") return undefined;
    const read = this.#texts.findLast(({ text }) =>
      spaced(text).includes(wanted)
    );
    if (read === undefined) return undefined;
    const { text, ...facts } = read;
    const shown = asShown(text, wanted);
    return {
      ...facts,
      passage: [...shown].length <= MAX_PASSAGE_LENGTH ? shown : wanted,
      spaced: wanted,
    };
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

/**
 * What the harness recorded of one read of a page's content: the page's
 * site, the label of what the read showed, the page's address without its
 * fragment where the host gave more than its origin, whether the host
 * reported that it loaded over https with a certificate it accepted, whether
 * the session is locked-down, when, and whether an agent of the run may have
 * put text into its session.
 */
export interface BrowsingPageRead {
  site: string;
  confidentiality: readonly CfcConfClause[];
  url?: string;
  secure?: true;
  credentialed: boolean;
  observedAt: string;
  written: boolean;
}

/** What a run may do in its browsing scope. */
export type BrowsingAccess =
  | {
    role: "main";
    sessions: BrowsingSessions;

    /**
     * For the main agent of a reading run (CFC BD36), the site it reads at,
     * the answers it was given, and the value it gives its need.
     */
    reading?: ReadingSlot;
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

    /**
     * Set for a reader that may scroll all the same: one of a reading run,
     * whose only released value is its need's text, which was released to
     * the session's site before the run started (CFC BD36).
     */
    scrolls?: true;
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

  /**
   * Aborted when the standing grant ends while the run goes on: when the
   * person retires its want or withdraws its stance.
   */
  standingGrantEnds?: AbortSignal;

  /**
   * Aborted when the browsing scope ends while the run goes on: when the want
   * of its latest job is no longer live.
   */
  scopeEnds?: AbortSignal;

  /** The person, as a DID: the subject of a locked-down session's label. */
  person?: string;

  /** The browsing scope, which the jobs of one conversation share. */
  browsingScope?: string;

  /** The record of that scope, kept for its later jobs. */
  scopeRecord?: BrowsingScopeRecord;

  /** Where the run's browsing receipts go. */
  onReceipt?: (receipt: BrowsingReceipt) => void | Promise<void>;

  /**
   * Whether the host keeps the browsing scopes the harness mints for reading
   * runs (CFC BD36): what it declared as `"scopes": true`.
   */
  readingScopes?: boolean;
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
      ...(inputs.standingGrantEnds !== undefined
        ? { standingGrantEnds: inputs.standingGrantEnds }
        : {}),
      ...(inputs.scopeEnds !== undefined
        ? { scopeEnds: inputs.scopeEnds }
        : {}),
      ...(inputs.onReceipt !== undefined
        ? { onReceipt: inputs.onReceipt }
        : {}),
      ...(inputs.readingScopes === true ? { readingScopes: true } : {}),
    }),
  };
};

/** `text` with each run of white space one space, and none at its ends. */
const spaced = (text: string): string => text.replace(/\s+/g, " ").trim();

/**
 * The run of `text` that `wanted`, which has each run of white space one
 * space, stands for, with the white space `text` has there.
 */
const asShown = (text: string, wanted: string): string =>
  new RegExp(
    wanted.split(" ").map((word) => word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"))
      .join("\\s+"),
  ).exec(text)?.[0] ?? wanted;

/**
 * `url` without its fragment, which never reached the network, and without
 * a user name or password, which a display must not show; or none, where
 * `url` does not parse, since what it holds cannot then be told apart.
 */
const addressOf = (url: string): string | undefined => {
  const parsed = URL.parse(url);
  if (parsed === null) return undefined;
  parsed.hash = "";
  parsed.username = "";
  parsed.password = "";
  return parsed.href;
};
