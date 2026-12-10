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

import type { CfcConfClause } from "@commonfabric/runner/cfc";

import {
  type BrowserHostOperation,
  type BrowserHostPage,
  browserHostPageFitsSession,
  type BrowserHostResult,
  type BrowserHostSessionKind,
  type BrowserHostUrlRef,
  type HarnessBrowserHost,
  isBrowserHostSessionName,
} from "../contracts/browser-host.ts";
import type { BrowsingReceipt } from "../contracts/browsing-receipt.ts";
import type { BrowsingConsent, BrowsingIntent } from "./agents.ts";
import {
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
import { replaceCardNumbers } from "./card-numbers.ts";
import { type BrowsingScopeRecord, MemoryScopeRecord } from "./scope-record.ts";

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
 * on a locked-down session enters it, released to that session's site.
 */
export interface BrowsingCardRef {
  kind: "card";

  /** The number's digits. */
  digits: string;

  /** What the number is, in words that name no more of it than its end. */
  description: string;
}

/** One reference an agent holds by its token. */
export type BrowsingRef =
  | BrowsingNodeRef
  | BrowsingUrlRef
  | BrowsingValueRef
  | BrowsingCardRef;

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

  /** Where the run's receipts go. */
  onReceipt?: (receipt: BrowsingReceipt) => void | Promise<void>;

  /** Mints the part of a session name that keeps it unique in the scope. */
  mintNameSuffix?: () => string;
}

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

  /** What the person declined in this run, with the labels of their answers. */
  #declined = new Map<string, readonly CfcConfClause[]>();
  #task: BrowsingTask;

  /** How many values this run has released to its task. */
  #releasedToTask = 0;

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
      prompt: this.referenceCards(intent.prompt, true),
    }));
    this.#standingGrants = standingGrants.map((grant) => ({
      ...grant,
      text: this.referenceCards(grant.text, true),
    }));
    this.#record = options.scopeRecord ?? new MemoryScopeRecord();
    this.#task = {
      person: options.person,
      browsingScope: options.browsingScope ?? crypto.randomUUID(),
    };
    for (const { name, site } of this.#record.sessions()) {
      const session = newRecord(name, "locked-down", site);
      this.#sessions.set(name, session);
      this.holdAccountData(session);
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

  /** The person's consent, as it stands. */
  get consent(): BrowsingConsent {
    return {
      intents: [...this.#intents],
      standingGrants: this.#standingGrants,
    };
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
    const prompt = this.referenceCards(intent.prompt, true);
    this.#intents.push({ ...intent, prompt });
    return prompt;
  }

  /**
   * `text`, words of the person's, with each payment card number in it
   * replaced by the token of a {@link BrowsingCardRef}, so that no model reads
   * the number, when the run has the person's consent to the words
   * (`consented`); a number the run already holds keeps its token. In words
   * without consent, each number is replaced by words that say only what it
   * was, since no input of this run may enter it.
   */
  // SPEC-PENDING https://github.com/commonfabric/specs/pull/113
  referenceCards(text: string, consented: boolean): string {
    return replaceCardNumbers(text, (digits) => {
      const description = `the payment card number the person wrote, ending ${
        digits.slice(-4)
      }`;
      if (!consented) {
        return `[${description}, which this run cannot enter]`;
      }
      let token = this.#cards.get(digits);
      if (token === undefined) {
        token = this.mintRef({ kind: "card", digits, description });
        this.#cards.set(digits, token);
      }
      return `[${description}: ${token}]`;
    });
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
   * became of it since, which only an operation on it tells.
   */
  get sessions(): readonly BrowsingSessionRecord[] {
    return [...this.#sessions.values()];
  }

  /** The one of {@link sessions} named `name`, if there is one. */
  session(name: string): BrowsingSessionRecord | undefined {
    return this.#sessions.get(name);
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
   * there, and each comes back as `failed`.
   */
  async perform<O extends BrowserHostOperation>(
    session: string | undefined,
    operation: O,
    signal?: AbortSignal,
  ): Promise<BrowserHostResult<O>> {
    signal?.throwIfAborted();
    if (session === undefined) {
      return await this.#host.perform({ operation }, signal);
    }
    if (this.#asked.has(session)) {
      return {
        status: "failed",
        message: "the person has been asked to act in the session",
      };
    }
    const sent = this.#host.perform(
      {
        session,
        ...(this.#holdsAccountData(session)
          ? { holdsAccount: true as const }
          : {}),
        operation,
      },
      signal,
    );
    if (asksThePerson(operation)) this.#asked.set(session, sent);
    let result: BrowserHostResult<O>;
    try {
      result = await sent;
    } finally {
      if (this.#asked.get(session) === sent) this.#asked.delete(session);
    }
    // A session that has ended is closed by closing it, as any other is.
    if (
      operation.action === "session-close" &&
      (result.status === "ok" || result.status === "session-ended")
    ) {
      this.#sessions.delete(session);
      this.#record.closed(session);
      return result;
    }
    if ("session" in result) {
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
    }
    return result;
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

  /** The payment card reference `token` names, if it names one. */
  cardRef(token: string): BrowsingCardRef | undefined {
    const ref = this.#refs.get(token);
    return ref?.kind === "card" ? ref : undefined;
  }

  /** The value reference `token` names, if it names one. */
  valueRef(token: string): BrowsingValueRef | undefined {
    const ref = this.#refs.get(token);
    return ref?.kind === "value" ? ref : undefined;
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
   * on `site` in this run.
   */
  declined(kind: string, site: string): readonly CfcConfClause[] | undefined {
    return this.#declined.get(`${kind} ${site}`);
  }

  /** How many values this run has released to its task for stated needs. */
  get releasedToTask(): number {
    return this.#releasedToTask;
  }

  /** Records that this run released one more value to its task. */
  noteReleasedToTask(): void {
    this.#releasedToTask += 1;
  }

  /** Records `receipt` for the person to inspect. */
  async receipt(receipt: BrowsingReceipt): Promise<void> {
    await this.#options.onReceipt?.(receipt);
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

/** Whether `operation` asks the person to do something, and waits for them. */
export const asksThePerson = (operation: BrowserHostOperation): boolean =>
  operation.action === "handoff" ||
  (operation.action === "sign-in" && operation.from === "owner");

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
