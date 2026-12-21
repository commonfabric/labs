/**
 * The browsing subagents' path to a browser host: turning a validated call
 * into one operation on one named session, and the host's result into a
 * tool's output and the label that output carries.
 *
 * Which session a call may address, and which operations its role may
 * perform there, is decided by the tool that calls in. What this side decides
 * is what an operation may carry and where it may go: no operation names this
 * device, its network, or an IP literal, and every result is labeled by the
 * session it came from, so a page that may show the person's account is read
 * under a label that says so.
 */

import { decodeBase64, encodeBase64 } from "@std/encoding/base64";

import type { JSONSchema } from "@commonfabric/api";
import { describeFailure } from "@commonfabric/js-values/describe-failure";

import type { BrowsingAnswerSlot } from "../browsing/access.ts";
import type {
  BrowsingSessionRecord,
  BrowsingSessions,
} from "../browsing/sessions.ts";
import type { BrowsingCeiling } from "../cfc-browsing.ts";
import {
  BROWSER_HOST_KEYS,
  type BrowserHostPage,
  type BrowserHostPageOperation,
  type BrowserHostRefusal,
} from "../contracts/browser-host.ts";
import type { CfcConfClause, IFCLabel } from "../labels.ts";
import type { BrowserCall } from "./browser.ts";
import { isHttpUrl } from "./browser.ts";
import type { HarnessToolContext } from "./types.ts";

const MAX_HOST_OUTPUT_CHARS = 20_000;

/** The longest page title a model is shown; a title is the page's words. */
const MAX_TITLE_CHARS = 200;

/** Why a browsing tool declined or failed a call. */
export const BROWSING_TOOL_ERROR_CODES = [
  "invalid_input",
  "not_allowed",
  "host_unavailable",
  "command_failed",
  "stale_ref",
  "owner_only_field",
  "session_ended",
  "off_site",
  "wrong_kind",
  "above_ceiling",
] as const;

/** One of {@link BROWSING_TOOL_ERROR_CODES}. */
export type BrowsingToolErrorCode = typeof BROWSING_TOOL_ERROR_CODES[number];

/** A page as a browsing tool reports it. */
export interface BrowsingToolPage {
  /** The address, for a read-only session; a locked-down one gives a URL reference. */
  url?: string;
  title: string;
  site: string | null;
  sites: string[];
  away?: true;
}

/** What a browsing tool returns for a call the host performed. */
export interface BrowsingToolSuccessOutput {
  outputId: string;
  status: "ok";

  /** What the operation observed, truncated to a bounded length. */
  output: string;

  /** The page the operation was observed on. */
  page?: BrowsingToolPage;

  /** For `get url`: the committed address, as a URL reference token. */
  urlRef?: string;

  /** A screenshot, attached to the model's next turn. */
  imageAttachment?: { mediaType: "image/png"; base64: string };

  /**
   * The label of what the output shows, which the prompt loop records as an
   * observation of the run's model context and keeps from the model.
   */
  cfc?: { observedLabel: IFCLabel };
}

/** What a browsing tool returns for a call it declined, or the host did. */
export interface BrowsingToolErrorOutput {
  outputId: string;
  status: "error";
  code: BrowsingToolErrorCode;
  message: string;

  /** The label of what the refusal tells, when it tells anything of a page. */
  cfc?: { observedLabel: IFCLabel };
}

/** What a browsing tool returns. */
export type BrowsingToolOutput =
  | BrowsingToolSuccessOutput
  | BrowsingToolErrorOutput;

/** The output schema every browsing tool shares. */
export const BROWSING_TOOL_OUTPUT_SCHEMA: JSONSchema = {
  type: "object",
  properties: {
    outputId: { type: "string" },
    status: { enum: ["ok", "error"] },
    output: { type: "string" },
    code: { enum: [...BROWSING_TOOL_ERROR_CODES] },
    message: { type: "string" },
    page: { type: "object" },
    urlRef: { type: "string" },
    imageAttachment: { type: "object" },
    cfc: { type: "object" },
  },
  required: ["outputId", "status"],
  additionalProperties: false,
};

/**
 * The error code each host refusal is reported under, and what it says when
 * the host's own words are not passed on.
 */
const REFUSALS: Record<
  BrowserHostRefusal,
  { code: BrowsingToolErrorCode; message: string }
> = {
  "stale-ref": {
    code: "stale_ref",
    message: "the ref is of a document since replaced: take a new snapshot",
  },
  "owner-only-field": {
    code: "owner_only_field",
    message: "only the person may enter a value there",
  },
  "session-ended": {
    code: "session_ended",
    message: "the session is no longer open",
  },
  "off-site": {
    code: "off_site",
    message: "the session's site does not allow the operation",
  },
  "wrong-kind": {
    code: "wrong_kind",
    message: "the session's kind does not allow the operation",
  },
  "invalid": {
    code: "invalid_input",
    message: "the browser host does not perform the operation",
  },
  "failed": {
    code: "command_failed",
    message: "the operation did not complete",
  },
};

/** The name suffixes that resolve on this device or its network. */
const LOCAL_NAME_SUFFIXES = [
  ".localhost",
  ".local",
  ".internal",
  ".home.arpa",
  ".ts.net",
];

/**
 * Whether `host`, with or without a port, names this device, its network, or
 * an address written as an IP literal, or is no host at all. It is judged as a
 * URL parser reads it, so an address in any form the parser accepts, such as
 * `0x7f.1`, `2130706433`, or `%31%32%37.0.0.1`, is the address it denotes. A
 * name is judged by its spelling; the host refuses what it resolves to.
 */
const isLocalHost = (host: string): boolean => {
  const name = URL.parse(`http://${host}/`)?.hostname.replace(/\.$/, "");
  return name === undefined || !name.includes(".") || name.startsWith("[") ||
    /^[\d.]+$/.test(name) ||
    LOCAL_NAME_SUFFIXES.some((suffix) => `.${name}`.endsWith(suffix));
};

/**
 * Whether `host`, the host and port a URL pattern names, may stand for this
 * device, its network, or an IP address. A glob may only stand for the labels
 * leading a name, as in `*.shop.example`, which is judged with one label in
 * place of the glob; anywhere else, as in `127.0.0.*`, `*.*`, or a port of
 * `*`, it may stand for a local address.
 */
const mayMatchLocalHost = (host: string): boolean => {
  const name = host.replace(/^\*\./, "x.");
  return /[*?[\]{}\\]/.test(name) || isLocalHost(name);
};

/**
 * The host and port a URL pattern names, as `scheme://host:port/...` does, a
 * glob for its scheme included, or `undefined` for a pattern that names none.
 * A pattern names a host when its first `/` begins a `//`, and everything from
 * there to the next `/` is the authority, since a URL glob may treat `?` as a
 * wildcard.
 */
const patternHost = (pattern: string): string | undefined => {
  const authority = /^[^/]*\/\/([^/]*)/.exec(pattern)?.[1];
  return authority?.slice(authority.lastIndexOf("@") + 1);
};

/**
 * Why `url` may not be opened, or `undefined` when it may: an http(s) address
 * on the open web, and an https one in a locked-down session, which binds
 * only to an https site.
 */
export const browsingDestinationError = (
  url: string,
  kind: "read-only" | "locked-down" = "read-only",
): string | undefined =>
  !isHttpUrl(url)
    ? "open only allows http(s) URLs"
    : kind === "locked-down" && new URL(url).protocol !== "https:"
    ? "a locked-down session opens only https addresses"
    : isLocalHost(new URL(url).hostname)
    ? "open only reaches the open web: not this device, its network, or an IP address"
    : undefined;

/** An operation, or why a call describes none a browsing tool may send. */
export type SessionOperationPlan =
  | { operation: BrowserHostPageOperation; error?: undefined }
  | { operation?: undefined; error: string };

/**
 * The host operation `call` describes, or why a browsing tool may not send
 * it. A value is entered as the text the agent wrote: a browsing subagent
 * holds no handle to enter in its place.
 */
export const planSessionOperation = (
  call: BrowserCall,
): SessionOperationPlan => {
  switch (call.action) {
    case "open": {
      if (!("text" in call.url)) {
        return { error: "open takes a url; this tool takes no handle" };
      }
      const error = browsingDestinationError(call.url.text);
      return error === undefined
        ? { operation: { action: "open", url: call.url.text } }
        : { error };
    }
    case "wait": {
      if ("ms" in call) {
        return {
          error:
            "the browser waits for something to happen rather than for a time: wait for a ref, a loadState, or a urlPattern",
        };
      }
      const named = "urlPattern" in call
        ? patternHost(call.urlPattern)
        : undefined;
      return named !== undefined && mayMatchLocalHost(named)
        ? {
          error:
            "wait urlPattern names the open web only: not this device, its network, or an IP address",
        }
        : { operation: call };
    }
    case "press": {
      const key = BROWSER_HOST_KEYS.find((known) => known === call.key);
      return key !== undefined ? { operation: { action: "press", key } } : {
        error: `press requires one of the keys ${BROWSER_HOST_KEYS.join(", ")}`,
      };
    }
    case "fill":
    case "type":
    case "select": {
      const { action, ref, value } = call;
      return "text" in value
        ? {
          operation: { action, ref, value: { kind: "text", text: value.text } },
        }
        : { error: `${action} takes a value; this tool takes no handle` };
    }
    case "handoff":
      return {
        error:
          "a read-only session is never handed to the person: it holds no sign-in, and must not come to",
      };
    default:
      return { operation: call };
  }
};

/** The operations that give a page nothing. */
const READS: ReadonlySet<BrowserHostPageOperation["action"]> = new Set([
  "snapshot",
  "get",
  "screenshot",
  "describe",
  "wait",
  "console",
  "errors",
]);

/**
 * Performs `operation` on `session` and returns the tool's output: the
 * observation, labeled by the session, or the host's refusal. A session
 * whose content the agent's ceiling does not admit is refused before any
 * operation. A result the ceiling does not admit, a refusal by the host
 * included, is reported only as an operation whose outcome is withheld, with
 * nothing of the page, not even whether the operation succeeded.
 * `options.ceiling` is the calling agent's, and `options.slot`, the answer a
 * subagent owes, records what the result reported, which is what that answer
 * may name.
 *
 * The call waits for the host however long it takes, since a hand-off waits
 * for the person, and ends early only when the run's signal aborts.
 */
export const performOnSession = async (
  context: HarnessToolContext,
  sessions: BrowsingSessions,
  session: BrowsingSessionRecord,
  operation: BrowserHostPageOperation,
  outputId: string,
  options: { slot: BrowsingAnswerSlot; ceiling: BrowsingCeiling },
): Promise<BrowsingToolOutput> => {
  const { slot } = options;
  const fits = (confidentiality: readonly CfcConfClause[]) =>
    sessions.admits(options.ceiling, confidentiality);
  const errorOutput = (
    code: BrowsingToolErrorCode,
    message: string,
    observedLabel?: IFCLabel,
  ): BrowsingToolErrorOutput => ({
    outputId,
    status: "error",
    code,
    message,
    ...(observedLabel !== undefined ? { cfc: { observedLabel } } : {}),
  });
  // An agent that may not observe the session's page learns nothing of it, not
  // even how the host answered, only that an operation it sent reached the
  // session, which may have changed what the page shows. That it may not is
  // a fixed fact, which carries the session's label.
  const withheld = (page: BrowserHostPage | undefined, reached: boolean) =>
    errorOutput(
      "above_ceiling",
      reached
        ? "your ceiling does not admit what the session now shows, so the operation's outcome is withheld"
        : "your ceiling does not admit what the session shows",
      {
        confidentiality: sessions.confidentialityOf(
          sessions.session(session.name) ?? session,
          page,
        ),
      },
    );
  if (!fits(sessions.contentConfidentialityOf(session, undefined))) {
    return withheld(undefined, false);
  }
  if (!READS.has(operation.action)) {
    sessions.noteSent(
      session.name,
      context.toolInputCfcLabel?.confidentiality ?? [],
    );
  }
  let result;
  try {
    result = await sessions.perform(session.name, operation, context.signal);
  } catch (error) {
    context.signal?.throwIfAborted();
    return errorOutput(
      "host_unavailable",
      `the browser host could not be reached: ${describeFailure(error)}`,
    );
  }
  const current = sessions.session(session.name) ?? session;
  if (result.status !== "ok") {
    // The host's words may quote the page, and its address, so they carry the
    // page's label, and come neither from a locked-down session, whose address
    // goes to no agent, nor without a page to label them by.
    const { page } = result;
    const { code, message } = REFUSALS[result.status];
    const confidentiality = sessions.contentConfidentialityOf(current, page);
    return fits(confidentiality)
      ? errorOutput(
        code,
        page === undefined || current.kind === "locked-down"
          ? message
          : truncate(result.message, "message"),
        { confidentiality },
      )
      : withheld(page, true);
  }
  const confidentiality = sessions.contentConfidentialityOf(
    current,
    result.page,
  );
  const observedLabel: IFCLabel = { confidentiality };
  if (!fits(confidentiality)) {
    return withheld(result.page, true);
  }
  slot.notePage(result.page);
  let urlRef: string | undefined;
  if (result.urlRef !== undefined) {
    urlRef = sessions.mintUrlRef(
      session,
      result.page,
      result.urlRef,
      confidentiality,
    );
    slot.noteUrlToken(urlRef);
  }
  let imageAttachment: { mediaType: "image/png"; base64: string } | undefined;
  if (result.image !== undefined) {
    try {
      checkScreenshot(result.image);
      imageAttachment = result.image;
    } catch (error) {
      return errorOutput(
        "command_failed",
        `the screenshot could not be kept: ${describeFailure(error)}`,
        observedLabel,
      );
    }
  }
  // A locked-down session's address goes to no agent, which holds it as a
  // URL reference instead.
  const lockedDown = current.kind === "locked-down";
  const text = "element" in result
    ? JSON.stringify(result.element)
    : lockedDown && urlRef !== undefined
    ? "the address, as the URL reference urlRef"
    : result.text ?? "done";
  const output = truncate(text, "output");
  // What a page's content read showed the agent is what a passage may quote.
  if (
    operation.action === "snapshot" ||
    (operation.action === "get" && operation.kind !== "url")
  ) {
    slot.notePageText(result.page, output, confidentiality, {
      credentialed: lockedDown,
      observedAt: context.now(),
      written: sessions.wroteInto(session.name),
    });
  }
  return {
    outputId,
    status: "ok",
    output,
    page: reportedPage(result.page, lockedDown),
    ...(urlRef !== undefined ? { urlRef } : {}),
    ...(imageAttachment !== undefined ? { imageAttachment } : {}),
    cfc: { observedLabel },
  };
};

/** Helper for {@link performOnSession}, which reports `page`. */
const reportedPage = (
  page: BrowserHostPage,
  lockedDown: boolean,
): BrowsingToolPage => ({
  ...(lockedDown ? {} : { url: page.url }),
  title: truncateTitle(page.title),
  site: page.site ?? null,
  sites: [...(page.sites ?? [])],
  ...(page.away === true ? { away: true } : {}),
});

/** Helper for {@link performOnSession}, which bounds a host's text. */
export const truncate = (text: string, label: string): string => {
  if (text.length <= MAX_HOST_OUTPUT_CHARS) {
    return text;
  }
  const omitted = text.length - MAX_HOST_OUTPUT_CHARS;
  return `${
    text.slice(0, MAX_HOST_OUTPUT_CHARS)
  }\n[cf-harness truncated ${label}: ${omitted} chars omitted]`;
};

/**
 * Helper for {@link reportedPage}: `title`, cut to {@link MAX_TITLE_CHARS}
 * characters as a reader counts them, never inside one: an emoji joined from
 * several, or a letter and its accents, is one.
 */
export const truncateTitle = (title: string): string => {
  const characters = Array.from(
    new Intl.Segmenter().segment(title),
    ({ segment }) => segment,
  );
  return characters.length <= MAX_TITLE_CHARS
    ? title
    : `${characters.slice(0, MAX_TITLE_CHARS).join("")}…`;
};

/** Validate bytes before attaching them to a model view. */
export function checkScreenshot(image: { base64: string }) {
  const { base64 } = image;
  if (base64.length > 2796204) throw new Error("Screenshot exceeds 2 MiB");
  const bytes = decodeBase64(base64);
  if (
    bytes.length > 2097152 || encodeBase64(bytes) !== base64 ||
    ![137, 80, 78, 71, 13, 10, 26, 10].every((byte, i) => bytes[i] === byte)
  ) throw new Error("Expected a PNG screenshot");
}
