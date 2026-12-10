import { isLoopbackHostname } from "@commonfabric/platform/loopback";

export { isLoopbackHostname } from "@commonfabric/platform/loopback";

/** Options for deriving a route from a scheme-less fabric authority. */
export interface FabricSpaceHostOptions {
  /** Whether derived loopback routes use HTTP. */
  useLoopbackHttp?: boolean;
}

/** A space host value that does not describe an HTTP or HTTPS origin. */
export class SpaceHostValidationError extends TypeError {
  override name = "SpaceHostValidationError";
}

/**
 * Why a space host registration was refused.
 *
 * - `known-different-host`: a seed or an accepted hint already routes the
 *   space to another host, which a registration confirms and never replaces.
 * - `default-route-in-use`: the space opened through the default host and a
 *   stateful operation was issued there, so this session keeps that route.
 *   Opening alone does not cause it. The refusal says nothing against the
 *   offered host.
 * - `no-remote-resolution`: storage resolves no per-space host, so a hint can
 *   take no effect.
 * - `foreign-host-unresolved`: the runtime opens Memory on a memory URL, the
 *   hint names another deployment's origin, and the runtime has not yet read
 *   where that origin serves Memory. The synchronous registration cannot
 *   wait for the read; `Runtime.resolveSpaceHost` does, and registers the
 *   hint once it is done.
 * - `foreign-host-unread`: the hint names another deployment's origin, and
 *   where that origin serves Memory could not be learned: its meta document
 *   could not be read, a redirect left its deployment, or it publishes a
 *   memory URL that is not an HTTP or HTTPS origin, or one that is plain
 *   HTTP on another machine while the origin itself is reached under TLS or
 *   on this machine ({@link readPublishedMemoryUrl}). The space is left on no
 *   route, since the runtime's own memory URL is no place for another
 *   deployment's space. The runtime does not ask again; a runtime created
 *   later can.
 * - `foreign-host-limit`: the hint names another deployment's origin, and
 *   the runtime has already resolved as many origins as it keeps
 *   (`FOREIGN_HOST_LIMIT`).
 * - `unspecified`: storage gave a verdict without a reason.
 */
export type SpaceHostRefusalReason =
  | "known-different-host"
  | "default-route-in-use"
  | "no-remote-resolution"
  | "foreign-host-unresolved"
  | "foreign-host-unread"
  | "foreign-host-limit"
  | "unspecified";

/**
 * The outcome of a space host registration. Acceptance covers a hint that took
 * effect and one that confirms the route already in effect.
 */
export type SpaceHostRegistration =
  | {
    /**
     * The hint is in effect.
     */
    accepted: true;
  }
  | {
    /**
     * The hint was refused.
     */
    accepted: false;

    /**
     * The rule that refused it.
     */
    reason: "known-different-host";

    /**
     * The normalized origin the space is routed to.
     */
    existingHost: string;
  }
  | {
    /**
     * The hint was refused.
     */
    accepted: false;

    /**
     * The rule that refused it.
     */
    reason: Exclude<SpaceHostRefusalReason, "known-different-host">;
  };

/**
 * Where a serving runtime reads a space its owner records as held by their
 * own toolshed (`executor/space-holders.ts`): the holder's origin, or why the
 * space is not read at all.
 */
export type SpaceHolder =
  | {
    readonly address: URL;
    /**
     * The identity the toolshed at `address` must answer as: the audience
     * its session open names, which a serving runtime signs for no other.
     */
    readonly audience: string;
  }
  | { readonly refused: string };

/** The spaces an owner's record names, each with where it is read. */
export type SpaceHolders = ReadonlyMap<string, SpaceHolder>;

/** The refusals {@link normalizeSpaceHost} reports, worded for what it checks. */
interface OriginRuleMessages {
  invalid: string;
  protocol: string;
  credentials: string;
  path: string;
  query: string;
  fragment: string;
  origin: string;
}

const SPACE_HOST_MESSAGES: OriginRuleMessages = {
  invalid: "Invalid space host URL",
  protocol: "Unsupported space host protocol",
  credentials: "Space host must not include credentials",
  path: "Space host must not include a path",
  query: "Space host must not include a query",
  fragment: "Space host must not include a fragment",
  origin: "Space host must contain only an origin",
};

const MEMORY_URL_MESSAGES: OriginRuleMessages = {
  invalid: "Invalid memory URL",
  protocol: "Unsupported memory URL protocol",
  credentials: "Memory URL must not include credentials",
  path: "Memory URL must not include a path",
  query: "Memory URL must not include a query",
  fragment: "Memory URL must not include a fragment",
  origin: "Memory URL must contain only an origin",
};

/**
 * The refusals for an origin a configuration names, worded after `subject`
 * (`"memory URL"` gives this module's own memory URL table).
 */
const originRuleMessages = (subject: string): OriginRuleMessages => {
  const capitalized = subject.charAt(0).toUpperCase() + subject.slice(1);
  return {
    invalid: `Invalid ${subject}`,
    protocol: `Unsupported ${subject} protocol`,
    credentials: `${capitalized} must not include credentials`,
    path: `${capitalized} must not include a path`,
    query: `${capitalized} must not include a query`,
    fragment: `${capitalized} must not include a fragment`,
    origin: `${capitalized} must contain only an origin`,
  };
};

/**
 * Reads any other HTTP or HTTPS origin a configuration names, such as an
 * environment variable, under the rule a space host and a memory URL are held
 * to, with refusals worded after `subject`. A value that is not a string or
 * not a bare origin is returned as the reason it was refused rather than
 * thrown, for the caller to report its own way.
 */
export const readHttpOrigin = (
  value: unknown,
  subject: string,
): { origin: URL } | { refused: string } => {
  if (typeof value !== "string") return { refused: "expected a string" };
  const checked = checkOrigin(value, originRuleMessages(subject));
  return typeof checked === "string"
    ? { refused: checked }
    : { origin: checked };
};

/** Parses `host` as an HTTP or HTTPS origin, refusing with `messages`. */
const parseOrigin = (
  host: string | URL,
  messages: OriginRuleMessages,
): URL => {
  const checked = checkOrigin(host, messages);
  if (typeof checked === "string") {
    throw new SpaceHostValidationError(checked);
  }
  return checked;
};

/**
 * Helper for {@link parseOrigin} and {@link readHttpOrigin}, which returns
 * `host` as an HTTP or HTTPS origin, or the one of `messages` that says why it
 * is not one.
 */
const checkOrigin = (
  host: string | URL,
  messages: OriginRuleMessages,
): URL | string => {
  const source = typeof host === "string" ? host.trim() : host.href;
  let parsed: URL;
  try {
    parsed = new URL(source);
  } catch {
    return messages.invalid;
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    return messages.protocol;
  }
  if (parsed.username !== "" || parsed.password !== "") {
    return messages.credentials;
  }
  if (parsed.pathname !== "/") return messages.path;
  if (parsed.search !== "") return messages.query;
  if (parsed.hash !== "") return messages.fragment;
  if (!/^https?:\/\/[^/?#\\@\s]+\/?$/i.test(source)) {
    return messages.origin;
  }
  return parsed;
};

/**
 * Parses a shared per-space host route. Storage and compute requests use the
 * same route, so the value contains only an HTTP or HTTPS origin.
 */
export const normalizeSpaceHost = (host: string | URL): URL =>
  parseOrigin(host, SPACE_HOST_MESSAGES);

/**
 * Whether `host` is `apiUrl`'s own origin. This is the one rule by which a
 * memory URL, an attach's memory URL and a host hint name the API host: they
 * compare origins, so a path on `apiUrl` does not make its own host another
 * one. Only an HTTP or HTTPS `host` names one: a `blob:` URL reports the
 * origin of the URL it wraps, and an opaque origin reports none.
 */
export const namesApiOrigin = (host: URL, apiUrl: URL): boolean =>
  (host.protocol === "http:" || host.protocol === "https:") &&
  host.origin === apiUrl.origin;

/**
 * Parses a memory URL: the host a deployment has its clients open Memory on
 * when that is not its API host, such as a memory router. It is held to the
 * rule a space host is, an HTTP or HTTPS origin, since storage opens it the
 * same way. An absent or empty value names none, and so does one naming
 * `apiUrl`'s own origin ({@link namesApiOrigin}): each leaves Memory on the
 * API host, and each returns `undefined`.
 *
 * The comparison with `apiUrl` comes before the origin rule. A client with
 * no memory URL opens storage on `apiUrl` itself, which may carry a path, and
 * hands that host on as its memory host; it names the API host, and is none.
 *
 * @throws SpaceHostValidationError When the value names another host and is
 * not an HTTP or HTTPS origin, with a message that calls it a memory URL.
 */
export const parseMemoryUrl = (
  memoryUrl: string | URL | undefined,
  apiUrl?: string | URL,
): URL | undefined => {
  if (memoryUrl === undefined || memoryUrl === "") return undefined;
  if (apiUrl !== undefined) {
    const candidate = tryParseUrl(memoryUrl);
    if (candidate !== undefined && namesApiOrigin(candidate, new URL(apiUrl))) {
      return undefined;
    }
  }
  return parseOrigin(memoryUrl, MEMORY_URL_MESSAGES);
};

/** `value` as a URL, or `undefined` where it does not parse as one. */
const tryParseUrl = (value: string | URL): URL | undefined => {
  if (typeof value !== "string") return value;
  try {
    return new URL(value.trim());
  } catch {
    return undefined;
  }
};

/**
 * {@link parseMemoryUrl} for a value that came from outside the program, such
 * as an environment variable or an embedder's message: a value that is not a
 * string, or not an HTTP or HTTPS origin, is returned as the reason it was
 * refused rather than thrown, for the caller to report its own way. A value
 * a deployment published, in its meta document or the page it served, is
 * read by {@link readPublishedMemoryUrl}.
 */
export const readMemoryUrl = (
  value: unknown,
  apiUrl?: string | URL,
): { memoryUrl: URL | undefined } | { refused: string } => {
  if (value === undefined || value === null) return { memoryUrl: undefined };
  if (typeof value !== "string") return { refused: "expected a string" };
  try {
    return { memoryUrl: parseMemoryUrl(value, apiUrl) };
  } catch (error) {
    if (!(error instanceof SpaceHostValidationError)) throw error;
    return { refused: error.message };
  }
};

/**
 * Whether what a client sends `url` is protected on its way: it goes under
 * TLS, or it never leaves this machine.
 */
export const protectedOnItsWay = (url: URL): boolean =>
  url.protocol === "https:" || isLoopbackHostname(url.hostname);

/**
 * {@link readMemoryUrl} for a memory URL a deployment published, in the meta
 * document or the page that `apiUrl` served. Besides being an HTTP or HTTPS
 * origin, it is no less protected on its way than `apiUrl` is: a deployment
 * reached under TLS, or on this machine, that names plain HTTP on another
 * machine is refused, since a space's reads and writes would cross the
 * network in the clear at the word of a document that came protected. Where
 * `apiUrl` is itself plain HTTP on another machine, Memory was on that host
 * before a deployment could name another, and any origin it names is read.
 *
 * A value refused for that is marked `unprotected`, apart from one refused
 * for its form: a caller that falls back to `apiUrl` on a malformed value
 * may still want to stop on this one.
 *
 * A memory URL the embedder or the operator configures (an option, an
 * environment variable) is theirs to choose, and is read by
 * {@link readMemoryUrl}.
 */
export const readPublishedMemoryUrl = (
  value: unknown,
  apiUrl: URL,
):
  | { memoryUrl: URL | undefined }
  | { refused: string; unprotected?: true } => {
  const read = readMemoryUrl(value, apiUrl);
  if ("refused" in read) return read;
  const { memoryUrl } = read;
  if (
    memoryUrl === undefined || !protectedOnItsWay(apiUrl) ||
    protectedOnItsWay(memoryUrl)
  ) return read;
  return {
    refused: `${memoryUrl.origin} is plain HTTP on another machine, while ` +
      `${apiUrl.origin}, which names it, is reached ` +
      (apiUrl.protocol === "https:" ? "under TLS" : "on this machine"),
    unprotected: true,
  };
};

/** Derives the shared host route represented by a `cf://` authority. */
export const spaceHostFromFabricAuthority = (
  authority: string,
  options: FabricSpaceHostOptions = {},
): URL => {
  const route = normalizeSpaceHost(`https://${authority}`);
  if (options.useLoopbackHttp && isLoopbackHostname(route.hostname)) {
    return normalizeSpaceHost(`http://${authority}`);
  }
  return route;
};

/** Returns whether a scheme-less `cf://` authority names a host route. */
export const fabricAuthorityMatchesSpaceHost = (
  authority: string,
  host: string | URL,
): boolean => {
  const route = normalizeSpaceHost(host);
  const candidate = normalizeSpaceHost(`${route.protocol}//${authority}`);
  return candidate.origin === route.origin;
};
