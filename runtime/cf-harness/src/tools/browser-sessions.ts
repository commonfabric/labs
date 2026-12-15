/**
 * The main agent's management of its browsing sessions: it opens, lists,
 * closes, and signs in sessions, and hands their pages to the person, and learns
 * of each it opened and did not close its name, kind, and site, which come from
 * the addresses it wrote. Whether a
 * session is away, or has ended, is the page's, the person's, or the browser's
 * doing, so the main agent learns it only by asking where the session is, under
 * the session's label. It never sees a page.
 */

import type { JSONSchema } from "@commonfabric/api";
import type { CfcConfClause, IFCLabel } from "@commonfabric/runner/cfc";

import {
  BROWSER_HOST_LOAD_STATES,
  BROWSER_HOST_SESSION_KINDS,
  BROWSER_HOST_SIGN_IN_SOURCES,
  type BrowserHostHandoffReason,
  type BrowserHostPage,
  type BrowserHostSessionKind,
} from "../contracts/browser-host.ts";
import {
  type BlindActionDeps,
  performHandOff,
  performSessionClose,
  performSessionOpen,
  performSignIn,
} from "../browsing/actions.ts";
import type { BrowsingSessionRecord } from "../browsing/sessions.ts";
import { browsingActionDeps, browsingRefusalOutput } from "./browser-act.ts";
import { browsingCeilingOf, browsingInertLabel } from "../cfc-browsing.ts";
import { browsingDestinationError } from "./browsing-backend.ts";
import type { HarnessToolDefinition } from "./types.ts";

/** What a `browser_sessions` call carries. */
export interface BrowserSessionsToolInput {
  action?: string;
  kind?: string;
  url?: string;
  urlRef?: string;
  session?: string;
  loadState?: string;
  from?: string;
  reason?: string;
  purpose?: string;
}

/** A session as the main agent learns of it. */
export interface BrowserSessionSummary {
  name: string;
  kind: BrowserHostSessionKind;
  site: string | null;
}

/** What `browser_sessions` returns. */
export type BrowserSessionsToolOutput =
  | {
    outputId: string;
    status: "ok";
    session?: BrowserSessionSummary;
    sessions?: BrowserSessionSummary[];

    /** For `locate`: whether the session is away, and where. */
    away?: boolean;
    site?: string | null;

    /** For `locate`: the committed address, as a URL reference. */
    urlRef?: string;

    /**
     * For opening a locked-down session: the values the run's starter
     * released to its site, each string as a value reference, and `null` for
     * a need read at a site that found none.
     */
    released?: { what?: string; value: unknown }[];
    signIn?: { handoff?: "done" | "declined" };
    handOff?: { handoff?: "done" | "declined" };
    cfc?: { observedLabel: IFCLabel };
  }
  | {
    outputId: string;
    status: "error";
    code:
      | "invalid_input"
      | "not_allowed"
      | "refused"
      | "failed"
      | "above_ceiling";
    message: string;
    refusedAt?: string;
    cfc?: { observedLabel: IFCLabel };
  };

const ACTIONS = [
  "open",
  "list",
  "locate",
  "close",
  "sign-in",
  "hand-off",
] as const;

/**
 * The reasons the main agent may hand a page to the person for: every one of
 * the host's but `sign-in`, since the person signs in through `sign-in` from
 * `owner`, in their own profile.
 */
const HAND_OFF_REASONS = [
  "one-time-code",
  "challenge",
  "choice",
] as const satisfies readonly BrowserHostHandoffReason[];

/** The fields each action reads, beyond the action. */
const ACTION_FIELDS: Record<typeof ACTIONS[number], readonly string[]> = {
  open: ["kind", "url", "urlRef", "purpose"],
  list: [],
  locate: ["session", "loadState"],
  close: ["session"],
  "sign-in": ["session", "from", "purpose"],
  "hand-off": ["session", "reason", "purpose"],
};

const INPUT_SCHEMA: JSONSchema = {
  type: "object",
  properties: {
    action: {
      type: "string",
      enum: [...ACTIONS],
      description: "What to do with sessions.",
    },
    kind: {
      type: "string",
      enum: [...BROWSER_HOST_SESSION_KINDS],
      description:
        "For open: read-only (keeps nothing; any site) or locked-down (bound to the site of an https url; may hold the person's sign-in).",
    },
    url: {
      type: "string",
      description: "For open: the address to open the session on.",
    },
    urlRef: {
      type: "string",
      description:
        "For open, instead of url: a URL reference a research agent returned.",
    },
    session: {
      type: "string",
      description:
        "For locate, close, sign-in, and hand-off: the session's name.",
    },
    loadState: {
      type: "string",
      enum: [...BROWSER_HOST_LOAD_STATES],
      description:
        "For locate: the load state to wait for first, as while a redirect brings a session back to its site.",
    },
    from: {
      type: "string",
      enum: [...BROWSER_HOST_SIGN_IN_SOURCES],
      description:
        "For sign-in: weaver-profile copies the person's existing sign-in for the site; owner asks the person to sign in first, and waits for them.",
    },
    reason: {
      type: "string",
      enum: [...HAND_OFF_REASONS],
      description:
        "For hand-off: why the person is asked. one-time-code: the page wants a code sent to them; challenge: it wants a person to prove they are one; choice: the next step is theirs, as paying in another site's frame is.",
    },
    purpose: {
      type: "string",
      description:
        "For sign-in, for hand-off, and for opening a locked-down session: what it is for, which the consent and checker agents judge.",
    },
  },
  required: ["action"],
  additionalProperties: false,
};

// SPEC-PENDING https://github.com/commonfabric/specs/pull/126
export const browserSessionsTool: HarnessToolDefinition<
  BrowserSessionsToolInput,
  BrowserSessionsToolOutput
> = {
  descriptor: {
    toolId: "browser_sessions",
    title: "Browser Sessions",
    description:
      "Manage this run's browser sessions, which you never see: open one (read-only, which keeps nothing and may visit any site, or locked-down, bound to one https site and able to hold the person's sign-in), list them, locate one (where its page is, and whether it is away from its site), close one, sign a locked-down one in, or hand a locked-down one's page to the person, for a step you cannot take yourself, and wait for them. Opening a locked-down session, signing one in, and handing one off are checked by agents before they happen, and sessions open and close only while you hold nothing of the person's accounts and nothing released to a site. Hand a session to an agent with ask_agent.",
    effectClass: "side-effect",
    inputSchema: INPUT_SCHEMA,
    tags: ["browser", "browsing"],
  },
  async invoke(context, input) {
    const outputId = context.nextOutputId("browser_sessions");
    const refuse = (
      message: string,
      code: "invalid_input" | "not_allowed" | "above_ceiling" | "failed" =
        "invalid_input",
    ): BrowserSessionsToolOutput => ({
      outputId,
      status: "error",
      code,
      message,
    });
    const failed = (status: string): BrowserSessionsToolOutput =>
      refuse(`the browser host answered ${status}`, "failed");
    const access = context.browsing;
    if (access?.role !== "main") {
      return refuse(
        "browser_sessions belongs to the main agent",
        "not_allowed",
      );
    }
    if (access.sessions.namesPassage(JSON.stringify(input))) {
      return refuse(
        "a passage reference goes only into your answer to the person",
        "not_allowed",
      );
    }
    const action = ACTIONS.find((known) => known === input.action);
    if (action === undefined) {
      return refuse(`action must be one of: ${ACTIONS.join(", ")}`);
    }
    const extra = Object.entries(input).find(([name, value]) =>
      value !== undefined && name !== "action" &&
      !ACTION_FIELDS[action].includes(name)
    )?.[0];
    if (extra !== undefined) {
      return refuse(`${extra} does not apply to ${action}`);
    }
    const { sessions } = access;
    // A reading run works in the one session the harness opened for it.
    if (
      access.reading !== undefined && (action === "open" || action === "close")
    ) {
      return refuse(
        "a reading run uses the one session the harness opened for it",
        "not_allowed",
      );
    }
    const fits = (confidentiality: readonly CfcConfClause[]) =>
      sessions.admits(browsingCeilingOf("main"), confidentiality);
    // What the main agent may not observe it learns nothing of but that, which
    // carries the label of what it may not.
    const above = (
      message: string,
      confidentiality: readonly CfcConfClause[],
    ): BrowserSessionsToolOutput => ({
      ...refuse(message, "above_ceiling"),
      cfc: { observedLabel: browsingInertLabel(confidentiality) },
    });
    const named = input.session === undefined
      ? undefined
      : sessions.session(input.session);
    switch (action) {
      case "open": {
        const kind = BROWSER_HOST_SESSION_KINDS.find((known) =>
          known === input.kind
        );
        if (kind === undefined) {
          return refuse("open requires kind read-only or locked-down");
        }
        if (
          kind === "locked-down" &&
          (typeof input.purpose !== "string" || input.purpose.trim() === "")
        ) {
          return refuse("opening a locked-down session states its purpose");
        }
        let url: { address: string } | { token: string };
        if (input.url !== undefined && input.urlRef === undefined) {
          const error = browsingDestinationError(input.url, kind);
          if (error !== undefined) {
            return refuse(error);
          }
          url = { address: input.url };
        } else if (input.urlRef !== undefined && input.url === undefined) {
          url = { token: input.urlRef };
        } else {
          return refuse("open takes a url or a urlRef, not both");
        }
        const deps = browsingActionDeps(
          context,
          access,
          kind === "locked-down",
        );
        if (deps.error !== undefined) {
          return refuse(deps.error, "not_allowed");
        }
        const outcome = await performSessionOpen(deps.deps, {
          kind,
          url,
          ...(input.purpose !== undefined ? { purpose: input.purpose } : {}),
        });
        if (outcome.outcome !== "performed") {
          return browsingRefusalOutput(sessions, outputId, outcome);
        }
        const confidentiality = [...outcome.confidentiality];
        if (!fits(confidentiality)) {
          return above(
            "the session opened, but your ceiling does not admit what its first load showed",
            confidentiality,
          );
        }
        // What the run's starter released to the session's site the main
        // agent is given now that it can enter it there. The closed forms are
        // from sets code checked, and every other string is a reference.
        const { site } = outcome.session;
        const held = kind === "locked-down" && site !== null
          ? sessions.takeHeldForSite(site)
          : [];
        const inert = browsingInertLabel(
          held.flatMap((value) => value.confidentiality),
        );
        return {
          outputId,
          status: "ok",
          session: summaryOf(outcome.session),
          ...(held.length > 0
            ? {
              released: held.map(({ what, value }) => ({
                ...(what !== undefined ? { what } : {}),
                value,
              })),
            }
            : {}),
          cfc: {
            observedLabel: held.length === 0 ? { confidentiality } : {
              confidentiality: [
                ...confidentiality,
                ...inert.confidentiality ?? [],
              ],
              integrity: [
                ...inert.integrity ?? [],
                ...held.flatMap((value) => value.integrity),
              ],
            },
          },
        };
      }
      case "list": {
        // The browser host is not asked: what became of a session depends on
        // its page.
        const confidentiality = sessions.scopeLabel;
        return fits(confidentiality)
          ? {
            outputId,
            status: "ok",
            sessions: sessions.sessions.map(summaryOf),
            cfc: {
              observedLabel: { confidentiality: [...confidentiality] },
            },
          }
          : above(
            "which sessions there are is above your ceiling",
            confidentiality,
          );
      }
      case "locate": {
        if (named === undefined || input.session === undefined) {
          return refuse("locate names an open session");
        }
        // The main agent learns nothing of a session it may not observe, not
        // even how the host would answer, and what it learns of one it may
        // carries the session's label.
        const withheld = (confidentiality: readonly CfcConfClause[]) =>
          above(
            "your ceiling does not admit what the session shows",
            confidentiality,
          );
        const shows = sessions.confidentialityOf(named, undefined);
        if (!fits(shows)) {
          return withheld(shows);
        }
        const failedOn = (
          status: string,
          page: BrowserHostPage | undefined,
        ): BrowserSessionsToolOutput => {
          const confidentiality = sessions.confidentialityOf(
            sessions.session(named.name) ?? named,
            page,
          );
          return fits(confidentiality)
            ? {
              ...failed(status),
              cfc: {
                observedLabel: browsingInertLabel(confidentiality),
              },
            }
            : withheld(confidentiality);
        };
        let waitedOn: readonly CfcConfClause[] = [];
        // A redirect may move a session on its own, so the host is asked
        // each time, after the load state the agent waits for, if any.
        if (input.loadState !== undefined) {
          const loadState = BROWSER_HOST_LOAD_STATES.find((known) =>
            known === input.loadState
          );
          if (loadState === undefined) {
            return refuse(
              `loadState must be one of: ${
                BROWSER_HOST_LOAD_STATES.join(", ")
              }`,
            );
          }
          const waited = await sessions.perform(
            input.session,
            { action: "wait", loadState },
            context.signal,
          );
          if (waited.status !== "ok") {
            return failedOn(waited.status, waited.page);
          }
          waitedOn = sessions.confidentialityOf(named, waited.page);
        }
        const located = await sessions.perform(
          input.session,
          { action: "get", kind: "url" },
          context.signal,
        );
        if (located.status !== "ok") {
          return failedOn(located.status, located.page);
        }
        const confidentiality = [
          ...sessions.confidentialityOf(named, located.page),
          ...waitedOn,
        ];
        if (!fits(confidentiality)) {
          return withheld(confidentiality);
        }
        return {
          outputId,
          status: "ok",
          away: located.page.away === true,
          site: located.page.site ?? null,
          ...(located.urlRef !== undefined
            ? {
              urlRef: sessions.mintUrlRef(
                named,
                located.page,
                located.urlRef,
                confidentiality,
              ),
            }
            : {}),
          cfc: { observedLabel: { confidentiality } },
        };
      }
      case "close": {
        if (named === undefined || input.session === undefined) {
          return refuse("close names an open session");
        }
        const outcome = await performSessionClose({
          sessions,
          pcConfidentiality: context.toolInputCfcLabel?.confidentiality ?? [],
          ...(context.signal !== undefined ? { signal: context.signal } : {}),
        }, input.session);
        if (outcome.outcome !== "performed") {
          return browsingRefusalOutput(sessions, outputId, outcome);
        }
        return fits(outcome.confidentiality)
          ? {
            outputId,
            status: "ok",
            cfc: {
              observedLabel: browsingInertLabel(outcome.confidentiality),
            },
          }
          : above(
            "the session closed, but your ceiling does not admit its label",
            outcome.confidentiality,
          );
      }
      case "sign-in":
      case "hand-off": {
        const { session, purpose } = input;
        if (
          session === undefined || typeof purpose !== "string" ||
          purpose.trim() === ""
        ) {
          return refuse(`${action} requires a session and a purpose`);
        }
        const from = BROWSER_HOST_SIGN_IN_SOURCES.find((known) =>
          known === input.from
        );
        const reason = HAND_OFF_REASONS.find((known) => known === input.reason);
        const perform = from !== undefined
          ? (deps: BlindActionDeps) =>
            performSignIn(deps, { session, from, purpose })
          : reason !== undefined
          ? (deps: BlindActionDeps) =>
            performHandOff(deps, { session, reason, purpose })
          : undefined;
        if (perform === undefined) {
          return refuse(
            action === "sign-in"
              ? "sign-in requires from, weaver-profile or owner"
              : `hand-off requires a reason: ${HAND_OFF_REASONS.join(", ")}`,
          );
        }
        const deps = browsingActionDeps(context, access, true);
        if (deps.error !== undefined) {
          return refuse(deps.error, "not_allowed");
        }
        const outcome = await perform(deps.deps);
        if (outcome.outcome !== "performed") {
          return browsingRefusalOutput(sessions, outputId, outcome);
        }
        const { handoff, confidentiality } = outcome;
        const ended = handoff !== undefined ? { handoff } : {};
        return fits(confidentiality)
          ? {
            outputId,
            status: "ok",
            ...(action === "sign-in" ? { signIn: ended } : { handOff: ended }),
            cfc: { observedLabel: browsingInertLabel(confidentiality) },
          }
          : above(
            `the ${action} ran, but your ceiling does not admit what decided it`,
            confidentiality,
          );
      }
    }
  },
};

/** Helper for {@link browserSessionsTool}, which summarizes a session. */
const summaryOf = (record: BrowsingSessionRecord): BrowserSessionSummary => ({
  name: record.name,
  kind: record.kind,
  site: record.site,
});
