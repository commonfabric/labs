/** Validate operations for browser sessions before touching the host. */
import {
  BROWSER_HOST_HANDOFF_REASONS,
  BROWSER_HOST_LOAD_STATES,
  BROWSER_HOST_SCROLL_DIRECTIONS,
  type BrowserHostHandoffReason,
  type BrowserHostLoadState,
  type BrowserHostScrollDirection,
} from "../contracts/browser-host.ts";

const MAX_WAIT_MS = 30_000;
export const BROWSER_TOOL_ACTIONS = [
  "open",
  "back",
  "forward",
  "reload",
  "scroll",
  "snapshot",
  "get",
  "console",
  "errors",
  "screenshot",
  "wait",
  "click",
  "check",
  "fill",
  "type",
  "select",
  "press",
  "handoff",
] as const;

export type BrowserToolAction = typeof BROWSER_TOOL_ACTIONS[number];
export interface BrowserToolInput {
  action?: string;
  url?: string;
  interactive?: boolean;
  kind?: string;
  target?: string;
  ref?: string;
  value?: string;
  valueHandle?: string;
  urlHandle?: string;
  key?: string;
  x?: number;
  y?: number;
  direction?: string;
  reason?: string;
  ms?: number;
  loadState?: string;
  urlPattern?: string;
  timeoutMs?: number;
}
/**
 * The fields each action reads. A set field outside its action's row is
 * refused rather than ignored, so a call that mixes vocabularies fails
 * loudly instead of doing something adjacent to what was asked.
 */
const ACTION_FIELDS: Record<BrowserToolAction, readonly string[]> = {
  open: ["url", "urlHandle"],
  back: [],
  forward: [],
  reload: [],
  scroll: ["direction", "ref"],
  snapshot: ["interactive"],
  get: ["kind", "target"],
  console: [],
  errors: [],
  screenshot: [],
  wait: ["ms", "ref", "loadState", "urlPattern"],
  click: ["ref", "x", "y"],
  check: ["ref"],
  fill: ["ref", "value", "valueHandle"],
  type: ["ref", "value", "valueHandle"],
  select: ["ref", "value", "valueHandle"],
  press: ["key"],
  handoff: ["reason"],
};

const INPUT_FIELDS = [
  "url",
  "interactive",
  "kind",
  "target",
  "ref",
  "value",
  "valueHandle",
  "urlHandle",
  "key",
  "x",
  "y",
  "direction",
  "reason",
  "ms",
  "loadState",
  "urlPattern",
] as const;

/** The fields that carry a handle rather than the value it stands for. */
const HANDLE_FIELDS = ["valueHandle", "urlHandle"] as const;

/**
 * A string a call gives the page: as the call wrote it, or as a handle to it,
 * which a backend resolves at the moment of use.
 */
export type BrowserCallText = { text: string } | { handle: string };

/**
 * A `browser` call with every field it carries established: the action, and
 * each field that action reads, of the type the action needs and, where the
 * tool fixes a vocabulary for the field, a word of it. What a backend can
 * carry out of the call, a key it can press among them, is the backend's to
 * decide.
 */
export type BrowserCall =
  | { action: "open"; url: BrowserCallText }
  | {
    action: "back" | "forward" | "reload" | "console" | "errors" | "screenshot";
  }
  | { action: "scroll"; direction: BrowserHostScrollDirection; ref?: string }
  | { action: "snapshot"; interactive: boolean }
  | { action: "get"; kind: "title" | "url" }
  | { action: "get"; kind: "text"; target: string }
  | { action: "wait"; ms: number }
  | { action: "wait"; ref: string }
  | { action: "wait"; loadState: BrowserHostLoadState }
  | { action: "wait"; urlPattern: string }
  | { action: "click"; ref: string }
  | { action: "click"; x: number; y: number }
  | { action: "check"; ref: string }
  | { action: "press"; key: string }
  | { action: "fill" | "type" | "select"; ref: string; value: BrowserCallText }
  | { action: "handoff"; reason: BrowserHostHandoffReason };

/** A parsed {@link BrowserCall}, or why the input describes none. */
export type BrowserCallParse =
  | { call: BrowserCall; error?: undefined }
  | { call?: undefined; error: string };

/** The member of `values` that `value` is, or `undefined` when it is none. */
const memberOf = <T extends string>(
  values: readonly T[],
  value: unknown,
): T | undefined => values.find((member) => member === value);

const isRef = (ref: unknown): ref is string =>
  typeof ref === "string" && ref.startsWith("@");

const refError = (action: BrowserToolAction): string =>
  `${action} requires a ref starting with @, taken from a snapshot`;

const isPoint = (value: unknown): value is number =>
  typeof value === "number" && Number.isFinite(value) && value >= 0;

/**
 * Returns the string a call gives the page: `handle`, trimmed, when the call
 * binds one, or else `text`, when it is a string, or else `undefined`. A call
 * that sets both is refused before this is asked.
 */
const textOf = (
  text: unknown,
  handle: string | undefined,
): BrowserCallText | undefined =>
  handle !== undefined
    ? { handle: handle.trim() }
    : typeof text === "string"
    ? { text }
    : undefined;

/**
 * Reads `input`, the arguments the model wrote, into the call they describe,
 * or explains why they describe none. Every field the input carries is
 * established as one its action reads, stated once, and of the type and,
 * where there is one, the vocabulary that action needs. A value-bearing field and its handle sibling
 * are alternatives rather than a pair: set together, one would have to win
 * silently, so the call is refused the same way a field outside its action's
 * row is.
 *
 * A call is parsed before anything is read on its strength, so a call that
 * cannot execute never resolves a handle.
 */
export const parseBrowserCall = (input: BrowserToolInput): BrowserCallParse => {
  const action = memberOf(BROWSER_TOOL_ACTIONS, input.action);
  if (action === undefined) {
    return {
      error: `action must be one of: ${BROWSER_TOOL_ACTIONS.join(", ")}`,
    };
  }
  const allowedFields = ACTION_FIELDS[action];
  for (const field of INPUT_FIELDS) {
    if (input[field] !== undefined && !allowedFields.includes(field)) {
      return { error: `${field} does not apply to the ${action} action` };
    }
  }
  if (input.value !== undefined && input.valueHandle !== undefined) {
    return {
      error:
        "value and valueHandle cannot both be set: give the value itself or a handle to it",
    };
  }
  if (input.url !== undefined && input.urlHandle !== undefined) {
    return {
      error:
        "url and urlHandle cannot both be set: give the URL itself or a handle to it",
    };
  }
  // A tool call's arguments are whatever the model wrote; nothing between the
  // model and here checks them against the input schema. A handle field is
  // established as a non-empty string before anything acts on it, so a `null`
  // or a number is a refusal the run recovers from rather than a type error
  // raised deep in resolution.
  for (const field of HANDLE_FIELDS) {
    const handle = input[field];
    if (
      handle !== undefined &&
      (typeof handle !== "string" || handle.trim() === "")
    ) {
      return { error: `${field} must be a handle token naming a value` };
    }
  }
  const done = (call: BrowserCall): BrowserCallParse => ({ call });
  switch (action) {
    case "open": {
      const url = textOf(input.url, input.urlHandle);
      if (url === undefined || ("text" in url && url.text === "")) {
        return { error: "open requires a url" };
      }
      return "text" in url && !isHttpUrl(url.text)
        ? { error: "open only allows http(s) URLs" }
        : done({ action, url });
    }
    case "back":
    case "forward":
    case "reload":
    case "console":
    case "errors":
    case "screenshot":
      return done({ action });
    case "scroll": {
      const direction = memberOf(
        BROWSER_HOST_SCROLL_DIRECTIONS,
        input.direction,
      );
      if (direction === undefined) {
        return {
          error: `scroll requires a direction: ${
            BROWSER_HOST_SCROLL_DIRECTIONS.join(", ")
          }`,
        };
      }
      if (input.ref === undefined) {
        return done({ action, direction });
      }
      return isRef(input.ref)
        ? done({ action, direction, ref: input.ref })
        : { error: refError(action) };
    }
    case "snapshot":
      return input.interactive === undefined ||
          typeof input.interactive === "boolean"
        ? done({ action, interactive: input.interactive === true })
        : { error: "snapshot interactive must be true or false" };
    case "get": {
      if (input.kind === "title" || input.kind === "url") {
        return input.target === undefined
          ? done({ action, kind: input.kind })
          : { error: `get ${input.kind} does not take a target` };
      }
      if (input.kind === "text") {
        return typeof input.target === "string" && input.target !== ""
          ? done({ action, kind: "text", target: input.target })
          : {
            error:
              "get text requires a target: a CSS selector such as body, or an @ref from a snapshot",
          };
      }
      return { error: "get requires kind title, url, or text" };
    }
    case "wait": {
      const forms = [input.ms, input.ref, input.loadState, input.urlPattern]
        .filter((form) => form !== undefined);
      if (forms.length !== 1) {
        return {
          error:
            "wait requires exactly one of ms, ref, loadState, or urlPattern",
        };
      }
      if (input.ms !== undefined) {
        return Number.isInteger(input.ms) && input.ms >= 0 &&
            input.ms <= MAX_WAIT_MS
          ? done({ action, ms: input.ms })
          : {
            error: `wait ms must be an integer between 0 and ${MAX_WAIT_MS}`,
          };
      }
      if (input.ref !== undefined) {
        return isRef(input.ref)
          ? done({ action, ref: input.ref })
          : { error: refError(action) };
      }
      if (input.loadState !== undefined) {
        const loadState = memberOf(BROWSER_HOST_LOAD_STATES, input.loadState);
        return loadState !== undefined ? done({ action, loadState }) : {
          error:
            "wait loadState must be domcontentloaded, load, or networkidle",
        };
      }
      const urlPattern = input.urlPattern;
      return typeof urlPattern === "string" && urlPattern !== "" &&
          !/^file:/i.test(urlPattern)
        ? done({ action, urlPattern })
        : { error: "wait urlPattern requires a non-file pattern" };
    }
    case "click": {
      if (input.x === undefined && input.y === undefined) {
        return isRef(input.ref)
          ? done({ action, ref: input.ref })
          : { error: refError(action) };
      }
      if (input.ref !== undefined) {
        return { error: "click takes a ref or a point (x and y), never both" };
      }
      return isPoint(input.x) && isPoint(input.y)
        ? done({ action, x: input.x, y: input.y })
        : {
          error:
            "click at a point requires both x and y, each a non-negative number of screenshot pixels",
        };
    }
    case "check":
      return isRef(input.ref)
        ? done({ action, ref: input.ref })
        : { error: refError(action) };
    case "press":
      return typeof input.key === "string" && input.key !== ""
        ? done({ action, key: input.key })
        : { error: "press requires a key" };
    case "fill":
    case "type":
    case "select": {
      if (!isRef(input.ref)) {
        return { error: refError(action) };
      }
      const value = textOf(input.value, input.valueHandle);
      return value === undefined
        ? { error: `${action} requires a value or a valueHandle` }
        : done({ action, ref: input.ref, value });
    }
    case "handoff": {
      const reason = memberOf(BROWSER_HOST_HANDOFF_REASONS, input.reason);
      return reason !== undefined ? done({ action, reason }) : {
        error: `handoff requires a reason: ${
          BROWSER_HOST_HANDOFF_REASONS.join(", ")
        }`,
      };
    }
  }
};
export const httpOriginOf = (url: string): string | undefined => {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return undefined;
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    return undefined;
  }
  return parsed.origin;
};
export const isHttpUrl = (url: string): boolean =>
  /^https?:\/\/[^\s\p{Cc}]*$/iu.test(url) && httpOriginOf(url) !== undefined;
