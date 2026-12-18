/**
 * The CFC labels of agent browsing: what a result from a browser host's
 * session carries, what may be sent to a site, and what each agent's read
 * ceiling admits.
 *
 * Every decision here follows the CFC specification's §13.13.19, "Browsing in
 * Separate Sessions". A label here adds clauses, and a release admits only the
 * alternatives it names. The person's words, which carry no label elsewhere,
 * are labeled theirs and released to the task they state, since a run starts
 * only with words they consented with. The decisions that admit more, the
 * agents' observing the person's account data and released values and the main
 * agent's acting, are made only in a run whose embedder hands the harness a
 * browsing scope, which the agent runner does for a job that browses in its
 * host's sessions.
 */

import {
  CFC_ATOM_TYPE,
  CFC_CONCEPT_KIND,
  cfcAtom,
} from "@commonfabric/api/cfc";
import {
  type CfcConfClause,
  type CfcObservedConfidentiality,
  clauseAlternatives,
  clausesEqual,
  type IFCLabel,
} from "@commonfabric/runner/cfc";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import type { BrowsingAgentRole } from "./contracts/browsing-receipt.ts";

/**
 * The resource class of what a locked-down session shows once it may hold the
 * person's state: data of the person's account on the session's site.
 */
export const WEB_ACCOUNT_DATA_CLASS = "web-account-data";

/**
 * The resource class a declassifier adds, as an alternative to every clause
 * of a hit of the person's data, when it releases the hit to one site.
 */
export const RELEASED_TO_SITE_CLASS = "released-to-site";

/**
 * The resource class of the address behind a URL reference, which goes only
 * to its own site.
 */
export const URL_ADDRESS_CLASS = "url-address";

/**
 * The resource class that releases the person's words to every site the
 * sessions of one browsing scope contact, for the task the words state.
 */
export const BROWSER_TASK_CLASS = "browser-task";

/**
 * The resource class of a payment card number the person wrote, scoped to the
 * consent whose words hold it, which no agent's ceiling admits.
 */
export const CARD_NUMBER_CLASS = "card-number";

/** Whose browsing a run does, and in which browsing scope. */
export interface BrowsingTask {
  /** The person, as a DID. */
  person: string;

  /** The browsing scope, which a conversation's jobs share. */
  browsingScope: string;
}

/** How a page with no site is named in a label. */
const NO_SITE = "null";

/** The caveat kinds every page carries, for each of its sites. */
export const PAGE_CAVEAT_KINDS = [
  CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened,
  CFC_CONCEPT_KIND.PromptInfluence,
] as const;

/**
 * The caveat of `kind` on what a page on `site` shows: the material risk that
 * its text and pixels carry instructions, or their influence on a decision.
 */
export const browsingPageCaveat = (
  site: string,
  kind: typeof PAGE_CAVEAT_KINDS[number] =
    CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened,
): CfcConfClause => cfcAtom.caveat(kind, cfcAtom.resource("WebPage", site));

/**
 * The alternative that scopes the person's account data to `site`, which the
 * clause {@link webAccountDataConfidentiality} holds beside them.
 */
export const webAccountDataAtom = (
  person: string,
  site: string,
): CfcConfClause => cfcAtom.resource(WEB_ACCOUNT_DATA_CLASS, person, { site });

/**
 * The confidentiality of the person's account data on `site`: theirs, or
 * scoped to that site, so that a reader whose ceiling admits the person
 * observes it as it observes their other data, and an agent whose ceiling
 * admits that site's account data observes it without admitting the person.
 * Neither alternative releases it to another site: no rule here allows the
 * person's principal to a site, and no declassifier has a rule for a value
 * read in a session.
 */
export const webAccountDataConfidentiality = (
  person: string,
  site: string,
): CfcConfClause => ({
  anyOf: [cfcAtom.user(person), webAccountDataAtom(person, site)],
});

/** The address behind a URL reference to a page on `site`. */
export const urlAddressAtom = (
  person: string,
  site: string,
): CfcConfClause => cfcAtom.resource(URL_ADDRESS_CLASS, person, { site });

/** The type of the browser rung's provenance atom (CFC BD1). */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/130
export const BROWSER_OBSERVED_ATOM_TYPE =
  "https://commonfabric.org/cfc/atom/browser/BrowserObserved";

/** The harness code that mints a passage's `BrowserObserved` (CFC BD34). */
export const BROWSER_PASSAGE_HARNESS = {
  type: "https://commonfabric.org/cfc/atom/Builtin",
  name: "browser-passage-v1",
} as const;

/**
 * What a passage's text lets a reader believe (CFC BD34): that the harness
 * found this text, with each run of white space read as one space, in the
 * view a read showed the agent, which the harness may have shortened, of a
 * document every frame of which was on `site`, in a session that, before that
 * read, no agent of the run had run a script in, given input or handed to the
 * person, and that the run had not taken over from an earlier job; when the
 * harness
 * recorded that read; and, where `secure` is set, that the document loaded
 * over https with a certificate the engine accepted with no exception. Every
 * field is that of the read the text was found in, from the harness's
 * record, never from a model. It names neither the page's address nor a
 * digest of it, which a guess could match. It claims neither the bytes the
 * site sent, nor the text of the whole page, nor who wrote the text, nor
 * that the run did not send it to the site, nor that it is true, nor that
 * the site is an authority on it. It is bound to the whole text by
 * `viewDigest`, so a value that repeats part of the passage does not carry
 * it.
 */
export type BrowserObservedPassageAtom = {
  type: typeof BROWSER_OBSERVED_ATOM_TYPE;
  view: "passage";

  /** The digest of the passage's text, white space read as one space. */
  viewDigest: string;
  site: string;

  /** Whether the page was read in a locked-down session. */
  credentialed: boolean;

  /** Reported by the host for a locked-down session's page only. */
  secure?: true;

  /** When the harness recorded the read, as an RFC 3339 time. */
  observedAt: string;
  harness: typeof BROWSER_PASSAGE_HARNESS;
};

/**
 * The digest a passage's atom names `text` by: `sha256:` and the hex of the
 * SHA-256 of its UTF-8 bytes.
 */
export const browsingTextDigest = async (text: string): Promise<string> =>
  `sha256:${
    Array.from(
      new Uint8Array(
        await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)),
      ),
      (byte) => byte.toString(16).padStart(2, "0"),
    ).join("")
  }`;

/** The alternative that releases a hit of the person's data to `site`. */
export const releasedToSiteAtom = (
  person: string,
  site: string,
): CfcConfClause => cfcAtom.resource(RELEASED_TO_SITE_CLASS, person, { site });

/** The alternative that releases the person's words to `task`'s sessions. */
export const browserTaskAtom = (
  { person, browsingScope }: BrowsingTask,
): CfcConfClause =>
  cfcAtom.resource(BROWSER_TASK_CLASS, person, { browsingScope });

/**
 * The confidentiality of words `task`'s person gave a run that browses, which
 * are the words of a consent it holds: theirs, released to its task.
 */
export const browsingPromptConfidentiality = (
  task: BrowsingTask,
): CfcConfClause => ({
  anyOf: [cfcAtom.user(task.person), browserTaskAtom(task)],
});

/**
 * The confidentiality of a payment card number in `person`'s words: theirs,
 * or, for each consent of `intentIds` whose words hold it, a card number under
 * that consent.
 */
export const cardNumberConfidentiality = (
  person: string,
  intentIds: readonly string[],
): CfcConfClause => ({
  anyOf: [
    cfcAtom.user(person),
    ...intentIds.map((intentId) =>
      cfcAtom.resource(CARD_NUMBER_CLASS, person, { intentId })
    ),
  ],
});

/**
 * The confidentiality of one result of a session observed on a page whose
 * sites are `sites`: both caveats for each site, or for no site when the page
 * reports none, and `sessionLabel`, the label of a locked-down session, which
 * is empty for a read-only one.
 */
export const browsingResultConfidentiality = (
  sites: readonly string[],
  sessionLabel: readonly CfcConfClause[],
): CfcConfClause[] => [
  ...(sites.length === 0 ? [NO_SITE] : sites).flatMap((site) =>
    PAGE_CAVEAT_KINDS.map((kind) => browsingPageCaveat(site, kind))
  ),
  ...sessionLabel,
];

/**
 * What a session's label gains from an operation that sends it what is labeled
 * `sent`: the words that state the task, and the caveats, since what the
 * session then shows derives from them.
 */
export const browsingSentConfidentiality = (
  sent: readonly CfcConfClause[],
  task: BrowsingTask,
): CfcConfClause[] =>
  sent.filter((clause) =>
    isCaveatClause(clause) ||
    clauseAlternatives(clause).some((atom) => isBrowserTask(atom, task))
  );

/**
 * Whether what is labeled `sent` holds the person's state on some site, so
 * that a session it is sent to holds their account data from then on.
 */
export const browsingHoldsPersonsState = (
  sent: CfcObservedConfidentiality,
): boolean =>
  sent.some((clause) =>
    clauseAlternatives(clause).some((atom) =>
      isResourceOf(atom, WEB_ACCOUNT_DATA_CLASS) ||
      isResourceOf(atom, RELEASED_TO_SITE_CLASS)
    )
  );

/**
 * Whether what is labeled `confidentiality` may be sent to `site` by a
 * locked-down session bound to it: the main agent's context joined with the
 * labels of the value and the element or address it names. Each clause needs
 * an alternative that allows it, `task` itself, or its person's account data,
 * a value released to them, or an address, each scoped to `site`; or is made
 * up of page caveats alone, which the action's checks discharge. Any other
 * clause refuses, so what this rule does not know stays out of every page. The
 * person's account data and released values go only to a verified audience,
 * so a clause they alone allow needs `audienceVerified`: the session's page on
 * its site loaded over https with a certificate the engine verified. The words
 * that state the task go to any site, and an address back to its own, whatever
 * the audience.
 */
export const browsingReleasableToSite = (
  confidentiality: CfcObservedConfidentiality,
  site: string,
  task: BrowsingTask,
  audienceVerified: boolean,
): boolean =>
  confidentiality.every((clause) =>
    isCaveatClause(clause) ||
    clauseAlternatives(clause).some((atom) =>
      isBrowserTask(atom, task) ||
      (isPersonsAtSite(atom, task.person, site) &&
        (audienceVerified || isResourceOf(atom, URL_ADDRESS_CLASS)))
    )
  );

/**
 * The label of what is inert and tells of what is labeled `read`: a typed
 * answer whose every path is a boolean, number, date, enumeration member, or
 * node reference, which the harness's own serialization makes it, or a field
 * whose values the harness fixes, such as whether an operation succeeded,
 * which step refused it, or whether its session is away. It is `read` less the
 * material-risk caveat. A site can spell words, so what holds one, or a URL
 * reference whose holder learns its site, is not inert. Typing lowers no
 * confidentiality, and the influence caveat always stays.
 */
export const browsingInertLabel = (
  read: CfcObservedConfidentiality,
): IFCLabel => ({
  confidentiality: read.filter((clause) =>
    !browsingHoldsMaterialRisk([clause])
  ),
  integrity: [cfcAtom.injectionSafe()],
});

/** Whether `confidentiality` holds a value released to a site. */
export const browsingHoldsReleasedValue = (
  confidentiality: CfcObservedConfidentiality,
): boolean =>
  confidentiality.some((clause) =>
    clauseAlternatives(clause).some((atom) =>
      isResourceOf(atom, RELEASED_TO_SITE_CLASS)
    )
  );

/**
 * Whether `confidentiality` holds the material-risk caveat in a clause it
 * alone makes up: text a page wrote, which the main agent never observes.
 */
export const browsingHoldsMaterialRisk = (
  confidentiality: CfcObservedConfidentiality,
): boolean =>
  confidentiality.some((clause) =>
    isCaveatClause(clause) &&
    clauseAlternatives(clause).every((atom) =>
      isObjectNotArray(atom) &&
      atom.kind === CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened
    )
  );

/**
 * Whether what is labeled `confidentiality` may go to a read-only session,
 * which sends it to whatever site it visits: only page caveats and `task`,
 * and nothing else of the person's. A read-only session opened on a URL
 * reference sends the reference's address to its own site, `opened`, which
 * may receive it.
 */
export const browsingReleasableToResearch = (
  confidentiality: CfcObservedConfidentiality,
  task: BrowsingTask,
  opened?: string,
): boolean =>
  confidentiality.every((clause) =>
    isCaveatClause(clause) ||
    clauseAlternatives(clause).some((atom) =>
      isBrowserTask(atom, task) ||
      (opened !== undefined && isResourceOf(atom, URL_ADDRESS_CLASS) &&
        isPersonsAtSite(atom, task.person, opened))
    )
  );

/**
 * Whose data an agent's ceiling admits, beyond the words that state the task:
 * the person's account data, and values released, on these sites, or on
 * `every` site.
 */
export interface BrowsingCeiling {
  accountData: BrowsingCeilingSites;
  released: BrowsingCeilingSites;

  /**
   * Whether it admits the person's own data as such. Only the finder's does:
   * it reads what a search of their data returned, and what it answers
   * reaches an agent only through a need's schema and a release.
   */
  person?: true;
}

/** The sites of a {@link BrowsingCeiling}. */
export type BrowsingCeilingSites = "every" | readonly string[];

/**
 * The ceiling of an agent of `role` on `site`, the bound site of the
 * locked-down session it reads or, for a consent checker, of the action it
 * judges. The main agent's admits both at every site, and a research agent's
 * neither at any. A logged-in agent's admits account data alone, since its
 * `scroll` would send a released value to the site under no consent
 * assessment; a reader cannot scroll, and a checker's scrolls carry the
 * consent assessment of the action it judges. The finder's admits what the
 * main agent's does, since its question carries the main agent's context, and
 * the person's own data, which it reads (CFC §13.13.19.13).
 */
export const browsingCeilingOf = (
  role: "main" | BrowsingAgentRole,
  site?: string | null,
): BrowsingCeiling => {
  const sites = site === undefined || site === null ? [] : [site];
  switch (role) {
    case "main":
      return { accountData: "every", released: "every" };
    case "finder":
      return { accountData: "every", released: "every", person: true };
    case "research":
      return { accountData: [], released: [] };
    case "logged-in":
      return { accountData: sites, released: [] };
    default:
      return { accountData: sites, released: sites };
  }
};

/**
 * Whether an agent whose ceiling is `ceiling` may observe what is labeled
 * `confidentiality`. A clause that page caveats alone make up answers to the
 * agent's observation policy rather than to its ceiling. Every other clause
 * needs an alternative that is `task` itself, or its person's account data or
 * a value released to them at a site of the ceiling's, or, for a ceiling with
 * `person`, the finder's, the person's own `User` atom, unless the clause is a
 * payment card number's, which no agent observes (CFC §13.13.19.15).
 */
export const browsingCeilingAdmits = (
  confidentiality: CfcObservedConfidentiality,
  ceiling: BrowsingCeiling,
  task: BrowsingTask,
): boolean => {
  const admits = (
    atom: unknown,
    resourceClass: string,
    sites: BrowsingCeilingSites,
  ): boolean =>
    isResourceOf(atom, resourceClass) && atom.subject === task.person &&
    (sites === "every" ||
      sites.some((site) => isPersonsAtSite(atom, task.person, site)));
  return confidentiality.every((clause) => {
    const alternatives = clauseAlternatives(clause);
    const person = ceiling.person === true &&
      !alternatives.some((atom) => isResourceOf(atom, CARD_NUMBER_CLASS));
    return isCaveatClause(clause) ||
      alternatives.some((atom) =>
        isBrowserTask(atom, task) ||
        (person && isObjectNotArray(atom) &&
          atom.type === CFC_ATOM_TYPE.User && atom.subject === task.person) ||
        admits(atom, WEB_ACCOUNT_DATA_CLASS, ceiling.accountData) ||
        admits(atom, RELEASED_TO_SITE_CLASS, ceiling.released)
      );
  });
};

/** Whether page caveats are all that `clause` is made up of. */
export const isCaveatClause = (clause: CfcConfClause): boolean => {
  const alternatives = clauseAlternatives(clause);
  return alternatives.length > 0 && alternatives.every(isPageCaveat);
};

/** Adds to `into` each of `clauses` it does not already hold. */
export const joinClauses = (
  into: CfcConfClause[],
  clauses: readonly CfcConfClause[],
): void => {
  for (const clause of clauses) {
    if (!into.some((held) => clausesEqual(held, clause))) into.push(clause);
  }
};

/** Whether `atom` is a resource of class `resourceClass`. */
export const isResourceOf = (
  atom: unknown,
  resourceClass: string,
): atom is Record<string, unknown> =>
  isObjectNotArray(atom) && atom.type === CFC_ATOM_TYPE.Resource &&
  atom.class === resourceClass;

/**
 * Whether `atom` is one of the two caveats on text that someone else wrote,
 * from whatever source: a page, or a connector's hit.
 */
export const isPageCaveat = (atom: unknown): boolean =>
  isObjectNotArray(atom) && atom.type === CFC_ATOM_TYPE.Caveat &&
  PAGE_CAVEAT_KINDS.some((kind) => kind === atom.kind);

/** Whether `atom` releases the person's words to `task`'s sessions. */
const isBrowserTask = (atom: unknown, task: BrowsingTask): boolean =>
  isResourceOf(atom, BROWSER_TASK_CLASS) && atom.subject === task.person &&
  isObjectNotArray(atom.scope) &&
  atom.scope.browsingScope === task.browsingScope;

/** The classes of `person`'s data that a site-scoped release names. */
const SITE_SCOPED_CLASSES: ReadonlySet<string> = new Set([
  WEB_ACCOUNT_DATA_CLASS,
  RELEASED_TO_SITE_CLASS,
  URL_ADDRESS_CLASS,
]);

/**
 * Helper for {@link browsingReleasableToSite}: whether `atom` is `person`'s
 * account data, a release, or an address, scoped to `site`.
 */
const isPersonsAtSite = (
  atom: unknown,
  person: string,
  site: string,
): boolean =>
  isObjectNotArray(atom) && atom.type === CFC_ATOM_TYPE.Resource &&
  typeof atom.class === "string" && SITE_SCOPED_CLASSES.has(atom.class) &&
  atom.subject === person && isObjectNotArray(atom.scope) &&
  atom.scope.site === site;
