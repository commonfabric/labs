/**
 * What the main agent does to a locked-down session without seeing it:
 * actions, sign-ins, hand-offs to the person, and opening sessions.
 *
 * The main agent never sees a page. It names an element by a node reference a
 * logged-in agent returned, states a goal, and gives a typed value or a
 * reference to one. The harness performs an action only after each of these
 * steps has passed, in this order:
 *
 * 1. `code-checks`: the session is locked-down and, for anything but `open`,
 *    not away; the node reference names an element of that session; and what
 *    the action sends the site may go there: the main agent's context, joined
 *    with the labels of the value and of the element or address it names.
 *    The person's data goes to the site only while the session's page on it
 *    loaded over verified TLS.
 * 2. `consent`: the consent checker, shown the goal and the whole action,
 *    answers that they fall within the person's consent.
 * 3. `describe`: the browser host reports facts about the target, from which
 *    the code picks the checkers, and refuses a value entered into a password
 *    field.
 * 4. `checkers`: every checker picked gives the verdict that lets the action
 *    go ahead. They run concurrently.
 *
 * An `open` on the bound site needs only the first two, unless it sends
 * something released to the site: then it has every checker, and is refused
 * while the session is away, since no checker could read its page. Opening a
 * locked-down session needs the first two, and closing a session only the
 * first. Sessions open and close only while the main agent holds nothing of the
 * person's accounts and nothing released to a site, since a later run can see
 * which sessions there are. A sign-in or a hand-off has no target to describe,
 * and is always elevated. One that asks the person, as a hand-off or a sign-in
 * from `owner` does, is refused for the rest of the run once they declined one
 * of its kind on the site, and no agent uses the session until they answer. The
 * main agent learns which step refused, and never a checker's reasoning. Each
 * action, sign-in, hand-off, and opening of a locked-down session is recorded
 * as a receipt, with the digests of exactly what its verdicts judged.
 *
 * What an action sends becomes part of its session's label once consent has
 * passed, before anything of it reaches the page, and an action that enters a
 * value, or that is aimed at a form with a password, code, or card field,
 * leaves the session holding the person's account data.
 */

import { encodeHex } from "@std/encoding/hex";

import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import { sha256 } from "@commonfabric/content-hash";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import {
  browsingCeilingOf,
  browsingHoldsPersonsState,
  browsingHoldsReleasedValue,
  browsingInertLabel,
  browsingReleasableToResearch,
  browsingReleasableToSite,
  browsingResultConfidentiality,
  browsingSentConfidentiality,
  CARD_NUMBER_CLASS,
  cardNumberConfidentiality,
  isResourceOf,
  URL_ADDRESS_CLASS,
  webAccountDataConfidentiality,
} from "../cfc-browsing.ts";
import {
  BROWSER_HOST_KEYS,
  type BrowserHostElement,
  type BrowserHostHandoffReason,
  type BrowserHostOperation,
  type BrowserHostPageOperation,
  type BrowserHostRefusal,
  type BrowserHostSessionKind,
  type BrowserHostSignInSource,
  type BrowserHostUrlRef,
  isHttpsSite,
} from "../contracts/browser-host.ts";
import type {
  BrowsingActionReceipt,
  BrowsingActionStep,
} from "../contracts/browsing-receipt.ts";
import { type CfcConfClause, clauseAlternatives } from "../labels.ts";
import {
  consentCheckerQuestion,
  consentVerdictOf,
  type RunBrowsingAgent,
} from "./agents.ts";
import {
  BROWSING_CHECKER_PASSING_VERDICT,
  type BrowsingActionTier,
  browsingActionTier,
  type BrowsingChecker,
  browsingCheckerModels,
  browsingCheckerQuestion,
  browsingCheckersFor,
  browsingIsPasswordField,
} from "./checkers.ts";
import {
  asksThePerson,
  type BrowsingSessionRecord,
  type BrowsingSessions,
} from "./sessions.ts";

/** The actions the main agent may take on a locked-down session. */
export const BLIND_ACTIONS = [
  "click",
  "check",
  "select",
  "press",
  "fill",
  "type",
  "open",
] as const;

/** One of {@link BLIND_ACTIONS}. */
export type BlindAction = typeof BLIND_ACTIONS[number];

/**
 * A value the main agent enters: a typed value, a number or a date; text it
 * composed, a string of its own list included; or a reference to a hit
 * `loom search` released. The label of either of the first two is everything
 * the main agent has read.
 */
export type BlindValue =
  | { kind: "typed" | "composed"; text: string }
  | { kind: "ref"; token: string };

/** One proposed action. */
export type BlindActionRequest =
  | {
    action: "click" | "check";
    session: string;
    node: string;
    goal: string;
  }
  | {
    action: "select" | "fill" | "type";
    session: string;
    node: string;
    value: BlindValue;
    goal: string;
  }
  | {
    action: "press";
    session: string;
    node: string;
    key: string;
    goal: string;
  }
  | {
    action: "open";
    session: string;

    /** An address as the main agent wrote it, or a URL reference's token. */
    url: { address: string } | { token: string };
    goal: string;
  };

/** What the pipeline needs from the run. */
export interface BlindActionDeps {
  sessions: BrowsingSessions;
  runAgent: RunBrowsingAgent;

  /** The run whose receipts these are. */
  runId: string;

  /**
   * The main agent's context: everything it has read, which every action
   * sends the site, and which labels a typed value it enters.
   */
  pcConfidentiality: readonly CfcConfClause[];

  /**
   * The models the checkers of an action may run on, one per family, the
   * run's own first.
   */
  checkerModels: readonly string[];
  now: () => string;
  signal?: AbortSignal;
}

/** How a proposed action, sign-in, hand-off, or opening refused or failed. */
export type BrowsingRefusal =
  | {
    outcome: "refused";
    step: BrowsingActionStep;
    reason: string;

    /**
     * The label of what decided the refusal, which the refusal tells of: the
     * session's page, say, or what the checkers read.
     */
    confidentiality: readonly CfcConfClause[];
  }
  | {
    outcome: "failed";

    /** The host's refusal, as its fixed word. */
    code: BrowserHostRefusal;

    /** The label of the page the host refused on. */
    confidentiality: readonly CfcConfClause[];
  };

/** How a proposed action ended. */
export type BlindActionOutcome =
  | {
    outcome: "performed";

    /** Whether the session is away after the action. */
    away: boolean;

    /**
     * The labels of what decided it: the result the action's page returned,
     * and what the checkers read.
     */
    confidentiality: readonly CfcConfClause[];
  }
  | BrowsingRefusal;

/** What a sign-in asks for. */
export interface SignInRequest {
  session: string;
  from: BrowserHostSignInSource;

  /** What the sign-in is for, in the main agent's words. */
  purpose: string;
}

/** What a hand-off asks for. */
export interface HandOffRequest {
  session: string;

  /** Why the person is asked, which the host tells them in fixed words. */
  reason: BrowserHostHandoffReason;

  /** What the hand-off is for, in the main agent's words. */
  purpose: string;
}

/** How a sign-in or a hand-off ended. */
export type ElevatedOutcome =
  | {
    outcome: "performed";

    /** How the person ended a hand-off, or a sign-in from `owner`. */
    handoff?: "done" | "declined";

    /**
     * The labels of what decided it: the page the session showed after it,
     * and what the checkers read.
     */
    confidentiality: readonly CfcConfClause[];
  }
  | BrowsingRefusal;

/** How closing a session ended. */
export type SessionCloseOutcome =
  | {
    outcome: "performed";

    /** The label of a result from the session that closed. */
    confidentiality: readonly CfcConfClause[];
  }
  | BrowsingRefusal;

/** A session the main agent asks to open. */
export interface SessionOpenRequest {
  kind: BrowserHostSessionKind;

  /** The address as the main agent wrote it, or a URL reference's token. */
  url: { address: string } | { token: string };

  /** For a locked-down session, what it is for, which consent judges. */
  purpose?: string;
}

/** How opening a session ended. */
export type SessionOpenOutcome =
  | {
    outcome: "performed";
    session: BrowsingSessionRecord;

    /**
     * The label of how the session's site was chosen, empty for an address the
     * main agent wrote and a URL reference's label, less its address's, joined
     * with what its first load tells by the session's having opened.
     */
    confidentiality: readonly CfcConfClause[];
  }
  | BrowsingRefusal;

/** Why the code checks refuse what would go to a site. */
const NOT_RELEASABLE =
  "what this would send the site may not go there: you, or the value, element, or address you named, hold what you read elsewhere";

/** Why the code checks refuse to open or close a session. */
const HOLDS_STATE =
  "sessions open and close only while you hold nothing of the person's accounts and nothing released to a site";

/**
 * Takes `request` through the steps the module header lists, performs it if
 * every one passes, and records a receipt either way.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/126
export const performBlindAction = (
  deps: BlindActionDeps,
  request: BlindActionRequest,
): Promise<BlindActionOutcome> =>
  withReceipt(deps, {
    session: request.session,
    action: request.action,
    goal: request.goal,
  }, async (receipt) => {
    const session = deps.sessions.session(request.session);
    const locked = lockedDown(deps, session, request.action === "open");
    if (locked.error !== undefined) {
      return refused("code-checks", locked.error, locked.label);
    }
    const { site } = locked;
    if (
      request.action === "open" && "address" in request.url &&
      await siteOfAddress(deps, request.url.address) !== site
    ) {
      return refused(
        "code-checks",
        "the address is not known to be on the session's site",
      );
    }
    const planned = planOperation(deps, request, site);
    if (planned.error !== undefined) {
      return refused("code-checks", planned.error, planned.carried);
    }
    const sent = [...deps.pcConfidentiality, ...planned.carried];
    const release = releaseProblem(deps.sessions, sent, locked.session);
    if (release !== undefined) {
      return {
        ...release,
        confidentiality: [...release.confidentiality, ...planned.carried],
      };
    }
    const { address, ref, proposalValue: value } = planned;
    const released = browsingHoldsReleasedValue(sent);
    if (request.action === "open" && released && locked.session.away) {
      return refused(
        "code-checks",
        "the session is away, and no checker can read its page",
        [
          ...deps.sessions.confidentialityOf(locked.session, undefined),
          ...planned.carried,
        ],
      );
    }
    propose(receipt, {
      ...(address !== undefined ? { address: address.digested } : {}),
      ...(ref !== undefined ? { ref } : {}),
      ...(request.action === "press" ? { key: request.key } : {}),
      ...(value !== undefined ? { value } : {}),
    });
    const consented = await consentStep(
      deps,
      {
        goal: request.goal,
        action: `${request.action} on ${site}${
          request.action === "press" ? `, the key ${request.key}` : ""
        }${address === undefined ? "" : `, opening ${address.shown}`}${
          value === undefined ? "" : `, entering ${JSON.stringify(value)}`
        }`,
        site,
        shown: planned.shown,
        ...(planned.card !== undefined
          ? { nameable: planned.card.consents }
          : {}),
      },
      receipt,
    );
    if (consented.refusal !== undefined) {
      return consented.refusal;
    }
    deps.sessions.noteSent(request.session, sent);
    const read = [...consented.read];
    if (request.action === "open" && released) {
      const checked = await checkerStep(
        deps,
        locked.session,
        browsingCheckersFor("elevated"),
        request.goal,
        {
          text: `open ${address?.shown}. The action is elevated.`,
          shown: planned.shown,
        },
        receipt,
      );
      receipt.tier = "elevated";
      for (const clause of checked.read) read.push(clause);
      if (checked.refusal !== undefined) {
        return {
          ...checked.refusal,
          confidentiality: [...read, ...checked.refusal.confidentiality],
        };
      }
    }
    if (ref !== undefined) {
      if (value !== undefined) {
        deps.sessions.holdAccountData(locked.session);
      }
      const described = await deps.sessions.perform(
        request.session,
        { action: "describe", ref },
        deps.signal,
      );
      if (described.status !== "ok") {
        return refused(
          described.status === "off-site" ? "code-checks" : "describe",
          `the browser host answered ${described.status}`,
          [
            ...deps.sessions.confidentialityOf(locked.session, described.page),
            ...read,
          ],
        );
      }
      // What the description showed decides which checkers run.
      for (
        const clause of deps.sessions.confidentialityOf(
          locked.session,
          described.page,
        )
      ) read.push(clause);
      const tier = browsingActionTier({
        action: request.action === "open" ? undefined : request.action,
        element: described.element,
        valueKind: "value" in request ? request.value.kind : undefined,
        sent,
      });
      receipt.tier = tier;
      describe(receipt, described.element);
      const { password, oneTimeCode, card } = described.element.formHas;
      if (password || oneTimeCode || card) {
        deps.sessions.holdAccountData(locked.session);
      }
      if (value !== undefined && browsingIsPasswordField(described.element)) {
        return refused(
          "describe",
          "no agent enters a value into a password field",
          read,
        );
      }
      const cardRefused = cardRefusal(
        deps.sessions,
        planned.card,
        consented.consent,
        described.element,
      );
      if (cardRefused !== undefined) {
        return { ...cardRefused, confidentiality: [...read] };
      }
      const checked = await checkerStep(
        deps,
        locked.session,
        browsingCheckersFor(tier),
        request.goal,
        {
          text: describeProposal(
            request,
            ref,
            described.element,
            tier,
            value,
          ),
          // The proposal quotes the description.
          shown: [...planned.shown, ...read],
        },
        receipt,
      );
      // Which checkers refused tells what the description showed, too.
      if (checked.refusal !== undefined) {
        return {
          ...checked.refusal,
          confidentiality: [...read, ...checked.refusal.confidentiality],
        };
      }
      for (const clause of checked.read) read.push(clause);
    }
    // The page may have changed while the checkers ran.
    const now = deps.sessions.session(request.session) ?? locked.session;
    const changed = releaseProblem(deps.sessions, sent, now) ??
      cardProblem(planned, now);
    if (changed !== undefined) {
      return {
        ...changed,
        confidentiality: [...changed.confidentiality, ...read],
      };
    }
    noteJudged(deps.sessions, request.session, read);
    const result = await deps.sessions.perform(
      request.session,
      planned.hostOperation,
      deps.signal,
      consented.grant,
    );
    if (result.status !== "ok") {
      return {
        outcome: "failed",
        code: result.status,
        confidentiality: [
          ...deps.sessions.confidentialityOf(locked.session, result.page),
          ...read,
        ],
      };
    }
    const after = deps.sessions.session(request.session) ?? locked.session;
    return {
      outcome: "performed",
      away: result.page.away === true,
      confidentiality: [
        ...deps.sessions.confidentialityOf(after, result.page),
        ...read,
      ],
    };
  });

/**
 * Signs a locked-down session in under consent: the code checks, the consent
 * checker, and the checkers of an elevated action judge the goal "sign in to
 * <site> to <purpose>" on the session's current page, and then the host
 * copies the person's sign-in. A receipt is recorded either way.
 */
export const performSignIn = (
  deps: BlindActionDeps,
  { session, from, purpose }: SignInRequest,
): Promise<ElevatedOutcome> =>
  performElevated(deps, {
    session,
    receipt: { action: "sign-in", from },
    goalOn: (site) => `sign in to ${site} to ${purpose}`,
    action: `sign-in, from ${
      from === "owner"
        ? "the person, who is asked to sign in"
        : "the person's own browser profile"
    }`,
    text: `${
      from === "owner"
        ? "ask the person to sign in to this site in their own browser profile, and then "
        : ""
    }copy the person's sign-in for this site into the session`,
    operation: { action: "sign-in", from },
  });

/**
 * Hands a locked-down session's page to the person under consent, for one of
 * the host's reasons, and waits for them to say they are done or to decline,
 * or for the run to end. The host is sent the reason, and no words.
 * It passes the steps of a sign-in before the person is asked, with the goal
 * "have the person act on <site> (<reason>) to <purpose>". A receipt is
 * recorded either way.
 */
export const performHandOff = (
  deps: BlindActionDeps,
  { session, reason, purpose }: HandOffRequest,
): Promise<ElevatedOutcome> =>
  performElevated(deps, {
    session,
    receipt: { action: "hand-off", reason },
    goalOn: (site) =>
      `have the person act on ${site} (${reason}) to ${purpose}`,
    action: `hand the page to the person to act on (${reason})`,
    text: `ask the person to act on this page themself (${reason})`,
    operation: { action: "handoff", reason },
  });

/** Helper for the sign-in and the hand-off, which takes one through its steps. */
const performElevated = (
  deps: BlindActionDeps,
  request: {
    session: string;
    receipt: Pick<BrowsingActionReceipt, "action" | "from" | "reason">;
    goalOn: (site: string) => string;

    /** What the consent checker is told of the action, less its site. */
    action: string;

    /** What the checkers are told of it. */
    text: string;
    operation: Extract<
      BrowserHostOperation,
      { action: "sign-in" | "handoff" }
    >;
  },
): Promise<ElevatedOutcome> => {
  const session = deps.sessions.session(request.session);
  const goal = request.goalOn(session?.site ?? "the site");
  return withReceipt(deps, {
    session: request.session,
    ...request.receipt,
    goal,
    tier: "elevated",
  }, async (receipt) => {
    const locked = lockedDown(deps, session, false);
    if (locked.error !== undefined) {
      return refused("code-checks", locked.error, locked.label);
    }
    const { operation } = request;
    const declinedBefore = (): BrowsingRefusal | undefined => {
      const answer = asksThePerson(operation)
        ? deps.sessions.declined(operation.action, locked.site)
        : undefined;
      return answer === undefined ? undefined : refused(
        "code-checks",
        "the person has declined this for the site, so they are not asked again",
        [
          ...answer,
          ...deps.sessions.confidentialityOf(locked.session, undefined),
        ],
      );
    };
    const before = declinedBefore();
    if (before !== undefined) {
      return before;
    }
    // What it sends the site: the main agent's context, and the person's state,
    // which goes only to a page that loaded over verified TLS.
    const sent = [
      ...deps.pcConfidentiality,
      webAccountDataConfidentiality(deps.sessions.person, locked.site),
    ];
    const release = releaseProblem(deps.sessions, sent, locked.session);
    if (release !== undefined) {
      return release;
    }
    propose(receipt, {});
    const consented = await consentStep(
      deps,
      {
        goal,
        action: `on ${locked.site}: ${request.action}`,
        site: locked.site,
        shown: [],
      },
      receipt,
    );
    if (consented.refusal !== undefined) {
      return consented.refusal;
    }
    deps.sessions.noteSent(request.session, deps.pcConfidentiality);
    deps.sessions.holdAccountData(locked.session);
    const checked = await checkerStep(
      deps,
      locked.session,
      browsingCheckersFor("elevated"),
      goal,
      {
        text: `${request.text}, as it stands now. The action is elevated.`,
        shown: [],
      },
      receipt,
    );
    const read = [...consented.read, ...checked.read];
    const current = () =>
      deps.sessions.session(request.session) ?? locked.session;
    // The page may have changed while the checkers ran.
    const refusal = checked.refusal ??
      releaseProblem(deps.sessions, sent, current()) ??
      declinedBefore();
    if (refusal !== undefined) {
      return {
        ...refusal,
        confidentiality: [...refusal.confidentiality, ...read],
      };
    }
    noteJudged(deps.sessions, request.session, read);
    const result = await deps.sessions.perform(
      request.session,
      operation,
      deps.signal,
      consented.grant,
    );
    const confidentiality = [
      ...deps.sessions.confidentialityOf(current(), result.page),
      ...read,
    ];
    if (result.status !== "ok") {
      return { outcome: "failed", code: result.status, confidentiality };
    }
    const { handoff } = result;
    if (handoff !== undefined) {
      receipt.handoff = handoff;
    }
    if (handoff === "declined") {
      deps.sessions.noteDeclined(
        operation.action,
        locked.site,
        confidentiality,
      );
    }
    return {
      outcome: "performed",
      ...(handoff !== undefined ? { handoff } : {}),
      confidentiality,
    };
  });
};

/**
 * Opens a session for the main agent. Its first load sends the site the main
 * agent's context, so a read-only session opens only for a context that may
 * go to any site, and a locked-down session passes the code checks and
 * consent, as an `open` on its site does. The harness computes no site, so a
 * locked-down session opened by address, whose site the browser host decides,
 * opens only for a context that may go to any site. Neither opens while the
 * context holds the person's state on a site. A URL reference a locked-down
 * session minted opens only in that session, never in a new one.
 */
export const performSessionOpen = async (
  deps: BlindActionDeps,
  request: SessionOpenRequest,
): Promise<SessionOpenOutcome> => {
  let target: string | BrowserHostUrlRef;
  let site: string | null | undefined;
  let shown: string;
  let carried: readonly CfcConfClause[] = [];

  // The site of a session opened on a URL reference is the reference's,
  // whose holder learns it under the reference's label, not its address.
  let siteLabel: readonly CfcConfClause[] = [];
  if ("address" in request.url) {
    target = request.url.address;
    shown = target;
  } else {
    const url = deps.sessions.urlRef(request.url.token);
    if (url === undefined) {
      return refused(
        "code-checks",
        "the URL reference names nothing this run holds",
      );
    }
    siteLabel = siteLabelOfUrl(url.confidentiality);
    if (!url.opensAnywhere) {
      return refused(
        "code-checks",
        "a URL reference a locked-down session minted opens only in that session",
        siteLabel,
      );
    }
    target = url.target;
    site = url.site;
    shown = site ?? "an address on no site";
    carried = url.confidentiality;
    if (request.kind === "locked-down" && !isHttpsSite(site)) {
      return refused(
        "code-checks",
        "a locked-down session opens only on an https site",
        siteLabel,
      );
    }
  }
  const sent = [...deps.pcConfidentiality, ...carried];
  if (browsingHoldsPersonsState(sent)) {
    return refused("code-checks", HOLDS_STATE, siteLabel);
  }
  const name = deps.sessions.newSessionName(request.kind);
  const open = async (grant?: AbortSignal): Promise<SessionOpenOutcome> => {
    deps.sessions.noteScope(sent);
    deps.sessions.noteSent(name, sent);
    const result = await deps.sessions.perform(
      name,
      { action: "session-open", kind: request.kind, url: target },
      deps.signal,
      grant,
    );
    const opened = deps.sessions.session(name);
    // A session that did not open tells of the page its first load reached,
    // and of how its site was chosen. A locked-down session the person may
    // have acted in holds their account data on its bound site, which is known
    // only from a URL reference; without one, the host's code goes unsaid.
    if (result.status !== "ok") {
      const { account } = result;
      const held = request.kind === "locked-down" &&
        (account === undefined || account.input || account.signOn);
      return {
        outcome: "failed",
        code: held && site === undefined ? "failed" : result.status,
        confidentiality: [
          ...siteLabel,
          ...browsingResultConfidentiality(
            result.page?.sites ?? [site ?? "null"],
            deps.sessions.sessionLabelOf(name),
          ),
          ...(held && site !== undefined && site !== null
            ? [webAccountDataConfidentiality(deps.sessions.person, site)]
            : []),
        ],
      };
    }
    return opened === undefined
      ? { outcome: "failed", code: "session-ended", confidentiality: siteLabel }
      : {
        outcome: "performed",
        session: opened,
        // That it opened, a fixed fact, tells of its first load.
        confidentiality: [
          ...siteLabel,
          ...browsingInertLabel(
            deps.sessions.confidentialityOf(opened, undefined),
          ).confidentiality ?? [],
        ],
      };
  };
  if (request.kind === "read-only") {
    return browsingReleasableToResearch(
        sent,
        deps.sessions.task,
        site ?? undefined,
      )
      ? await open()
      : refused(
        "code-checks",
        "a read-only session sends its sites everything you hold, and you hold what you read in the person's accounts or data",
        siteLabel,
      );
  }
  const goal = `open a session on ${shown} to ${
    request.purpose ?? "do what the person asked"
  }`;
  return withReceipt(deps, {
    session: name,
    action: "session-open",
    goal,
  }, async (receipt) => {
    const { task } = deps.sessions;
    // A session not yet open has no verified audience.
    const releasable = site === undefined || site === null
      ? browsingReleasableToResearch(sent, task)
      : browsingReleasableToSite(sent, site, task, false);
    if (!releasable) {
      return refused("code-checks", NOT_RELEASABLE, siteLabel);
    }
    receipt.site = site ?? null;
    propose(receipt, {
      address: typeof target === "string" ? target : target.ref,
    });
    const consented = await consentStep(
      deps,
      {
        goal,
        action: `open a locked-down session on ${shown}`,
        site: site ?? null,
        shown: siteLabel,
      },
      receipt,
    );
    if (consented.refusal !== undefined) {
      return consented.refusal;
    }
    const outcome = await open(consented.grant);
    if (outcome.outcome === "performed") {
      receipt.site = outcome.session.site;
    }
    return outcome;
  }, siteLabel);
};

/**
 * Closes the session `name` for the main agent, whose context its site learns
 * something of by the closing: a locked-down session closes only for a context
 * that may go to its site, a read-only one only for one that may go to any,
 * and neither while the context holds the person's state on a site. One that
 * may not close ends with the job or the browsing scope.
 */
export const performSessionClose = async (
  deps: Pick<BlindActionDeps, "sessions" | "pcConfidentiality" | "signal">,
  name: string,
): Promise<SessionCloseOutcome> => {
  const { sessions, pcConfidentiality } = deps;
  const session = sessions.session(name);
  if (session === undefined) {
    return refused("code-checks", "no open session has that name");
  }
  const problem = browsingHoldsPersonsState(pcConfidentiality)
    ? refused("code-checks", HOLDS_STATE)
    : session.kind === "locked-down"
    ? releaseProblem(sessions, pcConfidentiality, session)
    : browsingReleasableToResearch(pcConfidentiality, sessions.task)
    ? undefined
    : refused("code-checks", NOT_RELEASABLE);
  if (problem !== undefined) {
    return problem;
  }
  sessions.noteScope(pcConfidentiality);
  // A successful close forgets the session label. A refusal can add to it.
  const before = sessions.confidentialityOf(session, undefined);
  const result = await sessions.perform(
    name,
    { action: "session-close" },
    deps.signal,
  );
  return result.status === "ok" || result.status === "session-ended"
    ? { outcome: "performed", confidentiality: before }
    : {
      outcome: "failed",
      code: result.status,
      confidentiality: sessions.confidentialityOf(session, undefined),
    };
};

/** Helper for the pipelines, which builds a refusal. */
const refused = (
  step: BrowsingActionStep,
  reason: string,
  confidentiality: readonly CfcConfClause[] = [],
): BrowsingRefusal => ({ outcome: "refused", step, reason, confidentiality });

/**
 * Helper for the pipelines, which joins the caveats of what those who judged
 * an action read to the label of the session `name`, which it is taken in.
 */
const noteJudged = (
  sessions: BrowsingSessions,
  name: string,
  read: readonly CfcConfClause[],
): void =>
  sessions.noteSent(name, browsingSentConfidentiality(read, sessions.task));

/**
 * Helper for the pipelines, which runs `steps` with a receipt of `base`,
 * completes the receipt from the outcome, and records it with the label of
 * what decided it, the outcome's. When they throw, the receipt is recorded as
 * one that failed, without the verdicts and digests the steps decided from
 * what they read, under `known`, the label of how the action was chosen,
 * and of what its session shows.
 */
const withReceipt = async <
  T extends { outcome: string; confidentiality: readonly CfcConfClause[] },
>(
  deps: BlindActionDeps,
  base:
    & Pick<BrowsingActionReceipt, "session" | "action" | "goal">
    & Partial<Pick<BrowsingActionReceipt, "from" | "reason" | "tier">>,
  steps: (receipt: BrowsingActionReceipt) => Promise<T | BrowsingRefusal>,
  known: readonly CfcConfClause[] = [],
): Promise<T | BrowsingRefusal> => {
  const receipt: BrowsingActionReceipt = {
    type: "action",
    id: crypto.randomUUID(),
    at: deps.now(),
    run: deps.runId,
    site: deps.sessions.session(base.session)?.site ?? null,
    verdicts: [],
    outcome: "refused",
    ...base,
  };
  let outcome: T | BrowsingRefusal;
  try {
    outcome = await steps(receipt);
  } catch (error) {
    const record = deps.sessions.session(base.session);
    const { proposalDigest: _p, actionDigest: _a, ...decided } = receipt;
    await deps.sessions.receipt({
      ...decided,
      verdicts: [],
      outcome: "failed",
      label: {
        confidentiality: [
          ...known,
          ...(record === undefined
            ? []
            : deps.sessions.confidentialityOf(record, undefined)),
        ],
      },
    });
    throw error;
  }
  receipt.outcome = outcome.outcome === "performed"
    ? "performed"
    : outcome.outcome === "failed"
    ? "failed"
    : "refused";
  if ("step" in outcome) {
    receipt.refusedAt = outcome.step;
  }
  receipt.label = { confidentiality: [...outcome.confidentiality] };
  await deps.sessions.receipt(receipt);
  return outcome;
};

/**
 * Helper for the pipelines, which returns `session` and its bound site when
 * it is a locked-down session on its site, or one away from it when
 * `awayAllowed`, or says why it takes no action.
 */
const lockedDown = (
  deps: BlindActionDeps,
  session: BrowsingSessionRecord | undefined,
  awayAllowed: boolean,
):
  | { session: BrowsingSessionRecord; site: string; error?: undefined }
  | {
    session?: undefined;
    site?: undefined;
    error: string;

    /** The label of what the refusal tells of the session. */
    label: readonly CfcConfClause[];
  } =>
  session === undefined
    ? { error: "no open session has that name", label: [] }
    : session.kind !== "locked-down" || !isHttpsSite(session.site)
    ? {
      error: "actions are taken only on a locked-down session on an https site",
      label: [],
    }
    : session.away && !awayAllowed
    ? {
      error:
        "the session is away from its site; open an address on its site first",
      label: deps.sessions.confidentialityOf(session, undefined),
    }
    : { session, site: session.site };

/**
 * Helper for the pipelines, which returns the refusal of the code checks when
 * `sent` may not go to `session`'s site, or `undefined` when it may: every
 * clause allows the site, and what goes only to a verified audience goes
 * only while the session's page on its site loaded over verified TLS.
 */
const releaseProblem = (
  sessions: BrowsingSessions,
  sent: readonly CfcConfClause[],
  session: BrowsingSessionRecord,
): BrowsingRefusal | undefined => {
  const releasable = (verified: boolean) =>
    session.site !== null &&
    browsingReleasableToSite(
      sent,
      session.site,
      sessions.task,
      verified,
    );
  return releasable(session.verified) ? undefined : releasable(true)
    ? refused(
      "code-checks",
      "the session's page on its site did not load over verified TLS, so nothing of the person's may go to it",
      sessions.confidentialityOf(session, undefined),
    )
    : refused("code-checks", NOT_RELEASABLE);
};

/** Why an action that enters a payment card number the person wrote is refused. */
const CARD_NEEDS_TLS =
  "a payment card number goes only to a page that loaded over verified TLS";

/**
 * Helper for {@link performBlindAction}, which refuses an action that enters a
 * payment card number the person wrote on a page of `session` that did not
 * load over verified TLS.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/126
const cardProblem = (
  planned: { card?: PlannedCard },
  session: BrowsingSessionRecord | undefined,
): BrowsingRefusal | undefined =>
  planned.card !== undefined && session?.verified !== true
    ? refused("code-checks", CARD_NEEDS_TLS)
    : undefined;

/**
 * Helper for {@link performBlindAction}: R-card, which releases the payment
 * card number `card` to the session's site only through the alternative of its
 * label for `consent`, the consent the consent checker named, which must be
 * one whose words hold the number, and only into a card-number field
 * (`autocomplete` `cc-number`) of `element`. The session's being locked-down,
 * bound to its site and verified are checked before and after.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/126
const cardRefusal = (
  sessions: BrowsingSessions,
  card: PlannedCard | undefined,
  consent: string | undefined,
  element: BrowserHostElement,
): BrowsingRefusal | undefined => {
  if (card === undefined) return undefined;
  const released = clauseAlternatives(card.confidentiality).some((atom) =>
    isResourceOf(atom, CARD_NUMBER_CLASS) &&
    atom.subject === sessions.person && isObjectNotArray(atom.scope) &&
    atom.scope.intentId === consent
  );
  return !released
    ? refused(
      "consent",
      "the consent the consent checker named does not hold this payment card number in its words",
    )
    : element.tag !== "input" ||
        !/(^|\s)cc-number(\s|$)/i.test(element.autocomplete ?? "")
    ? refused(
      "describe",
      "a payment card number goes only into a card-number field",
    )
    : undefined;
};

/**
 * Helper for {@link performBlindAction}, which returns the `https` site of
 * `address` as the browser host computes it, or `null` when it has none.
 */
const siteOfAddress = async (
  deps: BlindActionDeps,
  address: string,
): Promise<string | null> => {
  const url = URL.parse(address);
  return url?.protocol === "https:"
    ? (await deps.sessions.siteOf([url.hostname], deps.signal))[0]
    : null;
};

/** A payment card number the person wrote, as an operation enters it. */
interface PlannedCard {
  /** Its label, which only R-card releases. */
  confidentiality: CfcConfClause;

  /** The consents whose words hold it, by intent id. */
  consents: readonly string[];
}

/** An operation ready to send, or why the request cannot become one. */
type PlannedOperation =
  | {
    /** Only the host receives this operation, which can carry card digits. */
    hostOperation: BrowserHostPageOperation;

    /** The host ref the operation is aimed at, which `describe` reports on. */
    ref?: string;

    /** Text for the judges and receipt. A card appears as a description and token. */
    proposalValue?: string;

    /** The payment card number the person wrote that the value is, if it is one. */
    card?: PlannedCard;

    /**
     * The address an `open` loads: as those who judge it are shown it, which
     * of a URL reference is its site, and as its digest takes it.
     */
    address?: { shown: string; digested: string };

    /** The labels of the references and the value the action carries. */
    carried: readonly CfcConfClause[];

    /** The labels of what those who judge it are shown of those. */
    shown: readonly CfcConfClause[];
    error?: undefined;
  }
  | {
    hostOperation?: undefined;
    error: string;

    /** The label of the reference that decided it. */
    carried?: readonly CfcConfClause[];
  };

/**
 * Helper for {@link performBlindAction}, which carries out the code checks on
 * the request's references and value, and builds the operation.
 */
const planOperation = (
  deps: BlindActionDeps,
  request: BlindActionRequest,
  site: string,
): PlannedOperation => {
  if (request.action === "open") {
    if ("address" in request.url) {
      return {
        hostOperation: { action: "open", url: request.url.address },
        address: {
          shown: request.url.address,
          digested: request.url.address,
        },
        carried: [],
        shown: [],
      };
    }
    const url = deps.sessions.urlRef(request.url.token);
    if (url === undefined) {
      return { error: "the URL reference names nothing this run holds" };
    }
    if (url.site !== site) {
      return {
        error: "the URL reference is not on the session's site",
        carried: siteLabelOfUrl(url.confidentiality),
      };
    }
    if (!url.opensAnywhere && url.session !== request.session) {
      return {
        error:
          "a URL reference a locked-down session minted opens only in that session",
        carried: siteLabelOfUrl(url.confidentiality),
      };
    }
    return {
      hostOperation: { action: "open", url: url.target },
      address: { shown: `an address on ${site}`, digested: url.target.ref },
      carried: url.confidentiality,
      shown: siteLabelOfUrl(url.confidentiality),
    };
  }
  const node = deps.sessions.nodeRef(request.node);
  if (node === undefined) {
    return { error: "the node reference names nothing this run holds" };
  }
  if (node.session !== request.session) {
    return {
      error: "the node reference names an element of another session",
      carried: node.confidentiality,
    };
  }
  const { ref } = node;
  const carried = node.confidentiality;
  const aimed = (
    operation: BrowserHostPageOperation,
    value?: {
      text: string;
      label: readonly CfcConfClause[];

      /** The label of what judges are shown of it, when that is not `label`. */
      shown?: readonly CfcConfClause[];
      card?: PlannedCard;
    },
  ): PlannedOperation => ({
    hostOperation: operation,
    ref,
    ...(value !== undefined ? { proposalValue: value.text } : {}),
    ...(value?.card !== undefined ? { card: value.card } : {}),
    carried: [...carried, ...value?.label ?? []],
    shown: [...carried, ...value?.shown ?? value?.label ?? []],
  });
  switch (request.action) {
    case "click":
      return aimed({ action: "click", ref });
    case "check":
      return aimed({ action: "check", ref });
    case "press": {
      const key = BROWSER_HOST_KEYS.find((known) => known === request.key);
      return key === undefined
        ? {
          error: `press takes one of the keys ${BROWSER_HOST_KEYS.join(", ")}`,
        }
        : aimed({ action: "press", key, ref });
    }
    case "select":
    case "fill":
    case "type": {
      const { value } = request;
      if (value.kind !== "ref") {
        return aimed({
          action: request.action,
          ref,
          value: { kind: "text", text: value.text },
        }, { text: value.text, label: [] });
      }
      // A payment card number the person wrote is the person's, or a card
      // number under each consent whose words hold it, which only R-card
      // releases (`cardRefusal`), so it is not among what the release check
      // reads. Only a `fill` or a `type` enters it, and code sends it only to
      // a page that loaded over verified TLS, which is checked again once the
      // checkers have run. Those who judge it are told of it by its
      // description and its token, which the person's words showed them.
      // SPEC-PENDING https://github.com/commonfabric/specs/pull/126
      const card = deps.sessions.cardRef(value.token);
      if (card !== undefined) {
        if (request.action === "select") {
          return {
            error: "a payment card number is entered only by fill or type",
          };
        }
        if (deps.sessions.session(request.session)?.verified !== true) {
          return { error: CARD_NEEDS_TLS };
        }
        return aimed({
          action: request.action,
          ref,
          value: {
            kind: "handle-value",
            text: card.digits,
            description: card.description,
          },
        }, {
          text: `${card.description} (${value.token})`,
          label: [],
          shown: [deps.sessions.promptConfidentiality],
          card: {
            confidentiality: cardNumberConfidentiality(
              deps.sessions.person,
              card.consents,
            ),
            consents: [...card.consents],
          },
        });
      }
      const released = deps.sessions.valueRef(value.token);
      if (released === undefined) {
        return {
          error:
            "the value reference names nothing this run holds; a payment card number from an earlier run is one the person writes again",
        };
      }
      // A value released to the task goes wherever the task's words go.
      if (released.release.site !== null && released.release.site !== site) {
        return {
          error: "the value was released to another site",
          carried: released.confidentiality,
        };
      }
      // A release rests on the consent it was decided under, which this run
      // must hold.
      if (!deps.sessions.holdsConsent(released.release.intentId)) {
        return {
          error: "the value was released under consent this run does not hold",
          carried: released.confidentiality,
        };
      }
      if (released.value === undefined) {
        return {
          error:
            "the released hit holds no value to enter; a reader agent on the session can read it",
          carried: released.confidentiality,
        };
      }
      return aimed({
        action: request.action,
        ref,
        value: {
          kind: "handle-value",
          text: released.value,
          description: released.description,
        },
      }, { text: released.value, label: released.confidentiality });
    }
  }
};

/**
 * Helper for the openings and opens, which returns what the holder of a URL
 * reference labeled `confidentiality` learns its site under: the reference's
 * label, less its address's.
 */
const siteLabelOfUrl = (
  confidentiality: readonly CfcConfClause[],
): CfcConfClause[] =>
  confidentiality.filter((clause) =>
    !clauseAlternatives(clause).some((atom) =>
      isObjectNotArray(atom) && atom.type === CFC_ATOM_TYPE.Resource &&
      atom.class === URL_ADDRESS_CLASS
    )
  );

/**
 * Helper for the pipelines, which records the digest of the proposal `receipt`
 * is of: everything the consent checker judges, and the receipt's own id, so
 * that no verdict on one action is one on another.
 */
const propose = (
  receipt: BrowsingActionReceipt,
  facts: { address?: string; ref?: string; key?: string; value?: string },
): void => {
  const { address, ref, key, value } = facts;
  receipt.proposalDigest = digestOf([
    receipt.id,
    receipt.goal,
    receipt.action,
    receipt.from ?? null,
    receipt.reason ?? null,
    receipt.session,
    receipt.site,
    address ?? null,
    ref ?? null,
    key ?? null,
    value === undefined ? null : digestOf(value),
  ]);
  describe(receipt, null);
};

/**
 * Helper for the pipelines, which records the digest of the action `receipt`
 * is of, which the checkers judge: the proposal, and the facts the host
 * reported about its target, if it has one.
 */
const describe = (
  receipt: BrowsingActionReceipt,
  element: BrowserHostElement | null,
): void => {
  receipt.actionDigest = digestOf([receipt.proposalDigest ?? null, element]);
};

/** SHA-256, as hex, of `value` as JSON. */
const digestOf = (value: unknown): string =>
  encodeHex(sha256(new TextEncoder().encode(JSON.stringify(value))));

/**
 * Helper for the pipelines: step 2, which returns what the consent checker
 * read, with the refusal unless one of the run's consents covers `proposal`,
 * and the consent it named, which the receipt cites. A standing grant that
 * the checker named comes with its end (`grant`), which the operation it
 * allows is sent under, so that what only the grant covers ends with it.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/126
const consentStep = async (
  deps: BlindActionDeps,
  proposal: {
    goal: string;

    /** The whole action, in words. */
    action: string;

    /** The site it is taken on, when that is known. */
    site: string | null;

    /** The labels of what `action` says of references and values. */
    shown: readonly CfcConfClause[];

    /**
     * The consents the consent checker may name, by intent id, when not all
     * of them: those whose words hold the payment card number it enters.
     */
    nameable?: readonly string[];
  },
  receipt: BrowsingActionReceipt,
): Promise<
  {
    refusal?: BrowsingRefusal;
    read: readonly CfcConfClause[];

    /** The consent named, an intent's id or `want:<id>`. */
    consent?: string;
    grant?: AbortSignal;
  }
> => {
  const { goal, action, site, shown, nameable } = proposal;
  const { sessions } = deps;
  const { consent } = sessions;
  const grant = sessions.standingGrantEnds;
  const answer = await deps.runAgent({
    role: "consent-checker",
    site,
    question: consentCheckerQuestion(consent, goal, action, nameable),
    consent,
    ...(nameable !== undefined ? { nameable } : {}),
    shown,
  }, deps.signal);
  const verdict = consentVerdictOf(
    consent,
    answer,
    (id) => sessions.holdsConsent(id),
  );
  receipt.verdicts.push({
    by: "consent",
    verdict: answer.status === "answered" ? verdict !== undefined : null,
  });
  const read = answer.confidentiality;
  if (verdict === undefined) {
    return {
      read,
      refusal: refused(
        "consent",
        "the consent checker found the goal outside the person's consent",
        read,
      ),
    };
  }
  receipt.consent = verdict.consent.intentId;
  return {
    read,
    consent: verdict.consent.intentId,
    ...(verdict.consent.grant && grant !== undefined ? { grant } : {}),
  };
};

/**
 * Helper for the pipelines: step 4, which runs `checkers` concurrently and
 * returns what they read, with the refusal unless every one passes the
 * action. A checker's verdict was reached by reading the page, so the outcome
 * either way carries what all of them read.
 */
const checkerStep = async (
  deps: BlindActionDeps,
  session: BrowsingSessionRecord,
  checkers: readonly BrowsingChecker[],
  goal: string,
  proposal: { text: string; shown: readonly CfcConfClause[] },
  receipt: BrowsingActionReceipt,
): Promise<{ refusal?: BrowsingRefusal; read: readonly CfcConfClause[] }> => {
  const { sessions } = deps;
  // What the host last said of the session's page, which a checker's own
  // reading may have changed.
  const unreadable = (): BrowsingRefusal | undefined => {
    const current = sessions.session(session.name) ?? session;
    return sessions.admits(
        browsingCeilingOf("checker", session.site),
        sessions.contentConfidentialityOf(current, undefined),
      )
      ? undefined
      : refused(
        "checkers",
        "no checker may read the session's page",
        sessions.confidentialityOf(current, undefined),
      );
  };
  const before = unreadable();
  if (before !== undefined) {
    return { read: [], refusal: before };
  }
  const models = browsingCheckerModels(checkers, deps.checkerModels);
  const verdicts = await Promise.all(checkers.map(async (checker) => {
    const model = models.get(checker);
    const answer = await deps.runAgent({
      role: "checker",
      session: session.name,
      checker,
      question: [
        browsingCheckerQuestion(checker, goal),
        "",
        `The proposed action: ${proposal.text}`,
        "",
        `The person's goal: ${goal}`,
      ].join("\n"),
      shown: proposal.shown,
      ...(model !== undefined ? { model } : {}),
    }, deps.signal);
    const verdict =
      answer.status === "answered" && typeof answer.value === "boolean"
        ? answer.value
        : null;
    return { checker, verdict, read: answer.confidentiality };
  }));
  for (const { checker, verdict } of verdicts) {
    receipt.verdicts.push({ by: checker, verdict });
  }
  const refusing = verdicts.filter(({ checker, verdict }) =>
    verdict !== BROWSING_CHECKER_PASSING_VERDICT[checker]
  );
  const read = verdicts.flatMap((verdict) => verdict.read);
  const after = unreadable();
  if (after !== undefined) {
    return {
      read,
      refusal: {
        ...after,
        confidentiality: [...after.confidentiality, ...read],
      },
    };
  }
  return refusing.length === 0 ? { read } : {
    read,
    refusal: refused("checkers", "a checker refused it", read),
  };
};

/**
 * Helper for {@link performBlindAction}, which says in words what a checker
 * judges: the action, the element it is aimed at by its ref, and the value it
 * enters.
 */
const describeProposal = (
  request: BlindActionRequest,
  ref: string,
  element: BrowserHostElement,
  tier: BrowsingActionTier,
  value: string | undefined,
): string => {
  const target = `the element ${ref} (a ${element.role} named ${
    JSON.stringify(element.name)
  })`;
  const entered = value === undefined
    ? ""
    : ` with the value ${JSON.stringify(value)}`;
  const key = request.action === "press" ? ` the key ${request.key} on` : "";
  return `${request.action}${key} ${target}${entered}. The action is ${tier}.`;
};
