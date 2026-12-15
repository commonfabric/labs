/**
 * The receipts a run records about its agent browsing, so that the person can
 * inspect what each agent was asked and answered, and what each action on a
 * signed-in site was checked by. A receipt holds what the harness decided and
 * the typed values that crossed between agents, and never a checker's
 * reasoning, which was written after reading a page.
 */

import type { IFCLabel } from "@commonfabric/runner/cfc";

import type {
  BrowserHostHandoffReason,
  BrowserHostSignInSource,
} from "./browser-host.ts";

/** The roles of the agents a browsing run starts. */
export type BrowsingAgentRole =
  | "research"
  | "logged-in"
  | "reader"
  | "checker"
  | "consent-checker"
  | "finder";

/**
 * The steps of an action on a locked-down session, in the order they run;
 * the step that refused an action is reported by its name.
 */
export type BrowsingActionStep =
  | "code-checks"
  | "consent"
  | "describe"
  | "checkers";

/** Who judged a proposed action. */
export type BrowsingVerdictSource = "consent" | "goal" | "scam" | "side-effect";

/** What the receipts have in common. */
interface BrowsingReceiptBase {
  /** When the harness recorded the receipt, as an ISO 8601 time. */
  at: string;

  /** The run that recorded it. */
  run: string;

  /**
   * The label of what decided the receipt beyond the main agent's own words:
   * of an answer, what its subagent read, and of an action, what its outcome
   * was decided from. Whoever stores the receipt joins the label of the main
   * agent's model context when it was recorded, which covers a question or a
   * goal the main agent wrote, and stores the label with it (CFC
   * §13.13.19.14).
   */
  label?: IFCLabel;
}

/** A subagent a browsing run started. */
export interface BrowsingSubagentReceipt extends BrowsingReceiptBase {
  type: "subagent";

  /** The subagent's run. */
  id: string;
  role: BrowsingAgentRole;

  /** The session it was given, when it was given one. */
  session?: string;
  question: string;

  /** The schema of the answer it was asked for. */
  schema: unknown;
}

/** How a subagent finished. */
export interface BrowsingAnswerReceipt extends BrowsingReceiptBase {
  type: "answer";

  /** The subagent's run. */
  subagent: string;

  /**
   * `answered` when it returned a value that matched its schema, and
   * `no-answer` when it ended without one.
   */
  status: "answered" | "no-answer";

  /** The typed value, with references as the tokens the asker received. */
  value?: unknown;
}

/**
 * A proposed action on a locked-down session, a sign-in or a hand-off to the
 * person included.
 */
export interface BrowsingActionReceipt extends BrowsingReceiptBase {
  type: "action";

  /** Unique among the run's receipts. */
  id: string;
  session: string;

  /** The session's bound site. */
  site: string | null;

  /** The action, `sign-in`, or `hand-off`. */
  action: string;

  /** For a sign-in, where the sign-in was copied from. */
  from?: BrowserHostSignInSource;

  /** For a hand-off, why the person is asked. */
  reason?: BrowserHostHandoffReason;
  goal: string;
  tier?: "ordinary" | "elevated";

  /**
   * SHA-256, as hex, of the proposal the consent checker judged: its `id`,
   * which no other action shares, with its goal, operation, session, site,
   * address, element, and value.
   */
  proposalDigest?: string;

  /**
   * SHA-256, as hex, of the action the checkers judged: `proposalDigest`, with
   * the facts the browser host reported about the element.
   */
  actionDigest?: string;

  /** Each verdict given, or `null` for a judge that gave no answer. */
  verdicts: { by: BrowsingVerdictSource; verdict: boolean | null }[];

  /**
   * The consent the consent checker named as covering the action: an intent's
   * id, or `want:<id>` for a standing grant.
   */
  consent?: string;
  outcome: "performed" | "refused" | "failed";

  /** How the person ended a hand-off, or a sign-in from `owner`. */
  handoff?: "done" | "declined";

  /** The step that refused the action. */
  refusedAt?: BrowsingActionStep;
}

/**
 * A source a need's search did not ask, by the id the command host gives it:
 * one the person switched off, or one the person never connected.
 */
export interface BrowsingSourceLeftOut {
  source: string;
  reason: "switched-off" | "not-connected";
}

/**
 * Why a need has no outcome. Before any search: the run had released its last
 * value to the task (`count`), the need had no basis (`no-basis`), the
 * stating agent held a clause the person may not add to (`label`), or the
 * need names a site to read at and the host keeps no scope for a reading run
 * (`reading-unavailable`). Of the
 * search: it, or the reading run that stands for it, did not complete
 * (`search-failed`), nothing was found and a
 * source that was asked was not read (`source-unanswered`) or none was
 * (`source-unread`), the command host refused it
 * (`search-refused`) or had no source to search (`no-source`), a hit carried
 * no label (`unlabeled-hit`), or a hit was not the person's alone
 * (`not-the-persons-alone`). At any point: the standing grant the need rested
 * on ended (`consent-ended`).
 */
export type BrowsingNeedReason =
  | "count"
  | "no-basis"
  | "label"
  | "reading-unavailable"
  | "search-failed"
  | "source-unanswered"
  | "source-unread"
  | "search-refused"
  | "no-source"
  | "unlabeled-hit"
  | "not-the-persons-alone"
  | "consent-ended";

/**
 * A need an agent stated: what it asked for of the person's, in what form, at
 * what precision, to where, and for what stated reason, and whether a value
 * was released for it.
 */
export interface BrowsingNeedReceipt extends BrowsingReceiptBase {
  type: "need";

  /**
   * The need as code checked it: the agent's words, and its schema with only
   * what code validates.
   */
  need: unknown;

  /**
   * `released` and `none` are the outcomes of a need whose search answered
   * with the person's own data. `refused` is a need that code or the command
   * host refused, and `failed` one whose search did not complete; `reason`
   * says which.
   */
  outcome: "released" | "none" | "refused" | "failed";

  /** Why a need was refused or failed. */
  reason?: BrowsingNeedReason;

  /**
   * For `none`, the sources of the person's that the search did not ask,
   * because the person switched them off or never connected them. Absent
   * where there are none.
   */
  leftOut?: BrowsingSourceLeftOut[];

  /**
   * For a release, its evidence: `NeedReleased` or `ReleaseDecided`, with
   * `Generalized`, and `NeedConsented` where the consent checker assessed the
   * need. Each is bound to the value by its digest and holds no value.
   */
  evidence?: unknown[];
}

/**
 * A browsing run a job's agent started, or asked to start and was refused
 * (CFC §13.13.19.13, BD33): its task text, the needs its starter supplied
 * values for, what the start rested on, and how it ended. It holds the task
 * text whole, which is the value the start releases and may quote whatever
 * the starter wrote into it, and never the value of a need the starter
 * supplied.
 */
export interface BrowsingStartReceipt extends BrowsingReceiptBase {
  type: "start";

  /** The task text the run's main agent was given. */
  task: string;

  /** Whether the task text is the person's own words, which code copied. */
  request: boolean;

  /** Whether the run goes on from an earlier one's transcript. */
  continues: boolean;

  /** The needs the starter supplied values for. */
  needs: BrowsingNeedReceipt["need"][];

  /**
   * `prompt` when R-prompt covers the task text, `uninfluenced` when nothing
   * someone else wrote had a part in the start, `assessed` when the consent
   * checker judged it, and `none` when the start had no basis.
   */
  basis: "prompt" | "uninfluenced" | "assessed" | "none";

  /** The evidence of the task text's release. */
  evidence?: unknown[];
  outcome: "started" | "refused";
}

/**
 * A reading run the harness started for a need that names a site whose
 * signed-in session shows its value (CFC §13.13.19.13, BD36): the scope it
 * read in, the need, the task text its main agent was given, the evidence
 * that released the need's text to the site, and whether it gave the need a
 * value. It holds no value. Its label is that of the need's text joined with
 * all the run observed, however it ended.
 */
export interface BrowsingReadingReceipt extends BrowsingReceiptBase {
  type: "reading";

  /** The reading run's own run. */
  id: string;

  /** The browsing scope minted for it, which its sessions were opened in. */
  scope: string;

  /** The site it read at. */
  site: string;

  /** The need, as code checked it. */
  need: unknown;

  /** The task text its main agent was given. */
  task: string;

  /** `ReleaseDecided` by `stated-need`, for the need's text at the site. */
  evidence: unknown[];

  /**
   * Whether it gave the need a value, `found`, or found none, `none`; or
   * `failed`, where its session did not open at the site or it ended in an
   * error, which is no outcome of the need.
   */
  outcome: "found" | "none" | "failed";
}

/** One receipt. */
export type BrowsingReceipt =
  | BrowsingSubagentReceipt
  | BrowsingAnswerReceipt
  | BrowsingActionReceipt
  | BrowsingNeedReceipt
  | BrowsingStartReceipt
  | BrowsingReadingReceipt;
