/**
 * A browser host for tests: it keeps named sessions as the protocol
 * describes them, each in the browsing scope its request named, records every
 * request it is sent, and answers from what a test told it about each
 * session's page and elements. No browser runs.
 */

import {
  type BrowserHostAccount,
  type BrowserHostElement,
  type BrowserHostOperation,
  type BrowserHostPage,
  type BrowserHostRequest,
  type BrowserHostResult,
  type BrowserHostSessionKind,
  type BrowserHostUrlRef,
  type HarnessBrowserHost,
  isBrowserHostResult,
} from "../../src/contracts/browser-host.ts";

/** What the fake knows of one open session. */
interface FakeSession {
  name: string;

  /** The minted scope it was opened in, or `""` for the job's own. */
  scope: string;
  kind: BrowserHostSessionKind;
  site: string | null;
  url: string;
  title: string;
  text: string;

  /** The site a locked-down session's page wandered to, while away. */
  awayOn?: string;

  /** Whether a locked-down session's page loaded over verified TLS. */
  tls: boolean;

  /** What the fake reports of the person's state in the session. */
  account: BrowserHostAccount;
  elements: Map<string, BrowserHostElement>;

  /** The sites of the page's frames beside its own. */
  frames: string[];

  /** How many documents the main frame has committed, this one included. */
  documents: number;
}

/** An element that elevates nothing: a plain link with an ordinary name. */
export const PLAIN_LINK: BrowserHostElement = {
  role: "link",
  tag: "a",
  name: "Next page",
  isSubmit: false,
  formHas: { password: false, oneTimeCode: false, card: false },
};

/**
 * The site of `url` as a test host computes it: the scheme and the last two
 * labels of the host name, which is right for the names tests use.
 */
export const fakeSiteOf = (url: string): string | null => {
  const parsed = URL.parse(url);
  if (parsed === null || !parsed.hostname.includes(".")) {
    return null;
  }
  return `${parsed.protocol}//${
    parsed.hostname.split(".").slice(-2).join(".")
  }`;
};

/** See the module header. */
export class FakeBrowserHost implements HarnessBrowserHost {
  /** The open sessions, by their scope and name. */
  #sessions = new Map<string, FakeSession>();
  #requests: BrowserHostRequest[] = [];
  #urlRefs = new Map<
    string,
    {
      url: string;
      session: string;
      scope: string;
      kind: BrowserHostSessionKind;
    }
  >();
  #refusals = new Map<string, BrowserHostResult>();
  #touched: boolean;
  #reportsDocuments: boolean;
  #handoffEnds: "done" | "declined" = "done";
  #person: { asked: () => void; answered: Promise<void> } | undefined;

  /**
   * Constructs a host in whose locked-down sessions the person has input as
   * soon as they open, so that they hold account data, unless `touched` is
   * false, and which names each page's document unless `documents` is false.
   */
  constructor(options: { touched?: boolean; documents?: boolean } = {}) {
    this.#touched = options.touched ?? true;
    this.#reportsDocuments = options.documents ?? true;
  }

  /** Every request the fake was sent, in order. */
  get requests(): readonly BrowserHostRequest[] {
    return this.#requests;
  }

  /** Every request the fake was sent in the minted scope `scope`, in order. */
  requestsIn(scope: string): BrowserHostRequest[] {
    return this.#requests.filter((request) => request.scope === scope);
  }

  /** The names of the sessions open in the minted scope `scope`. */
  sessionsIn(scope: string): string[] {
    return [...this.#sessions.values()].filter((session) =>
      session.scope === scope
    ).map((session) => session.name);
  }

  /** The operations sent to the session `name`, in order. */
  operationsOn(name: string): BrowserHostOperation[] {
    return this.#requests.filter((request) => request.session === name).map((
      request,
    ) => request.operation);
  }

  /** The actions of the operations sent to `name`, in order. */
  actionsOn(name: string): string[] {
    return this.operationsOn(name).map((operation) => operation.action);
  }

  /** Gives the session `name` an element at `ref`. */
  setElement(name: string, ref: string, element: BrowserHostElement): void {
    this.#session(name).elements.set(ref, element);
  }

  /** Sets the text the session `name`'s page shows. */
  setText(name: string, text: string): void {
    this.#session(name).text = text;
  }

  /**
   * Moves a locked-down session's page to `site`, making it away, or back to
   * its own site when `site` is `undefined`.
   */
  setAway(name: string, site: string | undefined): void {
    const session = this.#session(name);
    if (site === undefined) {
      delete session.awayOn;
    } else {
      session.awayOn = site;
    }
  }

  /** Sets whether a locked-down session's page loaded over verified TLS. */
  setTls(name: string, tls: boolean): void {
    this.#session(name).tls = tls;
  }

  /**
   * Has the person give input in the locked-down session `name` while frames
   * of `sites` are shown.
   */
  touch(name: string, sites: string[] = []): void {
    this.#session(name).account = { input: true, signOn: false, sites };
  }

  /**
   * Has the person answer nothing they are asked until `answer` is called.
   * `asked` settles once they have been asked something.
   */
  keepPersonWaiting(): { asked: Promise<void>; answer: () => void } {
    const asked = Promise.withResolvers<void>();
    const answered = Promise.withResolvers<void>();
    this.#person = { asked: asked.resolve, answered: answered.promise };
    return { asked: asked.promise, answer: answered.resolve };
  }

  /**
   * Sets how the person ends each hand-off, and each sign-in they are asked
   * for, from now on.
   */
  setHandoffEnds(ends: "done" | "declined"): void {
    this.#handoffEnds = ends;
  }

  /** Has the device sign in to the locked-down session `name`. */
  signOn(name: string): void {
    this.#session(name).account.signOn = true;
  }

  /**
   * Has the session `name`'s page commit a new document at `url`, as a link
   * or a form of the page's own does.
   */
  commit(name: string, url: string): void {
    const session = this.#session(name);
    session.url = url;
    session.documents += 1;
  }

  /**
   * Has the session `name`'s page change its address to `url` by
   * `history.pushState`, which keeps its document.
   */
  pushState(name: string, url: string): void {
    this.#session(name).url = url;
  }

  /** Sets the sites of the frames on the session `name`'s page but its own. */
  setFrames(name: string, sites: string[]): void {
    this.#session(name).frames = sites;
  }

  /** Answers the next operation named `action` on any session with `result`. */
  refuseNext(action: string, result: BrowserHostResult): void {
    this.#refusals.set(action, result);
  }

  async perform<O extends BrowserHostOperation>(
    request: BrowserHostRequest<O>,
    signal?: AbortSignal,
  ): Promise<BrowserHostResult<O>> {
    this.#requests.push(request);
    const { operation } = request;
    const person = this.#person;
    if (
      person !== undefined &&
      (operation.action === "handoff" ||
        (operation.action === "sign-in" && operation.from === "owner"))
    ) {
      person.asked();
      await new Promise<void>((resolve, reject) => {
        signal?.addEventListener("abort", () => reject(signal.reason));
        person.answered.then(resolve);
      });
    }
    // What the fake answers passes the check a channel applies, so a result
    // a real host could not send fails the test rather than reaching it.
    const result = this.#answer(request);
    const session = request.session === undefined
      ? undefined
      : this.#sessions.get(keyOf(request.scope ?? "", request.session));
    const answer: unknown = session?.kind === "locked-down"
      ? { account: session.account, ...result }
      : result;
    if (!isBrowserHostResult(answer, request)) {
      throw new Error(
        `the fake host built an invalid result: ${JSON.stringify(answer)}`,
      );
    }
    return answer;
  }

  /** Helper for {@link perform}, which answers one request. */
  #answer(request: BrowserHostRequest): BrowserHostResult {
    const { session: name, operation } = request;
    const scope = request.scope ?? "";
    const refusal = this.#refusals.get(operation.action);
    if (refusal !== undefined) {
      this.#refusals.delete(operation.action);
      return refusal;
    }
    if (operation.action === "session-list") {
      return {
        status: "ok",
        sessions: [...this.#sessions.values()].filter((session) =>
          session.scope === scope
        ).map((session) => ({
          name: session.name,
          kind: session.kind,
          site: session.site,
          away: session.awayOn !== undefined,
        })),
      };
    }
    if (operation.action === "site-of") {
      return {
        status: "ok",
        sites: operation.hosts.map((host) => fakeSiteOf(`https://${host}`)),
      };
    }
    if (name === undefined) {
      return { status: "invalid", message: "this fake has no unnamed session" };
    }
    const key = keyOf(scope, name);
    if (operation.action === "session-open") {
      if (this.#sessions.has(key)) {
        return { status: "invalid", message: "that name is open" };
      }
      if (scope !== "" && operation.kind !== "locked-down") {
        return {
          status: "invalid",
          message: "a minted scope holds locked-down sessions",
        };
      }
      let url: string;
      if (typeof operation.url === "string") {
        url = operation.url;
      } else {
        // Only a reference a read-only session minted opens a session.
        const minted = this.#urlRefs.get(operation.url.ref);
        if (minted?.kind !== "read-only" || minted.scope !== scope) {
          return { status: "invalid", message: "no such URL reference here" };
        }
        url = minted.url;
      }
      const site = fakeSiteOf(url);
      if (operation.kind === "locked-down" && !site?.startsWith("https:")) {
        return { status: "invalid", message: "no https site" };
      }
      this.#sessions.set(key, {
        name,
        scope,
        kind: operation.kind,
        site,
        url,
        title: "Opened",
        text: "opened",
        tls: url.startsWith("https:"),
        account: { input: this.#touched, signOn: false, sites: [] },
        frames: [],
        elements: new Map(),
        documents: 1,
      });
      return {
        status: "ok",
        page: this.#page(name),
        session: { kind: operation.kind, site },
      };
    }
    const session = this.#sessions.get(key);
    if (session === undefined) {
      return { status: "session-ended", message: "no such session" };
    }
    if (operation.action === "session-close") {
      this.#sessions.delete(key);
      return { status: "ok" };
    }
    const away = session.awayOn !== undefined;
    if (away) {
      const performsWhileAway = (operation.action === "get" &&
        operation.kind === "url") ||
        (operation.action === "wait" && "loadState" in operation) ||
        (operation.action === "open" && typeof operation.url === "string" &&
          fakeSiteOf(operation.url) === session.site);
      if (!performsWhileAway) {
        return {
          status: "off-site",
          message: "the session is away",
          page: this.#page(name),
        };
      }
      if (operation.action === "get") {
        return {
          status: "ok",
          page: this.#page(name),
          urlRef: this.#mintUrlRef(name, `${session.awayOn}/away`),
        };
      }
      if (operation.action === "wait") {
        return { status: "ok", page: this.#page(name) };
      }
      delete session.awayOn;
    }
    switch (operation.action) {
      case "open": {
        let url: string;
        if (typeof operation.url === "string") {
          url = operation.url;
        } else if (operation.url.kind === "url-ref") {
          const minted = this.#urlRefs.get(operation.url.ref);
          if (
            minted === undefined || minted.scope !== scope ||
            (minted.kind === "locked-down" && minted.session !== name)
          ) {
            return { status: "invalid", message: "no such URL reference here" };
          }
          url = minted.url;
        } else {
          url = operation.url.text;
        }
        if (
          session.kind === "locked-down" && fakeSiteOf(url) !== session.site
        ) {
          return { status: "off-site", message: "not the bound site" };
        }
        session.url = url;
        session.documents += 1;
        return { status: "ok", page: this.#page(name) };
      }
      case "reload":
        session.documents += 1;
        return { status: "ok", page: this.#page(name), text: session.text };
      case "sign-in":
        return session.kind !== "locked-down"
          ? { status: "wrong-kind", message: "read-only" }
          : {
            status: "ok",
            page: this.#page(name),
            signIn: { copied: 3 },
            ...(operation.from === "owner"
              ? { handoff: this.#handoffEnds }
              : {}),
          };
      case "handoff":
        if (session.kind !== "locked-down") {
          return { status: "wrong-kind", message: "read-only" };
        }
        this.touch(name, session.frames);
        return {
          status: "ok",
          page: this.#page(name),
          handoff: this.#handoffEnds,
        };
      case "evaluate":
        return session.kind !== "read-only"
          ? { status: "wrong-kind", message: "locked-down" }
          : { status: "ok", page: this.#page(name), text: '"evaluated"' };
      case "describe": {
        const element = session.elements.get(operation.ref);
        return element === undefined
          ? { status: "stale-ref", message: "no such element" }
          : { status: "ok", page: this.#page(name), element };
      }
      case "click":
      case "check":
      case "fill":
      case "type":
      case "select":
        if ("ref" in operation && !session.elements.has(operation.ref)) {
          return { status: "stale-ref", message: "no such element" };
        }
        return { status: "ok", page: this.#page(name), text: "done" };
      case "get":
        return operation.kind === "url"
          ? {
            status: "ok",
            page: this.#page(name),
            text: session.url,
            urlRef: this.#mintUrlRef(name, session.url),
          }
          : { status: "ok", page: this.#page(name), text: session.text };
      case "screenshot":
        return {
          status: "ok",
          page: this.#page(name),
          image: { mediaType: "image/png", base64: "iVBORw0KGgoA" },
        };
      default:
        return { status: "ok", page: this.#page(name), text: session.text };
    }
  }

  /** Helper for {@link #answer}, which reports a session's page. */
  #page(name: string): BrowserHostPage {
    const session = this.#session(name);
    const lockedDown = session.kind === "locked-down";
    if (session.awayOn !== undefined) {
      return {
        url: "",
        title: "",
        site: session.awayOn,
        sites: [session.awayOn],
        away: true,
        tls: false,
      };
    }
    const site = fakeSiteOf(session.url);
    return {
      url: session.url,
      title: session.title,
      site,
      sites: [site ?? "null", ...session.frames].sort(),
      ...(lockedDown ? { tls: session.tls } : {}),
      ...(this.#reportsDocuments
        ? { document: `${session.name}-doc-${session.documents}` }
        : {}),
    };
  }

  /** Helper for {@link #answer}, which mints a reference to `url`. */
  #mintUrlRef(name: string, url: string): BrowserHostUrlRef {
    const ref = `url-${this.#urlRefs.size + 1}`;
    const { kind, scope } = this.#session(name);
    this.#urlRefs.set(ref, { url, session: name, scope, kind });
    return { kind: "url-ref", ref };
  }

  /**
   * Helper for the setters, which finds a session a test named, in whichever
   * scope holds it: the harness's session names are unique across scopes.
   */
  #session(name: string): FakeSession {
    const session = [...this.#sessions.values()].find((open) =>
      open.name === name
    );
    if (session === undefined) {
      throw new Error(`the fake host has no session ${name}`);
    }
    return session;
  }
}

/** Helper for {@link FakeBrowserHost}, which keys a session by its scope. */
const keyOf = (scope: string, name: string): string => `${scope}:${name}`;
