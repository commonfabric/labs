/**
 * The declassifiers: which hits of a search of the person's data may be
 * released to a site, and which sources they lack.
 *
 * Each decision is a function of the release (the site, and the words of
 * each consent the run holds) and one hit, read from the facts CFS puts on
 * the hit. The harness computes no site: it asks the browser host, whose copy
 * of the Public Suffix List is the only one, through `siteOf`. A release is
 * only ever to an `https` site that a locked-down session reported.
 *
 * - `site-correspondence`: a code or message that the site sent the person.
 *   Mail the person received is released when its receiving server recorded
 *   a DMARC pass aligned with its From domain, and that domain is on the
 *   site and is neither a free mail provider's nor a shared platform's. From
 *   a text message the person received, unclipped, only a one-time code is
 *   released, and only one in the origin-bound form browsers read: `@<host>
 *   #<code>` ending the message, the code 4 to 16 letters, digits or hyphens,
 *   with `@<embedded host>` after it for a code written for an embedded page,
 *   whose host then decides. The sender wrote that code for that site, so it
 *   reveals nothing of the person's.
 * - `my-identity`: the person's own email address or phone number.
 * - `called-for`: a detail of a kind that an intent's words plainly call for,
 *   by explicit delivery wording in a clause no negation is in, such as the
 *   postal address "ship it to me" calls for.
 *
 * A released hit holds only what the site may have: a code, identifier or
 * detail alone as `value`, and of a mail message its subject and text. Each
 * clause of its label that has the person among its alternatives gains the
 * alternative that the site may hold it and keeps the others, and caveat
 * clauses are kept as they are (CFC §13.13.19.8); a hit with any other clause
 * is withheld. That label test only says the hit is the person's to release:
 * what is released is what the rules above cover, and none of them covers a
 * value read in a signed-in session.
 */

import { encodeHex } from "@std/encoding/hex";
import {
  CFC_ATOM_TYPE,
  CFC_CONCEPT_KIND,
  cfcAtom,
} from "@commonfabric/api/cfc";
import {
  type CfcConfClause,
  clauseAlternatives,
  FORBIDDEN_OR_CLAUSE_ALTERNATIVE_TYPES,
  isOrClause,
  parseIfcLabel,
} from "@commonfabric/runner/cfc";
import { deepEqual } from "@commonfabric/js-values/deep-equal";
import { sha256 } from "@commonfabric/content-hash";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import {
  isResourceOf,
  releasedToSiteAtom,
  WEB_ACCOUNT_DATA_CLASS,
} from "../cfc-browsing.ts";
import { isHttpsSite } from "../contracts/browser-host.ts";
import {
  FREE_MAIL_DOMAINS,
  isUnderDomain,
  NEGATIONS,
  SHARED_PLATFORM_DOMAINS,
} from "./declassifier-lists.ts";

/** The kinds of detail a hit may hold, as CFS's facts name them. */
export const DETAIL_KINDS = [
  "email-address",
  "phone-number",
  "postal-address",
] as const;

/** One of {@link DETAIL_KINDS}. */
export type DetailKind = typeof DETAIL_KINDS[number];

/** The facts CFS vouches for on a hit, which the declassifiers read. */
export type HitFacts =
  | {
    kind: "mail";
    fromDomain: string;
    sentByPerson: boolean;

    /**
     * Whether the receiving server recorded a DMARC pass aligned with
     * `fromDomain`; absent when no verdict is recorded, which never
     * releases.
     */
    dmarcAligned?: boolean;
  }
  | { kind: "message"; receivedByPerson: boolean; clipped: boolean }
  | { kind: DetailKind; value: string; owner?: boolean };

/** A hit as the declassifiers read it. */
export interface DeclassifierHit {
  sourceSystem: string;
  collectionId?: string;
  title?: string;
  snippet?: string;

  /**
   * The hit's label, as search gave it; `undefined` when it gave none, which
   * releases nothing.
   */
  ifc?: unknown;
  facts?: HitFacts;
}

/** A consent the run holds: an intent's id, or `want:<id>`, and its words. */
export interface ReleaseConsent {
  reference: string;
  words: string;
}

/** What a release decides from. */
export interface Release {
  /** The `https` site, as a locked-down session reported it. */
  site: string;
  consents: readonly ReleaseConsent[];
}

/**
 * The sites of `hosts`, in order, or `null` for a host with no site, which
 * is every host when the browser host cannot answer.
 */
export type SiteOf = (
  hosts: readonly string[],
) => Promise<readonly (string | null)[]>;

/**
 * The declassifiers there are. The first three decide from a hit's facts;
 * `stated-need` releases the value of a need an agent stated for one site
 * (`needs.ts`).
 */
export type Declassifier =
  | "site-correspondence"
  | "my-identity"
  | "called-for"
  | "stated-need";

/** A hit a declassifier released. */
export interface ReleasedHit {
  sourceSystem: string;
  kind: string;

  /** The code, identifier or detail to enter, when the hit is one. */
  value?: string;

  /** Of mail, its subject and text. */
  title?: string;
  snippet?: string;
  ifc: { confidentiality: CfcConfClause[]; integrity: [ReleaseDecided] };
  release: { site: string; by: Declassifier };
}

/** The evidence that a declassifier released a value (CFC §13.13.19.8). */
export interface ReleaseDecided {
  type: typeof RELEASE_DECIDED;
  declassifier: Declassifier;
  site: string;

  /** SHA-256, as hex, of the released value's JSON, keys sorted. */
  valueDigest: string;

  /** The consent the release rests on. */
  intentId: string;
}

/** A source a declassifier would read for a release, which search lacks. */
export interface MissingSource {
  declassifier: Declassifier;
  source: string;
  reason: string;
}

/** The atom type of a release's evidence. */
export const RELEASE_DECIDED =
  "https://commonfabric.org/cfc/atom/browser/ReleaseDecided";

/** The atom type of the evidence for an answer's structure. */
export const ANSWER_RELEASED =
  "https://commonfabric.org/cfc/atom/browser/AnswerReleased";

/** The source of the DMARC verdicts that `site-correspondence` reads. */
export const AUTHENTICATED_SENDERS = "authenticated-senders";

/** The search sources of the person's identifiers and of postal addresses. */
export const IDENTIFIER_SOURCE = "loom.owner-identifiers";
export const POSTAL_ADDRESS_SOURCE = "loom.postal-addresses";

/** The words that call for the person's postal address. */
// Only "ship" calls for an address with "to me" alone. "Deliver", "send",
// "mail" and "post" need a home or an address: "deliver it to me", "send it to
// me" and "post it to me" are as often email, a file or a forum. An address
// named without a delivery, as in "book a table near my home address", calls
// for nothing.
const DELIVERY_WORDS = new RegExp(
  String
    .raw`(?<![\w-])(?:ship(?: it| them| this)? to (?:me|my (?:home|house|flat|apartment|address))` +
    String
      .raw`|deliver(?: it| them| this)? to my (?:home|house|flat|apartment|address)` +
    String
      .raw`|(?:send|mail|post)(?: it| them| this)? to my (?:home|house|flat|apartment)` +
    String.raw`|(?:use|to) my (?:shipping|delivery) address)\b`,
  "gi",
);

/**
 * The last line of an origin-bound one-time code: the top-level page's host,
 * the code, and, for a code written for a page embedded in that one, the
 * embedded page's host. Search joins a message's lines with spaces, so the
 * line is found at the end of the text, after a space or at its start.
 */
const ORIGIN_BOUND =
  /(?:^|\s)@([^\s#@]+) #([A-Za-z0-9-]{4,16})(?: @([^\s#@]+))?$/;

/** A host name in ASCII, lowercase, with no empty label and no trailing dot. */
const CANONICAL_DOMAIN = /^(?:[a-z0-9-]+\.)+[a-z0-9-]+$/;

/** Where the standard concept URIs, such as a caveat's kind, live. */
const CONCEPTS = "https://commonfabric.org/cfc/concepts/";

/**
 * The hits a declassifier releases to `release.site`, in search's order:
 * each holds what the site may have and nothing else, its label gains the
 * release, and its integrity holds the evidence. A hit no declassifier
 * releases, or whose label is not the person's to release, is withheld.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/126
export const releasedHits = async (
  release: Release,
  hits: readonly DeclassifierHit[],
  person: string,
  siteOf: SiteOf,
): Promise<ReleasedHit[]> => {
  if (release.consents.length === 0) {
    throw new Error("a release needs the run's consent");
  }
  if (!isHttpsSite(release.site)) {
    throw new Error(`a release goes only to an https site: ${release.site}`);
  }
  const site = releasedToSiteAtom(person, release.site);
  const sites = await sitesOfHosts(
    hits.filter((hit) =>
      releasedConfidentiality(hit, person, site, false) !== undefined
    ),
    siteOf,
  );
  const kept: ReleasedHit[] = [];
  for (const hit of hits) {
    const found = releaseOf(release, hit, sites);
    if (found === undefined) {
      continue;
    }
    const confidentiality = releasedConfidentiality(
      hit,
      person,
      site,
      found.writtenByAnother,
    );
    if (confidentiality === undefined) {
      continue;
    }
    const value = {
      sourceSystem: hit.sourceSystem,
      kind: found.kind,
      ...found.held,
    };
    const intentId = found.by === "called-for" && found.consent !== undefined
      ? found.consent
      : release.consents[0].reference;
    kept.push({
      ...value,
      ifc: {
        confidentiality,
        integrity: [decided(found.by, release.site, value, intentId)],
      },
      release: { site: release.site, by: found.by },
    });
  }
  return kept;
};

/**
 * The sources the declassifiers would read for `release` that search did not
 * answer from; `answered` are those it did.
 */
export const missingSources = (
  release: Release,
  answered: readonly string[],
): MissingSource[] => [
  // No source records a receiving server's DMARC verdict yet, so mail the
  // site sent cannot be told from mail that only claims it.
  ...(answered.includes(AUTHENTICATED_SENDERS) ? [] : [{
    declassifier: "site-correspondence" as const,
    source: AUTHENTICATED_SENDERS,
    reason: "mail hits carry no record of a DMARC pass for their sender",
  }]),
  ...(answered.includes(IDENTIFIER_SOURCE) ? [] : [{
    declassifier: "my-identity" as const,
    source: IDENTIFIER_SOURCE,
    reason:
      "search has no source of the person's own email addresses and phone numbers",
  }]),
  ...(calledFor(release) === undefined ||
      answered.includes(POSTAL_ADDRESS_SOURCE)
    ? []
    : [{
      declassifier: "called-for" as const,
      source: POSTAL_ADDRESS_SOURCE,
      reason:
        "the person's words call for a postal address, and search has no source of one",
    }]),
];

/**
 * The id of the first of the run's intents whose words call for the person's
 * postal address, or `undefined` when none does. A standing grant's words
 * name a want, not a delivery the person asked for now, so they call for
 * nothing.
 */
export const calledFor = (release: Release): string | undefined =>
  release.consents.find((consent) =>
    !consent.reference.startsWith("want:") &&
    asks(DELIVERY_WORDS, consent.words)
  )?.reference;

/**
 * The evidence that `declassifier` released `value` to `site` under the
 * consent `intentId`, bound to the value by its digest.
 */
export const decided = (
  declassifier: Declassifier,
  site: string,
  value: Readonly<Record<string, string | undefined>>,
  intentId: string,
): ReleaseDecided => ({
  type: RELEASE_DECIDED,
  declassifier,
  site,
  valueDigest: digestOf(sortedKeys(value)),
  intentId,
});

/**
 * The evidence that the structure of a search's answer, which depends on all
 * that was searched, was released (CFC §13.13.19.8).
 */
export interface AnswerReleased {
  type: typeof ANSWER_RELEASED;
  person: string;
  site: string;

  /** The consent the release rests on. */
  intentId: string;

  /** SHA-256, as hex, of the structure's JSON. */
  structureDigest: string;
}

/** The evidence that `structure`, an answer's, was released under `release`. */
export const answerReleased = (
  release: Release,
  person: string,
  structure: unknown,
): AnswerReleased => ({
  type: ANSWER_RELEASED,
  person,
  site: release.site,
  intentId: release.consents[0].reference,
  structureDigest: digestOf(structure),
});

/**
 * What an answer's structure carries of the hits searched beside what released
 * it, or `undefined` when a hit has no label that says whose it is. A
 * well-formed clause that has the person among its alternatives gains the
 * release to the site and keeps its others, so the answer's own clause, the
 * person or the site, implies it and it adds nothing; every other clause,
 * caveats among them, is carried as it is (CFC §13.13.19.8). Only a source
 * whose clauses are all the person's or caveats is searched there, so an
 * answer that carries anything but caveats is not released at all.
 */
export const searchedConfidentiality = (
  hits: readonly DeclassifierHit[],
  person: string,
): CfcConfClause[] | undefined => {
  const searched: CfcConfClause[] = [];
  for (const hit of hits) {
    const clauses = labelOf(hit);
    if (clauses === undefined || clauses.length === 0) {
      return undefined;
    }
    for (const clause of clauses) {
      if (!namesPerson(clause, person)) searched.push(clause);
    }
  }
  return searched;
};

/** The clauses of a hit's label, or `undefined` for a malformed one. */
const labelOf = (
  hit: DeclassifierHit,
): readonly CfcConfClause[] | undefined => {
  try {
    return parseIfcLabel(hit.ifc).confidentiality ?? [];
  } catch {
    return undefined;
  }
};

/**
 * A released hit's confidentiality: what {@link personRelease} makes of its
 * label with the alternative `site`. A hit with no label, a malformed one, or
 * a value read in a signed-in session, which no declassifier's rule covers and
 * which its label marks with a clause that holds a site's account data beside
 * the person, is not a declassifier's to release (`undefined`). Text another
 * party wrote has both caveats on it, whichever its label lacks. The hit's own
 * integrity describes the whole hit, not what is released of it, so none is
 * carried.
 */
export const releasedConfidentiality = (
  hit: DeclassifierHit,
  person: string,
  site: CfcConfClause,
  writtenByAnother: boolean,
): CfcConfClause[] | undefined => {
  const clauses = labelOf(hit) ?? [];
  if (
    clauses.some((clause) =>
      clauseAlternatives(clause).some((alternative) =>
        isResourceOf(alternative, WEB_ACCOUNT_DATA_CLASS)
      )
    )
  ) {
    return undefined;
  }
  const kept = personRelease(clauses, person, site);
  if (kept === undefined) {
    return undefined;
  }
  return writtenByAnother ? [...kept, ...caveatsOf(hit, kept)] : kept;
};

/**
 * What a release in `person`'s name makes of `confidentiality`, by the
 * exchange rule on their `User` atom (CFC §13.13.19.8): R-declassify adds a
 * site's `released-to-site`, and R-need a browsing scope's `browser-task`, as
 * `alternative`. A clause made up of caveats alone is kept as it is. A
 * well-formed clause that has the person among its alternatives gains
 * `alternative`, unless it holds it, and keeps its others. Any other clause is
 * not the person's to add to, and nothing is released (`undefined`); neither
 * is a label none of whose clauses names the person. `person` is the run's,
 * compared exactly, and is never learned from the label.
 */
export const personRelease = (
  confidentiality: readonly CfcConfClause[],
  person: string,
  alternative: CfcConfClause,
): CfcConfClause[] | undefined => {
  const released: CfcConfClause[] = [];
  let persons = false;
  for (const clause of confidentiality) {
    const alternatives = clauseAlternatives(clause);
    if (alternatives.length > 0 && alternatives.every(isCaveat)) {
      // A caveat clause, such as one whose alternatives are tiers of one
      // risk (CFC §10.1), is kept as it is; a short spelling of a caveat's
      // kind is refused (CFC §5.6.1).
      if (!caveatsAlone(clause)) {
        return undefined;
      }
      released.push(clause);
      continue;
    }
    if (!namesPerson(clause, person)) {
      return undefined;
    }
    persons = true;
    released.push(
      alternatives.some((held) => deepEqual(held, alternative))
        ? clause
        : { anyOf: [...alternatives, alternative] },
    );
  }
  return persons ? released : undefined;
};

/** Whether `clause` is made up of caveats alone, written as CFC spells them. */
export const caveatsAlone = (clause: CfcConfClause): boolean => {
  const kinds = clauseAlternatives(clause).map(caveatKind);
  return kinds.length > 0 &&
    kinds.every((kind) => kind?.startsWith(CONCEPTS) === true);
};

/** What one declassifier releases of a hit, and how. */
interface Found {
  by: Declassifier;
  kind: string;
  held: Record<string, string | undefined>;
  writtenByAnother: boolean;

  /** For `called-for`, the consent whose words call for the hit's kind. */
  consent?: string;
}

/**
 * Helper for {@link releasedHits}: what the first declassifier that releases
 * `hit` releases of it, or `undefined` when none does.
 */
const releaseOf = (
  release: Release,
  hit: DeclassifierHit,
  sites: ReadonlyMap<string, string | null>,
): Found | undefined => {
  const facts = hit.facts;
  if (facts === undefined) {
    return undefined;
  }
  switch (facts.kind) {
    case "mail": {
      if (!siteMail(release, facts, sites)) {
        return undefined;
      }
      // Mail that holds one code releases the code alone, to enter; any other
      // is released whole, for a reader.
      const code = mailCode(hit);
      return {
        by: "site-correspondence",
        ...(code === undefined
          ? { kind: "mail", held: { title: hit.title, snippet: hit.snippet } }
          : { kind: "one-time-code", held: { value: code } }),
        writtenByAnother: true,
      };
    }
    case "message": {
      const code = siteCode(release, facts, hit.snippet, sites);
      return code === undefined ? undefined : {
        by: "site-correspondence",
        kind: "one-time-code",
        held: { value: code },
        writtenByAnother: true,
      };
    }
    default: {
      // Only the person's own details: a contact's address is someone
      // else's.
      if (facts.value === "" || facts.owner !== true) {
        return undefined;
      }
      if (facts.kind !== "postal-address") {
        return {
          by: "my-identity",
          kind: facts.kind,
          held: { value: facts.value },
          writtenByAnother: false,
        };
      }
      const consent = calledFor(release);
      return consent === undefined ? undefined : {
        by: "called-for",
        kind: facts.kind,
        held: { value: facts.value },
        writtenByAnother: false,
        consent,
      };
    }
  }
};

/** A number that may be a one-time code: four to eight digits, alone. */
const NUMBER = String
  .raw`(?<![\w.,:/#$€£+-])(\d{4,8})(?![\w:/%-]|[.,]\d)`;
const NUMBERS = new RegExp(NUMBER, "g");

/** The words that name a one-time code, and the number they name. */
const NAMED_CODE = new RegExp(
  String
    .raw`\b(?:code|passcode|pin|otp)(?:\s+is)?\s*:?\s+${NUMBER}|${NUMBER}\s+is\s+(?:the|your)\s+(?:[\w-]+\s+){0,3}(?:code|passcode|pin|otp)\b`,
  "gi",
);

/**
 * The one-time code in mail: the number of four to eight digits that its
 * subject or text names as a code, when no other such number stands alone in
 * either, so that nothing else in them may be the code.
 */
const mailCode = ({ title, snippet }: DeclassifierHit): string | undefined => {
  const text = `${title ?? ""}\n${snippet ?? ""}`;
  const named = new Set(
    [...text.matchAll(NAMED_CODE)].map(([, after, before]) => after ?? before),
  );
  const numbers = new Set([...text.matchAll(NUMBERS)].map(([, one]) => one));
  const [code] = named;
  return named.size === 1 && numbers.size === 1 ? code : undefined;
};

/**
 * Whether mail is mail the site sent, on evidence the site's own mail domain
 * vouches for: an aligned DMARC pass, from a domain on the site that is no
 * free mail provider's or shared platform's, and not sent by the person.
 */
const siteMail = (
  release: Release,
  facts: Extract<HitFacts, { kind: "mail" }>,
  sites: ReadonlyMap<string, string | null>,
): boolean => {
  const domain = vouchedDomain(facts);
  return domain !== undefined && sites.get(domain) === release.site;
};

/**
 * The domain that vouches for mail, lowercased: its From domain when the
 * person did not send it, a DMARC pass aligned with that domain is recorded,
 * and the domain is no free mail provider's or shared platform's.
 */
const vouchedDomain = (
  facts: Extract<HitFacts, { kind: "mail" }>,
): string | undefined => {
  const domain = facts.fromDomain.toLowerCase();
  // Only a domain written the one way the lists are, so that no spelling,
  // such as a trailing dot, escapes them.
  return CANONICAL_DOMAIN.test(domain) && !facts.sentByPerson &&
      facts.dmarcAligned === true &&
      !isUnderDomain(domain, FREE_MAIL_DOMAINS) &&
      !isUnderDomain(domain, SHARED_PLATFORM_DOMAINS)
    ? domain
    : undefined;
};

/**
 * The one-time code a received, unclipped text message carries for the site
 * in the origin-bound form, or `undefined` when it carries none. A code
 * written for an embedded page is for that page's site, not the top-level
 * page's, and a message shown clipped may have lost its last line.
 */
const siteCode = (
  release: Release,
  facts: Extract<HitFacts, { kind: "message" }>,
  snippet: string | undefined,
  sites: ReadonlyMap<string, string | null>,
): string | undefined => {
  const found = receivedCode(facts, snippet);
  if (found === undefined) {
    return undefined;
  }
  const host = found.embedded ?? found.top;
  return sites.get(found.top) !== null && sites.get(found.top) !== undefined &&
      sites.get(host) === release.site
    ? found.code
    : undefined;
};

/**
 * The origin-bound code ending the text of a message the person received,
 * with its hosts, lowercased, or `undefined` when the message was clipped or
 * ends in none.
 */
const receivedCode = (
  facts: Extract<HitFacts, { kind: "message" }>,
  snippet: string | undefined,
): { top: string; code: string; embedded?: string } | undefined => {
  if (!facts.receivedByPerson || facts.clipped || snippet === undefined) {
    return undefined;
  }
  const found = ORIGIN_BOUND.exec(snippet.trim());
  return found === null ? undefined : {
    top: found[1].toLowerCase(),
    code: found[2],
    ...(found[3] !== undefined ? { embedded: found[3].toLowerCase() } : {}),
  };
};

/**
 * Helper for {@link releasedHits}: the sites of every host whose site decides
 * whether one of `hits` is released, from one request of the browser host.
 * Only hits that could be released are asked about, so a hit withheld for
 * its label or its facts never decides whether the host is asked, or what it
 * answers.
 */
const sitesOfHosts = async (
  hits: readonly DeclassifierHit[],
  siteOf: SiteOf,
): Promise<ReadonlyMap<string, string | null>> => {
  const hosts = [
    ...new Set(hits.flatMap((hit) => {
      const facts = hit.facts;
      if (facts?.kind === "mail") {
        const domain = vouchedDomain(facts);
        return domain === undefined ? [] : [domain];
      }
      const found = facts?.kind === "message"
        ? receivedCode(facts, hit.snippet)
        : undefined;
      return found === undefined ? [] : [
        found.top,
        ...(found.embedded !== undefined ? [found.embedded] : []),
      ];
    })),
  ];
  if (hosts.length === 0) {
    return new Map();
  }
  const sites = await siteOf(hosts);
  return new Map(hosts.map((host, index) => [host, sites[index]]));
};

/**
 * Whether `words` ask for what `pattern` matches: a match in a clause no
 * negation is in ("don't ship it to me", "my home address must never be
 * shared"), counting the negation words, any word ending in "n't", and
 * "nor", with curly apostrophes read as straight ones.
 */
const asks = (pattern: RegExp, text: string): boolean => {
  const words = text.replaceAll("’", "'");
  return [...words.matchAll(pattern)].some((match) => {
    const before = words.slice(0, match.index).split(/[;,.!?]/).at(-1) ?? "";
    const after = words.slice(match.index + match[0].length).split(
      /[;,.!?]/,
    )[0];
    return ![...`${before} ${after}`.toLowerCase().matchAll(/[a-z']+/g)].some((
      [word],
    ) => NEGATIONS.has(word) || word === "nor" || word.endsWith("n't"));
  });
};

/** Whether `atom` is a caveat, of whatever kind. */
const isCaveat = (atom: unknown): boolean => caveatKind(atom) !== undefined;

/** The kind of `atom` when it is a caveat, or `undefined`. */
const caveatKind = (atom: unknown): string | undefined =>
  isObjectNotArray(atom) && atom.type === CFC_ATOM_TYPE.Caveat &&
    typeof atom.kind === "string"
    ? atom.kind
    : undefined;

/**
 * Whether the person's principal is among the alternatives of `clause`, and
 * the clause is well-formed: no alternative is one that no clause may hold, a
 * caveat or an expiry (CFC §3.1.8).
 */
const namesPerson = (clause: CfcConfClause, person: string): boolean => {
  const alternatives = clauseAlternatives(clause);
  return alternatives.some((alternative) =>
    isObjectNotArray(alternative) &&
    alternative.type === CFC_ATOM_TYPE.User && alternative.subject === person
  ) &&
    alternatives.every((alternative) =>
      isObjectNotArray(alternative) && typeof alternative.type === "string" &&
      !FORBIDDEN_OR_CLAUSE_ALTERNATIVE_TYPES.has(alternative.type)
    );
};

/**
 * The caveats free text another party wrote carries (CFC §5.6.1), of each
 * kind `kept` lacks: its prompt-injection risk and its influence on a
 * prompt. A caveat the label holds lends its source; otherwise the source is
 * the hit's search source and collection.
 */
const caveatsOf = (
  hit: DeclassifierHit,
  kept: readonly CfcConfClause[],
): CfcConfClause[] => {
  // Only a caveat standing alone holds its kind: a clause of several can be
  // discharged by any one of them.
  const held = kept.flatMap((clause) => {
    const kind = caveatKind(clause);
    return kind === undefined || isOrClause(clause) || !isObjectNotArray(clause)
      ? []
      : [{ kind, source: clause.source }];
  });
  const lent = held.find((caveat) =>
    caveat.source !== undefined &&
    (caveat.kind === UNSCREENED || caveat.kind === INFLUENCE)
  )?.source;
  const source = lent ??
    cfcAtom.resource(
      "SearchSource",
      hit.sourceSystem,
      hit.collectionId === undefined ? undefined : {
        collection: hit.collectionId,
      },
    );
  return [UNSCREENED, INFLUENCE].filter((kind) =>
    !held.some((caveat) => caveat.kind === kind)
  ).map((kind) => ({ type: CFC_ATOM_TYPE.Caveat, kind, source }));
};

const UNSCREENED: string = CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened;
const INFLUENCE: string = CFC_CONCEPT_KIND.PromptInfluence;

/** SHA-256, as hex, of `value` as JSON. */
const digestOf = (value: unknown): string =>
  encodeHex(sha256(new TextEncoder().encode(JSON.stringify(value))));

/** `value` with its keys in order, as the digest reads it. */
const sortedKeys = (
  value: Readonly<Record<string, string | undefined>>,
): Record<string, string> =>
  Object.fromEntries(
    Object.entries(value).filter((entry): entry is [string, string] =>
      entry[1] !== undefined
    ).sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0),
  );
