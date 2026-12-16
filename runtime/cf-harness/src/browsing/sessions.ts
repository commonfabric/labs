/**
 * The harness's view of a run's browsing scope: the sessions open in the
 * browser host, what the host last reported of each, and the references
 * agents pass between them. One instance serves a root run and every
 * subagent it starts, since they all address the same host.
 *
 * The harness never computes a site. It records the sites the host reported,
 * and compares those strings. It addresses only sessions the scope's main
 * agents opened, since a host older than sessions ignores a session name and
 * would act in its one unnamed session.
 */

import type { CfcConfClause, IFCLabel } from "@commonfabric/runner/cfc";

import {
  type BrowserHostOperation,
  type BrowserHostPage,
  browserHostPageFitsSession,
  type BrowserHostRequest,
  type BrowserHostResult,
  type BrowserHostSessionKind,
  type BrowserHostUrlRef,
  type HarnessBrowserHost,
  isBrowserHostSessionName,
  scopedBrowserHost,
} from "../contracts/browser-host.ts";
import type { BrowsingReceipt } from "../contracts/browsing-receipt.ts";
import type { BrowsingConsent, BrowsingIntent } from "./agents.ts";
import {
  type BrowserObservedPassageAtom,
  type BrowsingCeiling,
  browsingCeilingAdmits,
  browsingHoldsPersonsState,
  browsingPromptConfidentiality,
  browsingResultConfidentiality,
  browsingSentConfidentiality,
  type BrowsingTask,
  urlAddressAtom,
  webAccountDataConfidentiality,
} from "../cfc-browsing.ts";
import {
  cardNumbersIn,
  describeCardNumber,
  replaceCardNumbers,
} from "./card-numbers.ts";
import { MAX_TASK_RELEASES } from "./needs.ts";
import { MAX_TYPED_ANSWER_PASSAGES } from "./typed-answer.ts";
import { type BrowsingScopeRecord, MemoryScopeRecord } from "./scope-record.ts";

/** A passage reference cited in an answer, `[[passage-<id>]]`. */
const PASSAGE_CITATION = /\[\[(passage-[0-9a-f-]{36})\]\]/g;

/** What the harness records of one open session. */
export interface BrowsingSessionRecord {
  readonly name: string;
  readonly kind: BrowserHostSessionKind;

  /**
   * The bound site of a locked-down session, or the site of a read-only
   * session's first address.
   */
  readonly site: string | null;

  /** Whether a locked-down session is away, as the host last reported. */
  readonly away: boolean;

  /** The sites of the last page the host reported, or the session's own. */
  readonly sites: readonly string[];

  /**
   * Whether the last page the host reported of a locked-down session on its
   * bound site loaded over https with a certificate the engine verified,
   * which is what lets the person's data on the site go to it.
   */
  readonly verified: boolean;

  /**
   * The sites other than its own where a locked-down session may hold the
   * person's state, as the host last reported, or `every` site.
   */
  readonly accountSites: "every" | readonly string[];
}

/** A reference to an element of one locked-down session's page. */
export interface BrowsingNodeRef {
  kind: "node";
  session: string;

  /** The host's ref, as the logged-in agent's snapshot gave it. */
  ref: string;
  confidentiality: readonly CfcConfClause[];
}

/**
 * A reference to an address the host minted for a session's `get url`, whose
 * holder learns its site and not the address. One a locked-down session
 * minted opens only in that session; one a read-only session minted opens in
 * any session of the scope.
 */
export interface BrowsingUrlRef {
  kind: "url";
  site: string | null;
  target: BrowserHostUrlRef;

  /** The session that minted it. */
  session: string;

  /** Whether it opens in any session, since a read-only session minted it. */
  opensAnywhere: boolean;
  confidentiality: readonly CfcConfClause[];
}

/**
 * A value of the person's data that was released. A hit that `loom search`
 * released to one site holds text to enter into a page there, when the hit
 * has one, and what the hit holds, which a reader agent on that site may
 * read. The value of a stated need is released to one site in the same way,
 * or to the run's task, and is then entered on any site of the task and
 * quoted to a research agent.
 */
export interface BrowsingValueRef {
  kind: "value";

  /** The text to enter, for a hit that has one. */
  value?: string;

  /** The hit, as JSON, for an agent that reads it. */
  content: string;

  /** What the value is, in words the host may show the person. */
  description: string;
  confidentiality: readonly CfcConfClause[];

  /**
   * Whom the hit was released to, by which declassifier, and under which
   * consent: the intent's id, or `want:<id>` for a standing grant. A `site`
   * of `null` is the run's task: every site the task visits, for the value
   * of a stated need (CFC §13.13.19.13).
   */
  release: { site: string | null; by: string; intentId: string };
}

/**
 * A payment card number the person wrote, which no model reads: only an input
 * into a card-number field of a locked-down session enters it, released to
 * that session's site (R-card).
 */
export interface BrowsingCardRef {
  kind: "card";

  /** The number's digits. */
  digits: string;

  /** What the number is, in words that name no more of it than its end. */
  description: string;

  /**
   * The consents whose words hold the number, each an intent's id or
   * `want:<id>`: the input that enters it is one that the consent checker
   * found one of them covers.
   */
  consents: string[];
}

/**
 * A run of page text a subagent selected for the person to be shown (CFC
 * BD34). In the run only the person's display resolves it: no model, site
 * or session reads its text. After the run, a later job of the same person
 * reads it where its ceiling admits `confidentiality` (CFC BD35).
 */
export interface BrowsingPassageRef {
  kind: "passage";

  /** The text, as the read showed it, line breaks included. */
  text: string;

  /** The site of the page the text was selected from. */
  site: string;

  /** What the subagent had read when it selected the text. */
  confidentiality: readonly CfcConfClause[];

  /**
   * What the text lets a reader believe of where it came from: absent where
   * an agent of the run ran a script in the document, gave it input or handed
   * it to the person, since the text may then be the run's own (CFC BD34).
   */
  observed?: BrowserObservedPassageAtom;

  /**
   * The address of the page the text was read on, without its fragment,
   * under `confidentiality` and the address's own clause, which the person's
   * display admits and no other reader does (CFC BD24, BD34). Absent where
   * the host reported the page by its origin alone, as it does a document
   * opened from a handle's value.
   */
  address?: { url: string; confidentiality: readonly CfcConfClause[] };
}

/** One reference an agent holds by its token. */
export type BrowsingRef =
  | BrowsingNodeRef
  | BrowsingUrlRef
  | BrowsingValueRef
  | BrowsingPassageRef
  | BrowsingCardRef;

/**
 * A value a run's starter released to one site (CFC BD33), which the main
 * agent is given once it has a locked-down session bound to that site.
 */
export interface BrowsingHeldValue {
  /**
   * What the value is, as the need said, where the main agent may read words
   * the starter wrote.
   */
  what?: string;

  /**
   * The value, with each string as a value reference, or `null` where a need
   * read at the site's account found none (CFC BD36), which tells the main
   * agent that outcome.
   */
  value: unknown;

  /** The label of the value and of its presence. */
  confidentiality: readonly CfcConfClause[];

  /** The evidence of its release. */
  integrity: NonNullable<IFCLabel["integrity"]>;
}

/** How a run's browsing scope is set up. */
export interface BrowsingSessionsOptions {
  /** The person whose browsing it is, as a DID. */
  person: string;

  /**
   * The browsing scope, which the jobs of one conversation share; a scope of
   * this run's own when absent.
   */
  browsingScope?: string;

  /** The scope's record, kept for its later jobs; this run's own if absent. */
  scopeRecord?: BrowsingScopeRecord;

  /**
   * The person's consent when the run starts: an intent minted from their
   * prompt, or a standing grant. Each follow-up they send adds its intent. A
   * run without any does not browse.
   */
  consent: BrowsingConsent;

  /**
   * Aborted when the standing grant in `consent` ends. From then on no check
   * accepts it, and a request to the person that the run made under it is
   * withdrawn if the person has not answered it.
   */
  standingGrantEnds?: AbortSignal;

  /**
   * Aborted when all of `consent` ends: for a reading run whose need rests on
   * a standing grant, when that grant does. From then on the run holds no
   * consent, and a request to the person it made is withdrawn if the person has
   * not answered it.
   */
  consentEnds?: AbortSignal;

  /**
   * Aborted when the browsing scope ends. From then on the run lists, finds
   * and reaches none of the scope's locked-down sessions, and opens none.
   */
  scopeEnds?: AbortSignal;

  /** Where the run's receipts go. */
  onReceipt?: (receipt: BrowsingReceipt) => void | Promise<void>;

  /** Mints the part of a session name that keeps it unique in the scope. */
  mintNameSuffix?: () => string;

  /**
   * Whether the host keeps the browsing scopes the harness mints for reading
   * runs (CFC BD36), as it declared when the job started.
   */
  readingScopes?: boolean;
}

/** Why a run that holds none of the person's consent does nothing more. */
export const BROWSING_CONSENT_ENDED =
  "the person's consent to this run has ended";

/** Why a run whose browsing scope ended does nothing more there. */
export const BROWSING_SCOPE_ENDED = "the browsing scope has ended";

/** Why what rested on a standing grant that ended is not done. */
export const BROWSING_GRANT_ENDED =
  "the standing grant this rested on has ended";

/** The harness's record of a browsing scope; see the module header. */
export class BrowsingSessions {
  #host: HarnessBrowserHost;
  #options: Omit<BrowsingSessionsOptions, "consent">;
  #sessions = new Map<string, BrowsingSessionRecord>();
  #refs = new Map<string, BrowsingRef>();

  /** The token of each payment card number the person wrote, by its digits. */
  #cards = new Map<string, string>();
  #standingGrants: BrowsingConsent["standingGrants"];
  #intents: BrowsingIntent[];
  #record: BrowsingScopeRecord;

  /**
   * The operation that asks the person to act in each session, until it ends.
   */
  #asked = new Map<string, Promise<unknown>>();

  /**
   * The sessions an open was sent for whose result never came, since the run
   * stopped waiting for it, which the host may have opened all the same.
   */
  #unanswered = new Set<string>();

  /** What the person declined in this job, with the labels of their answers. */
  #declined = new Map<string, readonly CfcConfClause[]>();
  #task: BrowsingTask;

  /** How many needs to its task this run has counted. */
  #taskNeeds = 0;

  /** The values the run's starter released to each site, until delivered. */
  #heldForSites = new Map<string, BrowsingHeldValue[]>();

  /**
   * The documents of each session that an agent of the run ran a script in,
   * gave input or handed to the person (CFC BD34): `every` one where the host
   * does not name them, and `next` the one the host reports next, as for a
   * session taken over from an earlier job.
   */
  #written = new Map<
    string,
    { every: boolean; next: boolean; documents: Set<string> }
  >();

  /**
   * The document each session last showed, as the host named it, or `null`
   * where it named none.
   */
  #documents = new Map<string, string | null>();

  /**
   * Constructs the record of a scope whose sessions `host` holds. It adopts
   * the sessions the scope's earlier jobs left open, which therefore hold the
   * person's account data.
   *
   * @throws Error when `options.consent` has no source.
   */
  constructor(host: HarnessBrowserHost, options: BrowsingSessionsOptions) {
    const { intents, standingGrants } = options.consent;
    if (intents.length === 0 && standingGrants.length === 0) {
      throw new Error("a run without the person's consent does not browse");
    }
    this.#host = host;
    // The consent's words as the person wrote them are not kept.
    const { consent: _written, ...kept } = options;
    this.#options = kept;
    this.#intents = intents.map((intent) => ({
      ...intent,
      prompt: this.#holdCards(intent.prompt, intent.authorizedBy),
    }));
    this.#standingGrants = standingGrants.map((grant) => ({
      ...grant,
      text: this.#holdCards(grant.text, `want:${grant.want}`),
    }));
    // The number that only the grant's words hold is discarded with it.
    options.standingGrantEnds?.addEventListener(
      "abort",
      () => this.#discardCards(),
      { once: true },
    );
    this.#discardCards();
    this.#record = options.scopeRecord ?? new MemoryScopeRecord();
    this.#task = {
      person: options.person,
      browsingScope: options.browsingScope ?? crypto.randomUUID(),
    };
    for (const { name, site } of this.#record.sessions()) {
      const session = newRecord(name, "locked-down", site);
      this.#sessions.set(name, session);
      this.holdAccountData(session);
      this.#written.set(name, {
        every: false,
        next: true,
        documents: new Set(),
      });
    }
  }

  /** Whose browsing this is, and in which scope, as labels name them. */
  get task(): BrowsingTask {
    return this.#task;
  }

  /** The label of words the person gave the run, all of which consent. */
  get promptConfidentiality(): CfcConfClause {
    return browsingPromptConfidentiality(this.#task);
  }

  /** The person a locked-down session's label names. */
  get person(): string {
    return this.#task.person;
  }

  /**
   * The `https` site of each of `hosts`, no more than one `site-of` may ask
   * about, in order, or `null` for a host with none, as the browser host
   * reports them: the harness computes no site. When the host cannot answer,
   * no host has a site.
   */
  async siteOf(
    hosts: readonly string[],
    signal?: AbortSignal,
  ): Promise<(string | null)[]> {
    const result = await this.perform(undefined, {
      action: "site-of",
      hosts: [...hosts],
    }, signal);
    return result.status === "ok" ? result.sites : hosts.map(() => null);
  }

  /**
   * Whether the host keeps the browsing scopes the harness mints, so that a
   * need may be read at a site (CFC BD36).
   */
  get readsInScopes(): boolean {
    return this.#options.readingScopes === true;
  }

  /**
   * The record of `scope`, a browsing scope minted for a reading run (CFC
   * BD36), whose every request reaches the host in that scope. It holds the
   * consent this run holds now, a standing grant only until it ends, and loses
   * all of it when `consentEnds` is aborted, the end of the standing grant its
   * need rests on, if it rests on one. It ends with this run's browsing scope,
   * and records its receipts where this run does; it shares no session,
   * reference or count with this run, and is kept for no later job.
   *
   * @throws Error when `scope` is not a scope the harness mints.
   */
  readingScope(scope: string, consentEnds?: AbortSignal): BrowsingSessions {
    const {
      standingGrantEnds,
      scopeEnds,
      onReceipt,
    } = this.#options;
    return new BrowsingSessions(scopedBrowserHost(this.#host, scope), {
      person: this.person,
      browsingScope: scope,
      consent: this.consent,
      ...(standingGrantEnds !== undefined ? { standingGrantEnds } : {}),
      ...(consentEnds !== undefined ? { consentEnds } : {}),
      ...(scopeEnds !== undefined ? { scopeEnds } : {}),
      ...(onReceipt !== undefined ? { onReceipt } : {}),
    });
  }

  /**
   * Closes every session this record holds, and every one it sent an open
   * for whose result never came, whatever the person's consent and the run's
   * signal now say, and forgets each: what ends a reading run ends its
   * sessions. A session the host has already ended is forgotten too, and one
   * the host cannot be reached about stays listed.
   */
  async closeAll(): Promise<void> {
    const names = new Set([...this.#sessions.keys(), ...this.#unanswered]);
    await Promise.allSettled(
      [...names].map(async (name) => {
        const result = await this.#host.perform({
          session: name,
          operation: { action: "session-close" },
        });
        if (result.status === "ok" || result.status === "session-ended") {
          this.#sessions.delete(name);
          this.#unanswered.delete(name);
          this.#record.closed(name);
        }
      }),
    );
  }

  /** Whether the run holds any of the person's consent. */
  get consented(): boolean {
    const { intents, standingGrants } = this.consent;
    return intents.length > 0 || standingGrants.length > 0;
  }

  /** The person's consent, as it stands: without what of it has ended. */
  get consent(): BrowsingConsent {
    if (this.#options.consentEnds?.aborted) {
      return { intents: [], standingGrants: [] };
    }
    return {
      intents: [...this.#intents],
      standingGrants: this.#options.standingGrantEnds?.aborted
        ? []
        : this.#standingGrants,
    };
  }

  /**
   * Aborted when the standing grant the run holds now ends; `undefined` when
   * it holds none. What is judged against the run's consent while it holds one
   * may rest on it.
   */
  get standingGrantEnds(): AbortSignal | undefined {
    return this.consent.standingGrants.length > 0
      ? this.#options.standingGrantEnds
      : undefined;
  }

  /**
   * Whether this run holds the consent `intentId` names: one of its intents,
   * or `want:<id>` for its standing grant.
   */
  holdsConsent(intentId: string): boolean {
    const { intents, standingGrants } = this.consent;
    return intents.some((intent) => intent.authorizedBy === intentId) ||
      standingGrants.some((grant) => `want:${grant.want}` === intentId);
  }

  /**
   * Adds the intent the command host minted over a follow-up the person
   * sent, which is consent for what the run does from then on, and returns
   * its words as a model may read them ({@link referenceCards}).
   */
  addIntent(intent: BrowsingIntent): string {
    const prompt = this.#holdCards(intent.prompt, intent.authorizedBy);
    this.#intents.push({ ...intent, prompt });
    return prompt;
  }

  /**
   * `text`, words of the person's, with each payment card number in it
   * replaced by the token of the {@link BrowsingCardRef} that holds it, so
   * that no model reads the number, where the run has the person's consent to
   * the words (`consented`). The run holds only the numbers its consents'
   * words hold. A number in words without consent, or one the run does not
   * hold, is replaced by words that say only what it was, since no input of
   * this run may enter it.
   */
  // SPEC-PENDING https://github.com/commonfabric/specs/pull/126
  referenceCards(text: string, consented: boolean): string {
    return replaceCardNumbers(text, (digits) => {
      const token = consented ? this.#cards.get(digits) : undefined;
      const description = describeCardNumber(digits);
      return token === undefined
        ? `[${description}, which this run cannot enter]`
        : `[${description}: ${token}]`;
    });
  }

  /**
   * Helper for the consents, which holds each payment card number in
   * `text`, the words of the consent `intentId`, as a {@link BrowsingCardRef}
   * that consent covers, and returns `text` as a model may read it
   * ({@link referenceCards}).
   */
  #holdCards(text: string, intentId: string): string {
    for (const { digits } of cardNumbersIn(text)) {
      const token = this.#cards.get(digits);
      const held = token === undefined ? undefined : this.cardRef(token);
      if (held === undefined) {
        this.#cards.set(
          digits,
          this.mintRef({
            kind: "card",
            digits,
            description: describeCardNumber(digits),
            consents: [intentId],
          }),
        );
      } else if (!held.consents.includes(intentId)) {
        held.consents.push(intentId);
      }
    }
    return this.referenceCards(text, true);
  }

  /**
   * Helper that discards each payment card number whose consents the run no
   * longer holds, with its reference.
   */
  #discardCards(): void {
    for (const [digits, token] of this.#cards) {
      const held = this.cardRef(token);
      if (
        held === undefined ||
        !held.consents.some((intentId) => this.holdsConsent(intentId))
      ) {
        this.#cards.delete(digits);
        this.#refs.delete(token);
      }
    }
  }

  /** Whether an agent of `ceiling` may observe what is labeled so. */
  admits(
    ceiling: BrowsingCeiling,
    confidentiality: readonly CfcConfClause[],
  ): boolean {
    return browsingCeilingAdmits(
      confidentiality,
      ceiling,
      this.#task,
    );
  }

  /**
   * Every session the scope's main agents opened and did not close, whatever
   * became of it since, which only an operation on it tells: read-only ones
   * until the job ends, and locked-down ones until the scope does.
   */
  get sessions(): readonly BrowsingSessionRecord[] {
    return [...this.#sessions.values()].filter(({ kind }) =>
      this.#reachable(kind)
    );
  }

  /** The one of {@link sessions} named `name`, if there is one. */
  session(name: string): BrowsingSessionRecord | undefined {
    const session = this.#sessions.get(name);
    return session !== undefined && this.#reachable(session.kind)
      ? session
      : undefined;
  }

  /**
   * A name for a new session, at random: unique in the browsing scope, since
   * an earlier job of the scope may have left sessions open.
   */
  newSessionName(kind: BrowserHostSessionKind): string {
    const suffix = this.#options.mintNameSuffix?.() ?? crypto.randomUUID();
    const name = `${kind === "read-only" ? "web" : "site"}-${suffix}`;
    if (!isBrowserHostSessionName(name) || this.#sessions.has(name)) {
      throw new Error(`the session name ${name} cannot be used`);
    }
    return name;
  }

  /**
   * Performs `operation` in the session `session` names, unless the run has
   * been stopped, and records what the result says about the session: that it
   * opened, closed, went away, came back, loaded over verified TLS, or may hold
   * the person's state. A page that does not fit the session it came from, its
   * kind and bound site, is no result, and comes back as `failed`.
   * Operations on one session reach the host in the order this is called,
   * which is the order the host performs them in. While an operation asks
   * the person to act in the session, no other of the run reaches the host
   * there, and each comes back as `failed`. A run that no longer holds any of
   * the person's consent sends nothing. An operation that rests on a standing
   * grant, because the consent checker named it (`grant`, its
   * {@link standingGrantEnds} then) or because the whole run does, is not sent
   * once the grant has ended, and one that asks the person comes back as
   * `failed` if the grant ends before they answer.
   */
  async perform<O extends BrowserHostOperation>(
    session: string | undefined,
    operation: O,
    signal?: AbortSignal,
    grant?: AbortSignal,
  ): Promise<BrowserHostResult<O>> {
    signal?.throwIfAborted();
    const kind = operation.action === "session-open"
      ? operation.kind
      : session === undefined
      ? "read-only"
      : this.#sessions.get(session)?.kind;
    if (!this.#reachable(kind)) {
      return { status: "failed", message: BROWSING_SCOPE_ENDED };
    }
    if (!this.consented) {
      return { status: "failed", message: BROWSING_CONSENT_ENDED };
    }
    const ends = grant ?? this.#options.consentEnds;
    if (ends?.aborted === true) {
      return { status: "failed", message: BROWSING_GRANT_ENDED };
    }
    const withdrawn = asksThePerson(operation) ? ends : undefined;
    const signals = [signal, withdrawn].filter((given) => given !== undefined);
    const send = (request: BrowserHostRequest<O>) =>
      settle(
        this.#host.perform(request, AbortSignal.any(signals)),
        withdrawn,
        signal,
      );
    if (session === undefined) {
      return await send({ operation });
    }
    if (this.#asked.has(session)) {
      return {
        status: "failed",
        message: "the person has been asked to act in the session",
      };
    }
    const writes = writesInto(operation);
    if (writes) this.#writeInto(session, this.#documents.get(session));
    const sent = send({
      session,
      ...(this.#holdsAccountData(session)
        ? { holdsAccount: true as const }
        : {}),
      operation,
    });
    if (asksThePerson(operation)) this.#asked.set(session, sent);
    if (operation.action === "session-open") this.#unanswered.add(session);
    let result: BrowserHostResult<O>;
    try {
      result = await sent;
    } finally {
      if (this.#asked.get(session) === sent) this.#asked.delete(session);
    }
    this.#unanswered.delete(session);
    // A session that has ended is closed by closing it, as any other is.
    if (
      operation.action === "session-close" &&
      (result.status === "ok" || result.status === "session-ended")
    ) {
      this.#sessions.delete(session);
      this.#record.closed(session);
      this.#written.delete(session);
      this.#documents.delete(session);
      return result;
    }
    if ("session" in result) {
      this.#written.delete(session);
      this.#documents.delete(session);
      const { kind, site } = result.session;
      this.#sessions.set(session, newRecord(session, kind, site));
      if (kind === "locked-down" && site !== null) {
        this.#record.opened({ name: session, site });
      }
    }
    const known = this.#sessions.get(session);
    if (known === undefined) {
      return result;
    }
    const account = "account" in result ? result.account : undefined;
    if (account === undefined || account.input || account.signOn) {
      this.holdAccountData(known);
    }
    const noted: BrowsingSessionRecord = {
      ...known,
      accountSites: account?.sites ?? "every",
    };
    this.#sessions.set(session, noted);
    if ("page" in result && result.page !== undefined) {
      if (!browserHostPageFitsSession(result.page, known)) {
        return misfit(result.page);
      }
      this.#notePage(noted, result.page);
      this.#noteDocument(session, result.page, writes);
    }
    return result;
  }

  /**
   * Whether an agent of the run may have run a script in the document `page`
   * shows in the session named `name`, given it input or handed it to the
   * person, so that text read on it may be the run's own (CFC BD34).
   */
  wroteInto(name: string, page: BrowserHostPage): boolean {
    const written = this.#written.get(name);
    if (written === undefined) return false;
    if (written.every || written.next) return true;
    return page.document === undefined
      ? written.documents.size > 0
      : written.documents.has(page.document);
  }

  /**
   * Helper for {@link perform}, which records that the document `document`
   * of the session `name` was written into: `undefined` where no page of it
   * has been reported yet, and `null` where the host names no documents.
   */
  #writeInto(name: string, document: string | null | undefined): void {
    const written = this.#written.get(name) ??
      { every: false, next: false, documents: new Set<string>() };
    if (document === undefined) written.next = true;
    else if (document === null) written.every = true;
    else written.documents.add(document);
    this.#written.set(name, written);
  }

  /**
   * Helper for {@link perform}, which records the document `page` shows, and
   * that it was written into when the operation that reported it wrote, or
   * when it is the one a written `next` waited for. An away page shows no
   * document of the session's.
   */
  #noteDocument(name: string, page: BrowserHostPage, wrote: boolean): void {
    if (page.away === true) return;
    const document = page.document ?? null;
    this.#documents.set(name, document);
    const written = this.#written.get(name);
    if (wrote || written?.next === true) {
      if (written !== undefined) written.next = false;
      this.#writeInto(name, document);
    }
  }

  /**
   * Records, before it is done, that an operation sends what is labeled `sent`
   * to the session named `name`, whose label gains the task's words and the
   * caveats of it, and the person's account data when it holds their state on
   * a site.
   */
  noteSent(name: string, sent: readonly CfcConfClause[]): void {
    this.#record.join(name, browsingSentConfidentiality(sent, this.#task));
    const session = this.#sessions.get(name);
    if (session !== undefined && browsingHoldsPersonsState(sent)) {
      this.holdAccountData(session);
    }
  }

  /**
   * Records, before it starts, that `session` may hold the person's state at
   * its bound site, if it is locked down: it holds their account data.
   */
  holdAccountData(session: BrowsingSessionRecord): void {
    if (session.kind === "locked-down" && session.site !== null) {
      this.#record.join(session.name, [
        webAccountDataConfidentiality(this.person, session.site),
      ]);
    }
  }

  /** The label of the session named `name`, which each result from it carries. */
  sessionLabelOf(name: string): readonly CfcConfClause[] {
    return this.#record.labelOf(name);
  }

  /**
   * Records, before it does, that the main agent, whose context is labeled
   * `confidentiality`, opens or closes a session: that a session exists tells
   * of what it decided from.
   */
  noteScope(confidentiality: readonly CfcConfClause[]): void {
    this.#record.join(
      undefined,
      browsingSentConfidentiality(confidentiality, this.#task),
    );
  }

  /** The label of which sessions the scope has. */
  get scopeLabel(): readonly CfcConfClause[] {
    return this.#record.labelOf(undefined);
  }

  /**
   * The confidentiality of a result from `session` observed on `page`, or on
   * the last page the host reported of it when there is no page.
   */
  confidentialityOf(
    session: BrowsingSessionRecord,
    page: BrowserHostPage | undefined,
  ): CfcConfClause[] {
    return browsingResultConfidentiality(
      page?.sites ?? this.#latest(session).sites,
      this.sessionLabelOf(session.name),
    );
  }

  /**
   * The confidentiality of the page's own content in such a result, which,
   * beside that of the fields the harness fixes, the sites, and the URL
   * references, holds the person's account data at each site of the page where
   * the session may hold their state.
   */
  contentConfidentialityOf(
    session: BrowsingSessionRecord,
    page: BrowserHostPage | undefined,
  ): CfcConfClause[] {
    const { accountSites, sites: last } = this.#latest(session);
    const sites = session.kind === "locked-down"
      ? (page?.sites ?? last).filter((site) =>
        site !== session.site &&
        (accountSites === "every" || accountSites.includes(site))
      )
      : [];
    return [
      ...this.confidentialityOf(session, page),
      ...sites.map((site) => webAccountDataConfidentiality(this.person, site)),
    ];
  }

  /**
   * Holds the URL reference `target`, which the host minted for `session`'s
   * `get url` on `page`, and returns its token. Its label is the result's,
   * `confidentiality`, and its address's: an address goes only to its own
   * site, so one on a host with no site goes nowhere.
   */
  mintUrlRef(
    session: BrowsingSessionRecord,
    page: BrowserHostPage,
    target: BrowserHostUrlRef,
    confidentiality: readonly CfcConfClause[],
  ): string {
    const site = page.site ?? null;
    return this.mintRef({
      kind: "url",
      site,
      target,
      session: session.name,
      opensAnywhere: session.kind === "read-only",
      confidentiality: [
        ...confidentiality,
        urlAddressAtom(this.person, site ?? "null"),
      ],
    });
  }

  /** Holds `ref` under a new token, and returns the token. */
  mintRef(ref: BrowsingRef): string {
    // A token no agent can guess, so an agent holds only those it was given.
    const token = `${ref.kind}-${crypto.randomUUID()}`;
    this.#refs.set(token, ref);
    return token;
  }

  /** The node reference `token` names, if it names one. */
  nodeRef(token: string): BrowsingNodeRef | undefined {
    const ref = this.#refs.get(token);
    return ref?.kind === "node" ? ref : undefined;
  }

  /** The URL reference `token` names, if it names one. */
  urlRef(token: string): BrowsingUrlRef | undefined {
    const ref = this.#refs.get(token);
    return ref?.kind === "url" ? ref : undefined;
  }

  /**
   * The payment card reference `token` names, if it names one: words of the
   * person's that the run still has consent to hold its number.
   */
  cardRef(token: string): BrowsingCardRef | undefined {
    const ref = this.#refs.get(token);
    return ref?.kind === "card" ? ref : undefined;
  }

  /** The passage reference `token` names, if it names one. */
  passageRef(token: string): BrowsingPassageRef | undefined {
    const ref = this.#refs.get(token);
    return ref?.kind === "passage" ? ref : undefined;
  }

  /** Whether `token` names a reference of any kind this run holds. */
  holdsRef(token: string): boolean {
    return this.#refs.has(token);
  }

  /** The value reference `token` names, if it names one. */
  valueRef(token: string): BrowsingValueRef | undefined {
    const ref = this.#refs.get(token);
    return ref?.kind === "value" ? ref : undefined;
  }

  /**
   * The passages `text`, the main agent's answer to the person, cites as
   * `[[passage-<id>]]`, each once, in the order first cited, at most
   * {@link MAX_TYPED_ANSWER_PASSAGES} of them.
   */
  passagesIn(text: string): (BrowsingPassageRef & { ref: string })[] {
    const cited: (BrowsingPassageRef & { ref: string })[] = [];
    for (const [, token] of text.matchAll(PASSAGE_CITATION)) {
      const ref = this.#refs.get(token);
      if (
        ref?.kind === "passage" && !cited.some((held) => held.ref === token) &&
        cited.length < MAX_TYPED_ANSWER_PASSAGES
      ) {
        cited.push({ ...ref, ref: token });
      }
    }
    return cited;
  }

  /**
   * Whether `text` names a passage this run holds: a passage reference is
   * valid only in the main agent's answer to the person (CFC BD34).
   */
  namesPassage(text: string): boolean {
    // However it is spelled, a token's hexadecimal digits name it.
    const digits = text.toLowerCase().replace(/[^0-9a-f]/g, "");
    for (const [token, ref] of this.#refs) {
      if (
        ref.kind === "passage" &&
        digits.includes(token.slice("passage-".length).replaceAll("-", ""))
      ) {
        return true;
      }
    }
    return false;
  }

  /**
   * Settles once the person has answered the request of this run to act in the
   * session `name`, or it has ended, or at once when there is none. A tool that
   * reads a session waits for it before it decides what its agent may observe
   * there or send.
   */
  async answered(name: string): Promise<void> {
    await Promise.allSettled([this.#asked.get(name)]);
  }

  /**
   * Records that the person, whose answer is labeled `confidentiality`, declined
   * a request of `kind` on `site`.
   */
  noteDeclined(
    kind: string,
    site: string,
    confidentiality: readonly CfcConfClause[],
  ): void {
    this.#declined.set(`${kind} ${site}`, confidentiality);
  }

  /**
   * The label of the person's answer, when they declined a request of `kind`
   * on `site` in this job.
   */
  declined(kind: string, site: string): readonly CfcConfClause[] | undefined {
    return this.#declined.get(`${kind} ${site}`);
  }

  /**
   * How many needs to its task this run has counted: each that has an
   * outcome, a value or none, and each whose search is still under way.
   */
  get taskNeeds(): number {
    return this.#taskNeeds;
  }

  /**
   * Counts one more need to the task, before anything is searched for it, and
   * returns how many were counted before it, or `undefined` when the run can
   * count no more (CFC §13.13.19.13). It does not wait, so needs stated at
   * once are counted one at a time.
   */
  claimTaskNeed(): number | undefined {
    if (this.#taskNeeds >= MAX_TASK_RELEASES) {
      return undefined;
    }
    return this.#taskNeeds++;
  }

  /** Gives back the count of a need whose search came to no outcome. */
  releaseTaskNeed(): void {
    this.#taskNeeds -= 1;
  }

  /**
   * Starts another run in the scope, whose starter's job these sessions are
   * (CFC BD33): it has counted no need to its task, and nothing is held for
   * its sites. What the person declined in the job's earlier runs stays
   * declined.
   */
  startRun(): void {
    this.#taskNeeds = 0;
    this.#heldForSites.clear();
  }

  /**
   * Holds `value`, a reference to a value the run's starter released to
   * `site`, until the main agent opens a locked-down session bound to that
   * site: a main agent that holds a released value opens no session.
   */
  holdForSite(site: string, value: BrowsingHeldValue): void {
    this.#heldForSites.set(site, [
      ...this.#heldForSites.get(site) ?? [],
      value,
    ]);
  }

  /** Takes the values held for `site`, which are then held no longer. */
  takeHeldForSite(site: string): BrowsingHeldValue[] {
    const held = this.#heldForSites.get(site) ?? [];
    this.#heldForSites.delete(site);
    return held;
  }

  /** Records `receipt` for the person to inspect. */
  async receipt(receipt: BrowsingReceipt): Promise<void> {
    await this.#options.onReceipt?.(receipt);
  }

  /**
   * Helper, which says whether the run may still reach a session of `kind`:
   * a locked-down one only until the browsing scope ends.
   */
  #reachable(kind: BrowserHostSessionKind | undefined): boolean {
    return kind === "read-only" || this.#options.scopeEnds?.aborted !== true;
  }

  /** Helper, which returns the latest record of `session`. */
  #latest(session: BrowsingSessionRecord): BrowsingSessionRecord {
    return this.#sessions.get(session.name) ?? session;
  }

  /** Helper for {@link perform}: whether `name` holds account data. */
  #holdsAccountData(name: string): boolean {
    return browsingHoldsPersonsState(this.sessionLabelOf(name));
  }

  /**
   * Helper for {@link perform}, which records whether a session is away, and
   * whether its page on its site loaded over verified TLS.
   */
  #notePage(known: BrowsingSessionRecord, page: BrowserHostPage): void {
    const away = page.away === true;
    this.#sessions.set(known.name, {
      ...known,
      away,
      sites: page.sites ?? [page.site ?? "null"],
      verified: away
        ? known.verified
        : page.tls === true && page.site === known.site,
    });
  }
}

/**
 * Whether `operation` may put text into its session's document that the page
 * did not: a script, input, or a hand-off to the person.
 */
const writesInto = (operation: BrowserHostOperation): boolean =>
  operation.action === "evaluate" || operation.action === "fill" ||
  operation.action === "type" || operation.action === "select" ||
  operation.action === "press" || asksThePerson(operation);

/** Whether `operation` asks the person to do something, and waits for them. */
export const asksThePerson = (operation: BrowserHostOperation): boolean =>
  operation.action === "handoff" ||
  (operation.action === "sign-in" && operation.from === "owner");

/**
 * Helper for {@link BrowsingSessions.perform}: the host's answer to `sent`, or
 * `failed` when the end of the standing grant it was asked under, `ends`,
 * withdrew it.
 */
const settle = async <O extends BrowserHostOperation>(
  sent: Promise<BrowserHostResult<O>>,
  ends: AbortSignal | undefined,
  signal: AbortSignal | undefined,
): Promise<BrowserHostResult<O>> => {
  try {
    return await sent;
  } catch (error) {
    if (ends?.aborted !== true || signal?.aborted === true) throw error;
    return { status: "failed", message: BROWSING_GRANT_ENDED };
  }
};

/** Helper for {@link BrowsingSessions}, which describes a session just found. */
const newRecord = (
  name: string,
  kind: BrowserHostSessionKind,
  site: string | null,
): BrowsingSessionRecord => ({
  name,
  kind,
  site,
  away: false,
  sites: [site ?? "null"],
  verified: false,
  accountSites: [],
});

/** Helper for {@link BrowsingSessions.perform}: a page of the wrong kind. */
const misfit = <O extends BrowserHostOperation>(
  page: BrowserHostPage,
): BrowserHostResult<O> => ({
  status: "failed",
  message: "the browser host reported a page that does not fit the session",
  page,
});
