/**
 * The main agent's management of its browsing sessions: it opens, lists,
 * closes, and signs in sessions, and learns of each it opened and did not
 * close its name, kind, and site, which come from the addresses it wrote. It
 * never hands a session's page to the person. Whether a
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
  type BrowserHostPage,
  type BrowserHostSessionKind,
} from "../contracts/browser-host.ts";
import {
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
    signIn?: { handoff?: "done" | "declined" };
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
] as const;

/** The fields each action reads, beyond the action. */
const ACTION_FIELDS: Record<typeof ACTIONS[number], readonly string[]> = {
  open: ["kind", "url", "urlRef", "purpose"],
  list: [],
  locate: ["session", "loadState"],
  close: ["session"],
  "sign-in": ["session", "from", "purpose"],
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
      description: "For locate, close, and sign-in: the session's name.",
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
    purpose: {
      type: "string",
      description:
        "For sign-in, and for opening a locked-down session: what it is for, which the consent and checker agents judge.",
    },
  },
  required: ["action"],
  additionalProperties: false,
};

// SPEC-PENDING https://github.com/commonfabric/specs/pull/113
export const browserSessionsTool: HarnessToolDefinition<
  BrowserSessionsToolInput,
  BrowserSessionsToolOutput
> = {
  descriptor: {
    toolId: "browser_sessions",
    title: "Browser Sessions",
    description:
      "Manage this run's browser sessions, which you never see: open one (read-only, which keeps nothing and may visit any site, or locked-down, bound to one https site and able to hold the person's sign-in), list them, locate one (where its page is, and whether it is away from its site), close one, or sign a locked-down one in. Opening a locked-down session and signing one in are checked by agents before they happen, and sessions open and close only while you hold nothing of the person's accounts and nothing released to a site. Hand a session to an agent with ask_agent.",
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
        // That it opened, a fixed fact, tells of its first load, and its site
        // is labeled by how it was chosen.
        const { confidentiality: opened = [] } = browsingInertLabel(
          sessions.confidentialityOf(outcome.session, undefined),
        );
        const confidentiality = [
          ...outcome.siteLabel,
          ...opened,
        ];
        return fits(confidentiality)
          ? {
            outputId,
            status: "ok",
            session: summaryOf(outcome.session),
            cfc: { observedLabel: { confidentiality } },
          }
          : above(
            "the session opened, but your ceiling does not admit what its first load showed",
            confidentiality,
          );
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
      case "sign-in": {
        const { session, purpose } = input;
        if (
          session === undefined || typeof purpose !== "string" ||
          purpose.trim() === ""
        ) {
          return refuse("sign-in requires a session and a purpose");
        }
        const from = BROWSER_HOST_SIGN_IN_SOURCES.find((known) =>
          known === input.from
        );
        if (from === undefined) {
          return refuse("sign-in requires from, weaver-profile or owner");
        }
        const deps = browsingActionDeps(context, access, true);
        if (deps.error !== undefined) {
          return refuse(deps.error, "not_allowed");
        }
        const outcome = await performSignIn(deps.deps, {
          session,
          from,
          purpose,
        });
        if (outcome.outcome !== "performed") {
          return browsingRefusalOutput(sessions, outputId, outcome);
        }
        const { handoff, confidentiality } = outcome;
        return fits(confidentiality)
          ? {
            outputId,
            status: "ok",
            signIn: handoff !== undefined ? { handoff } : {},
            cfc: { observedLabel: browsingInertLabel(confidentiality) },
          }
          : above(
            "the sign-in ran, but your ceiling does not admit what decided it",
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
