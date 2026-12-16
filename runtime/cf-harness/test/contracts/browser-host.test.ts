import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";
import {
  BROWSER_HOST_SITE_OF_MAX_HOSTS,
  type BrowserHostPage,
  browserHostPageFitsSession,
  browserHostQueueOf,
  type BrowserHostRequest,
  browserHostRequestProblem,
  isBrowserHostResult,
  isBrowserHostScope,
  isBrowserHostSessionName,
  isBrowserHostSite,
  scopedBrowserHost,
} from "../../src/contracts/browser-host.ts";
import { FakeBrowserHost } from "../browsing/fake-browser-host.ts";

const SITE = "https://shop.example";

/** A page as a named session reports it. */
const PAGE = {
  url: "https://www.shop.example/cart",
  title: "Cart",
  site: SITE,
  sites: ["https://cdn.example", SITE],
};

/** A page as a locked-down session that is away reports it. */
const AWAY: BrowserHostPage = {
  url: "",
  title: "",
  site: "https://login.example",
  sites: ["https://login.example"],
  away: true,
  tls: false,
};

/** A page as a locked-down session that is not away reports it. */
const LOCKED = { ...PAGE, tls: true };

const ELEMENT = {
  role: "button",
  tag: "button",
  name: "Place order",
  isSubmit: true,
  formHas: { password: false, oneTimeCode: false, card: true },
};

const RELOAD: BrowserHostRequest = {
  session: "s1",
  operation: { action: "reload" },
};

const GET_URL: BrowserHostRequest = {
  session: "s1",
  operation: { action: "get", kind: "url" },
};

describe("browser-host", () => {
  describe("isBrowserHostSessionName", () => {
    it("returns true for 1 to 64 ASCII letters, digits, hyphens, and underscores", () => {
      for (const name of ["a", "Z", "research-1_b", "x".repeat(64)]) {
        expect(isBrowserHostSessionName(name)).toBe(true);
      }
    });

    it("returns false for anything else", () => {
      const names = ["", "x".repeat(65), "a b", "a.b", "a\n", "é", 7, null];
      for (const name of names) {
        expect(isBrowserHostSessionName(name)).toBe(false);
      }
    });
  });

  describe("isBrowserHostScope", () => {
    it("returns true for reading- and then 1 to 56 ASCII letters, digits, hyphens, and underscores", () => {
      for (
        const scope of [
          "reading-a",
          "reading-0_b-C",
          `reading-${"x".repeat(56)}`,
        ]
      ) {
        expect(isBrowserHostScope(scope)).toBe(true);
      }
    });

    it("returns false for a scope the command host could name, and anything else", () => {
      const scopes = [
        "reading-",
        `reading-${"x".repeat(57)}`,
        "reading-a b",
        "reading-a:b",
        "scope-1",
        "want-1",
        "Reading-a",
        7,
        undefined,
      ];
      for (const scope of scopes) {
        expect(isBrowserHostScope(scope)).toBe(false);
      }
    });
  });

  describe("scopedBrowserHost()", () => {
    it("sends every request the scoped host is given in its scope, whose sessions the job's own scope does not list", async () => {
      const host = new FakeBrowserHost();
      const scoped = scopedBrowserHost(host, "reading-1");

      const opened = await scoped.perform({
        scope: "reading-other",
        session: "s1",
        operation: { action: "session-open", kind: "locked-down", url: SITE },
      });
      const listed = await scoped.perform({
        operation: { action: "session-list" },
      });
      const unscoped = await host.perform({
        operation: { action: "session-list" },
      });

      expect(opened.status).toBe("ok");
      expect(host.requests.map((request) => request.scope)).toEqual([
        "reading-1",
        "reading-1",
        undefined,
      ]);
      expect(listed).toMatchObject({ sessions: [{ name: "s1" }] });
      expect(unscoped).toEqual({ status: "ok", sessions: [] });
    });

    it("throws for a scope the harness does not mint", () => {
      const host = { perform: () => Promise.reject(new Error("not sent")) };
      expect(() => scopedBrowserHost(host, "scope-1")).toThrow(
        "not a browsing scope the harness mints: scope-1",
      );
    });
  });

  describe("browserHostQueueOf()", () => {
    it("returns a session's queue, apart in each minted scope, and none for a request about the scope", () => {
      expect(browserHostQueueOf(RELOAD)).toBe("s1");
      expect(browserHostQueueOf({ operation: { action: "reload" } })).toBe("");
      expect(browserHostQueueOf({ ...RELOAD, scope: "reading-1" })).toBe(
        "reading-1:s1",
      );
      expect(
        browserHostQueueOf({
          scope: "reading-1",
          operation: { action: "reload" },
        }),
      ).toBe("reading-1:");
      expect(
        browserHostQueueOf({
          scope: "reading-1",
          operation: { action: "session-list" },
        }),
      ).toBeUndefined();
    });
  });

  describe("browserHostPageFitsSession", () => {
    const lockedDown = { kind: "locked-down", site: SITE } as const;
    const readOnly = { kind: "read-only", site: SITE } as const;

    it("returns true for a locked-down page with tls, away exactly when off its site, and a read-only page with neither", () => {
      expect(browserHostPageFitsSession(LOCKED, lockedDown)).toBe(true);
      expect(browserHostPageFitsSession(AWAY, lockedDown)).toBe(true);
      expect(browserHostPageFitsSession(PAGE, readOnly)).toBe(true);
    });

    it("returns false for a locked-down page without tls, off its site but not away, or away on its site, and a read-only page with tls or away", () => {
      const offSite = { ...LOCKED, site: "https://cdn.example" };
      const awayOnSite = { ...AWAY, site: SITE, sites: [SITE] };

      expect(browserHostPageFitsSession(PAGE, lockedDown)).toBe(false);
      expect(browserHostPageFitsSession(offSite, lockedDown)).toBe(false);
      expect(browserHostPageFitsSession(awayOnSite, lockedDown)).toBe(false);
      expect(browserHostPageFitsSession(LOCKED, readOnly)).toBe(false);
      expect(browserHostPageFitsSession({ ...AWAY, tls: undefined }, readOnly))
        .toBe(false);
    });
  });

  describe("isBrowserHostSite", () => {
    it("returns true for a scheme and a lowercase domain of two or more labels", () => {
      const sites = [
        SITE,
        "http://a.b",
        "https://example.co.uk",
        "https://xn--bcher-kva.example",
        "https://my_bucket.s3.amazonaws.com",
        "https://example.1-2",
        "https://example.0xyz",
        "https://127.0.0.1.example",
      ];
      for (const site of sites) {
        expect(isBrowserHostSite(site)).toBe(true);
      }
    });

    it("returns true for the site of every host the browser host gives one", async () => {
      // The vectors the Weaver's own site computation is tested on. Their
      // third column is a host's registrable domain, or `-` for none.
      const vectors = await Deno.readTextFile(
        new URL("../fixtures/site-vectors.txt", import.meta.url),
      );
      const domains = vectors.split("\n")
        .filter((row) => row !== "" && !row.startsWith("#"))
        .map((row) => row.split(" ")[2])
        .filter((domain) => domain !== "-");

      expect(domains).toContain("ex_ample.com");
      for (const domain of domains) {
        expect([domain, isBrowserHostSite(`https://${domain}`)])
          .toEqual([domain, true]);
      }
    });

    it("returns false for an address, a port, a trailing dot, one label, an IP literal, a label edged with a hyphen or an underscore, uppercase, or another scheme", () => {
      const sites = [
        "https://shop.example/",
        "https://shop.example/cart?id=1",
        "https://shop.example:443",
        "https://shop.example.",
        "https://localhost",
        "https://127.0.0.1",
        "https://-shop.example",
        "https://shop-.example",
        "https://_shop.example",
        "https://shop_.example",
        "https://shop.123",
        "https://127.1",
        "https://127.0.0.0x1",
        "https://shop.0x",
        "https://Shop.example",
        "ftp://shop.example",
        "shop.example",
        7,
      ];
      for (const site of sites) {
        expect(isBrowserHostSite(site)).toBe(false);
      }
    });
  });

  describe("browserHostRequestProblem", () => {
    it("returns undefined for a well-formed request", () => {
      const requests: BrowserHostRequest[] = [
        { operation: { action: "reload" } },
        RELOAD,
        {
          session: "s2",
          operation: { action: "session-open", kind: "read-only", url: SITE },
        },
        { operation: { action: "session-list" } },
        {
          operation: {
            action: "site-of",
            hosts: Array(BROWSER_HOST_SITE_OF_MAX_HOSTS).fill("shop.example"),
          },
        },
        { ...RELOAD, scope: "reading-1" },
        {
          scope: "reading-1",
          session: "s2",
          operation: { action: "session-open", kind: "locked-down", url: SITE },
        },
        { scope: "reading-1", operation: { action: "session-list" } },
      ];
      for (const request of requests) {
        expect(browserHostRequestProblem(request)).toBeUndefined();
      }
    });

    it("returns the problem with a site-of that names a session or asks about too many hosts", () => {
      expect(
        browserHostRequestProblem({
          session: "s1",
          operation: { action: "site-of", hosts: ["shop.example"] },
        }),
      ).toBe("`site-of` is sent with no session");
      expect(
        browserHostRequestProblem({
          operation: {
            action: "site-of",
            hosts: Array(BROWSER_HOST_SITE_OF_MAX_HOSTS + 1).fill("a.example"),
          },
        }),
      ).toBe("`site-of` asks about at most 1000 hosts");
    });

    it("returns the problem with a malformed name, a session-open or session-close naming no session, and a session-list naming one", () => {
      expect(
        browserHostRequestProblem({
          session: "a b",
          operation: { action: "reload" },
        }),
      ).toBe(
        "a session name is 1 to 64 ASCII letters, digits, hyphens, and underscores",
      );
      expect(
        browserHostRequestProblem({
          operation: { action: "session-open", kind: "locked-down", url: SITE },
        }),
      ).toBe("`session-open` names a session");
      expect(
        browserHostRequestProblem({ operation: { action: "session-close" } }),
      ).toBe("`session-close` names a session");
      expect(
        browserHostRequestProblem({
          session: "s1",
          operation: { action: "session-list" },
        }),
      ).toBe("`session-list` is sent with no session");
    });

    it("returns the problem with a scope the harness does not mint, and a read-only session opened in a minted scope", () => {
      expect(browserHostRequestProblem({ ...RELOAD, scope: "scope-1" })).toBe(
        "a scope is `reading-` and 1 to 56 ASCII letters, digits, hyphens, and underscores",
      );
      expect(
        browserHostRequestProblem({
          scope: "reading-1",
          session: "s2",
          operation: { action: "session-open", kind: "read-only", url: SITE },
        }),
      ).toBe("a minted scope holds only locked-down sessions");
    });
  });

  describe("isBrowserHostResult", () => {
    it("returns true for a result or refusal that reports the owner's state, or does not, and false for any other report", () => {
      const request: BrowserHostRequest = {
        session: "site-1",
        operation: { action: "snapshot", interactive: true },
      };
      const account = { input: false, signOn: true, sites: [SITE] };
      const results = [
        { status: "ok", page: { ...PAGE, tls: true } },
        { status: "failed", message: "no" },
      ];
      for (const result of results) {
        for (const reported of [account, undefined]) {
          expect(isBrowserHostResult({ ...result, account: reported }, request))
            .toBe(true);
        }
        for (
          const reported of [
            true,
            { ...account, input: 1 },
            { ...account, signOn: undefined },
            { ...account, sites: [SITE, SITE] },
          ]
        ) {
          expect(isBrowserHostResult({ ...result, account: reported }, request))
            .toBe(false);
        }
      }
    });

    describe("pages", () => {
      it("returns true for an unnamed session's page with sites or without them", () => {
        const unnamed: BrowserHostRequest = { operation: { action: "reload" } };
        const old = { url: "https://shop.example/", title: "Shop" };

        expect(isBrowserHostResult({ status: "ok", page: old }, unnamed))
          .toBe(true);
        expect(isBrowserHostResult({ status: "ok", page: PAGE }, unnamed))
          .toBe(true);
      });

      it("returns false for an unnamed session's page with only one of site and sites, or away", () => {
        const unnamed: BrowserHostRequest = { operation: { action: "reload" } };
        const pages = [
          { url: "https://shop.example/", title: "Shop", site: SITE },
          { url: "https://shop.example/", title: "Shop", sites: [SITE] },
          { ...AWAY },
        ];
        for (const page of pages) {
          expect(isBrowserHostResult({ status: "ok", page }, unnamed))
            .toBe(false);
        }
      });

      it('returns true for a named session\'s page whose site, or "null" for none, is among its sites', () => {
        const pages = [
          PAGE,
          { ...PAGE, site: null, sites: ["null"] },
          { ...PAGE, site: null, sites: ["https://ads.example", "null"] },
          { ...PAGE, sites: [...PAGE.sites, "null"] },
        ];
        for (const page of pages) {
          expect(isBrowserHostResult({ status: "ok", page }, RELOAD))
            .toBe(true);
        }
      });

      it("returns false for a named session's page without sites, with its site missing from them, or with sites out of order, repeated, or malformed", () => {
        const { site: _site, sites: _sites, ...bare } = PAGE;
        const pages = [
          bare,
          { ...PAGE, sites: ["https://cdn.example"] },
          { ...PAGE, site: null, sites: [] },
          { ...PAGE, site: null },
          { ...PAGE, sites: [SITE, "https://cdn.example"] },
          { ...PAGE, sites: ["https://cdn.example", SITE, SITE] },
          { ...PAGE, sites: ["https://cdn.example/", SITE] },
          { ...PAGE, sites: ["null", ...PAGE.sites] },
          { ...PAGE, sites: [...PAGE.sites, "none"] },
          { ...PAGE, sites: [...PAGE.sites, null] },
          { ...PAGE, site: "https://shop.example/cart" },
          { ...PAGE, sites: SITE },
        ];
        for (const page of pages) {
          expect(isBrowserHostResult({ status: "ok", page }, RELOAD))
            .toBe(false);
        }
      });

      it("returns true for a named session's page with tls either way", () => {
        for (const tls of [true, false]) {
          expect(
            isBrowserHostResult(
              { status: "ok", page: { ...PAGE, tls } },
              RELOAD,
            ),
          ).toBe(true);
        }
      });

      it("returns true for a page that names its document, or does not", () => {
        for (const page of [PAGE, { ...PAGE, document: "doc-1" }]) {
          expect(isBrowserHostResult({ status: "ok", page }, RELOAD))
            .toBe(true);
        }
      });

      it("returns false for a document that is empty or not a string", () => {
        for (const document of ["", 7, null]) {
          expect(
            isBrowserHostResult(
              { status: "ok", page: { ...PAGE, document } },
              RELOAD,
            ),
          ).toBe(false);
        }
      });

      it("returns false for tls that is not a boolean, tls on the unnamed session's page, or an away page without tls false", () => {
        const unnamed: BrowserHostRequest = { operation: { action: "reload" } };
        const old = { url: "https://shop.example/", title: "Shop" };
        const urlRef = { kind: "url-ref", ref: "u1" };
        const { tls: _tls, ...untold } = AWAY;

        expect(
          isBrowserHostResult(
            { status: "ok", page: { ...PAGE, tls: "yes" } },
            RELOAD,
          ),
        ).toBe(false);
        expect(isBrowserHostResult({ status: "ok", page: LOCKED }, unnamed))
          .toBe(false);
        expect(
          isBrowserHostResult(
            { status: "ok", page: { ...old, tls: true } },
            unnamed,
          ),
        ).toBe(false);
        for (const page of [untold, { ...AWAY, tls: true }]) {
          expect(isBrowserHostResult({ status: "ok", page, urlRef }, GET_URL))
            .toBe(false);
        }
      });

      it("returns true for an away page with no address and no title, on a refusal or with a URL reference", () => {
        const urlRef = { kind: "url-ref", ref: "u1" };

        expect(
          isBrowserHostResult(
            { status: "off-site", message: "away", page: AWAY },
            RELOAD,
          ),
        ).toBe(true);
        expect(
          isBrowserHostResult({ status: "ok", page: AWAY, urlRef }, GET_URL),
        )
          .toBe(true);
      });

      it("returns false for an away page that carries an address, a title, text, or pixels", () => {
        const urlRef = { kind: "url-ref", ref: "u1" };
        const image = { mediaType: "image/png", base64: "iVBORw0KGgo=" };
        const results = [
          {
            status: "ok",
            page: { ...AWAY, url: "https://login.example/" },
            urlRef,
          },
          { status: "ok", page: { ...AWAY, title: "Sign in" }, urlRef },
          { status: "ok", page: { ...AWAY, away: false } },
          { status: "ok", page: AWAY, urlRef, text: "https://login.example/" },
          { status: "ok", page: AWAY, urlRef, image },
        ];
        for (const result of results) {
          expect(isBrowserHostResult(result, GET_URL)).toBe(false);
        }
      });

      it("returns true for a named session's get url with the address as a token, and as text unless away", () => {
        const urlRef = { kind: "url-ref", ref: "u1" };

        expect(
          isBrowserHostResult(
            { status: "ok", page: PAGE, text: PAGE.url, urlRef },
            GET_URL,
          ),
        ).toBe(true);
        expect(
          isBrowserHostResult({ status: "ok", page: AWAY, urlRef }, GET_URL),
        )
          .toBe(true);
      });

      it("returns false for a named session's get url without a token, or without the text while not away", () => {
        const urlRef = { kind: "url-ref", ref: "u1" };
        const results = [
          { status: "ok", page: AWAY },
          { status: "ok", page: PAGE, text: PAGE.url },
          { status: "ok", page: AWAY, urlRef: { kind: "url", ref: "u1" } },
          { status: "ok", page: PAGE, urlRef },
        ];
        for (const result of results) {
          expect(isBrowserHostResult(result, GET_URL)).toBe(false);
        }
      });

      it("returns false for a URL reference on any other result, the unnamed session's get url included", () => {
        const urlRef = { kind: "url-ref", ref: "u1" };
        const unnamed: BrowserHostRequest = {
          operation: { action: "get", kind: "url" },
        };
        const old = { url: "https://shop.example/", title: "Shop" };

        expect(
          isBrowserHostResult({ status: "ok", page: AWAY, urlRef }, RELOAD),
        )
          .toBe(false);
        expect(
          isBrowserHostResult(
            { status: "ok", page: old, text: old.url, urlRef },
            unnamed,
          ),
        ).toBe(false);
        expect(
          isBrowserHostResult(
            { status: "ok", page: old, text: old.url },
            unnamed,
          ),
        ).toBe(true);
      });
    });

    describe("page results", () => {
      it("returns true for text, pixels, and how a hand-off ended", () => {
        const image = { mediaType: "image/png", base64: "iVBORw0KGgo=" };

        expect(
          isBrowserHostResult(
            { status: "ok", page: PAGE, text: "- heading", image },
            RELOAD,
          ),
        ).toBe(true);
        expect(
          isBrowserHostResult(
            { status: "ok", page: PAGE, handoff: "declined" },
            RELOAD,
          ),
        ).toBe(true);
      });

      it("returns true for a hand-off in a session that says how the person ended it, and false for one that does not", () => {
        const request = {
          session: "shop",
          operation: { action: "handoff", reason: "choice" },
        } as const;

        expect(
          isBrowserHostResult(
            { status: "ok", page: LOCKED, handoff: "declined" },
            request,
          ),
        ).toBe(true);
        expect(isBrowserHostResult({ status: "ok", page: LOCKED }, request))
          .toBe(false);
      });

      it("returns false without a page, for a page missing its title, or for text, pixels, or a hand-off of the wrong type", () => {
        const { title: _title, ...untitled } = PAGE;
        const results = [
          { status: "ok" },
          { status: "ok", page: untitled },
          { status: "ok", page: PAGE, text: 7 },
          {
            status: "ok",
            page: PAGE,
            image: { mediaType: "image/png", base64: 7 },
          },
          {
            status: "ok",
            page: PAGE,
            image: { mediaType: "image/gif", base64: "R0lGOD" },
          },
          { status: "ok", page: PAGE, handoff: "maybe" },
        ];
        for (const result of results) {
          expect(isBrowserHostResult(result, RELOAD)).toBe(false);
        }
      });
    });

    describe("refusals", () => {
      it("returns false for a refusal whose page is not one the session reports", () => {
        const old = { url: "https://shop.example/", title: "Shop" };
        const refusal = { status: "failed", message: "m", page: old };

        expect(isBrowserHostResult(refusal, RELOAD)).toBe(false);
        expect(
          isBrowserHostResult(refusal, { operation: { action: "reload" } }),
        ).toBe(true);
        expect(
          isBrowserHostResult(
            { status: "failed", message: "m", page: { ...PAGE, title: 7 } },
            RELOAD,
          ),
        ).toBe(false);
      });

      it("returns false for a refusal with a message that is not text, a URL reference, or text beside an away page", () => {
        const urlRef = { kind: "url-ref", ref: "u1" };
        const results = [
          { status: "failed", message: 7 },
          { status: "off-site", message: "m", page: AWAY, urlRef },
          { status: "off-site", message: "m", page: AWAY, text: "the page" },
        ];
        for (const result of results) {
          expect(isBrowserHostResult(result, GET_URL)).toBe(false);
        }
      });

      it("returns true for off-site and wrong-kind, and false for a status it does not know", () => {
        expect(
          isBrowserHostResult({ status: "off-site", message: "m" }, RELOAD),
        )
          .toBe(true);
        expect(
          isBrowserHostResult({ status: "wrong-kind", message: "m" }, RELOAD),
        ).toBe(true);
        expect(
          isBrowserHostResult({ status: "elsewhere", message: "m" }, RELOAD),
        )
          .toBe(false);
      });
    });

    describe("session-open", () => {
      const open = (
        kind: "read-only" | "locked-down",
      ): BrowserHostRequest => ({
        session: "s2",
        operation: { action: "session-open", kind, url: SITE },
      });

      it("returns true when the session reported is of the kind asked for, bound to a site when locked down", () => {
        expect(
          isBrowserHostResult(
            {
              status: "ok",
              page: LOCKED,
              session: { kind: "locked-down", site: SITE },
            },
            open("locked-down"),
          ),
        ).toBe(true);
        expect(
          isBrowserHostResult(
            {
              status: "ok",
              page: { ...PAGE, site: null, sites: ["null"] },
              session: { kind: "read-only", site: null },
            },
            open("read-only"),
          ),
        ).toBe(true);
      });

      it("returns true for a read-only session on an http site", () => {
        const site = "http://shop.example";

        expect(
          isBrowserHostResult({
            status: "ok",
            page: { ...PAGE, site, sites: [site] },
            session: { kind: "read-only", site },
          }, open("read-only")),
        ).toBe(true);
      });

      it("returns false without the session, for another kind, or for a locked-down session bound to no https site", () => {
        const results = [
          { status: "ok", page: PAGE },
          {
            status: "ok",
            page: PAGE,
            session: { kind: "read-only", site: SITE },
          },
          {
            status: "ok",
            page: LOCKED,
            session: { kind: "locked-down", site: null },
          },
          {
            status: "ok",
            page: LOCKED,
            session: { kind: "locked-down", site: "x" },
          },
          { status: "ok", session: { kind: "locked-down", site: SITE } },
          {
            status: "ok",
            page: {
              ...LOCKED,
              site: "http://shop.example",
              sites: ["http://shop.example"],
            },
            session: { kind: "locked-down", site: "http://shop.example" },
          },
          {
            status: "ok",
            page: LOCKED,
            session: { kind: "locked-down", site: "https://cdn.example" },
          },
        ];
        for (const result of results) {
          expect(isBrowserHostResult(result, open("locked-down"))).toBe(false);
        }
      });

      it("returns false for a locked-down session away on its own site, or not away on another", () => {
        const results = [
          {
            status: "ok",
            page: { ...AWAY, site: SITE, sites: [SITE] },
            session: { kind: "locked-down", site: SITE },
          },
          {
            status: "ok",
            page: { ...LOCKED, site: "https://cdn.example" },
            session: { kind: "locked-down", site: SITE },
          },
        ];
        for (const result of results) {
          expect(isBrowserHostResult(result, open("locked-down"))).toBe(false);
        }
      });

      it("returns false for a locked-down session's page without tls, or a read-only session's page with it", () => {
        expect(
          isBrowserHostResult(
            {
              status: "ok",
              page: PAGE,
              session: { kind: "locked-down", site: SITE },
            },
            open("locked-down"),
          ),
        ).toBe(false);
        expect(
          isBrowserHostResult(
            {
              status: "ok",
              page: LOCKED,
              session: { kind: "read-only", site: SITE },
            },
            open("read-only"),
          ),
        ).toBe(false);
      });

      it("returns false for a read-only session reported away", () => {
        expect(
          isBrowserHostResult(
            {
              status: "ok",
              page: AWAY,
              session: { kind: "read-only", site: SITE },
            },
            open("read-only"),
          ),
        ).toBe(false);
      });

      it("returns true for a locked-down session bound to another site than the page it went straight on to", () => {
        expect(
          isBrowserHostResult(
            {
              status: "ok",
              page: AWAY,
              session: { kind: "locked-down", site: SITE },
            },
            open("locked-down"),
          ),
        ).toBe(true);
      });
    });

    describe("session-close", () => {
      const close: BrowserHostRequest = {
        session: "s2",
        operation: { action: "session-close" },
      };

      it("returns true for an ok with no page, ignoring fields it does not know", () => {
        expect(isBrowserHostResult({ status: "ok" }, close)).toBe(true);
        expect(isBrowserHostResult({ status: "ok", closed: 1 }, close))
          .toBe(true);
      });

      it("returns false for an ok carrying a page that is not one", () => {
        expect(isBrowserHostResult({ status: "ok", page: { url: 7 } }, close))
          .toBe(false);
      });
    });

    describe("site-of", () => {
      const siteOf: BrowserHostRequest = {
        operation: {
          action: "site-of",
          hosts: ["www.shop.example", "bücher.example", "localhost"],
        },
      };

      it("returns true for an https site or null for each host, in the same number", () => {
        const sites = [SITE, "https://xn--bcher-kva.example", null];

        expect(isBrowserHostResult({ status: "ok", sites }, siteOf)).toBe(true);
        expect(
          isBrowserHostResult(
            { status: "ok", sites: [] },
            { operation: { action: "site-of", hosts: [] } },
          ),
        ).toBe(true);
      });

      it("returns false without the list, for one of another length, or for an entry that is not an https site or null", () => {
        const lists = [
          undefined,
          [SITE, null],
          [SITE, null, null, null],
          [SITE, "http://xn--bcher-kva.example", null],
          [SITE, "https://xn--bcher-kva.example/", null],
          [SITE, "https://xn--bcher-kva.example", "null"],
        ];
        for (const sites of lists) {
          expect(isBrowserHostResult({ status: "ok", sites }, siteOf))
            .toBe(false);
        }
      });
    });

    describe("session-list", () => {
      const list: BrowserHostRequest = {
        operation: { action: "session-list" },
      };

      it("returns true for a refusal, which carries no list", () => {
        expect(isBrowserHostResult({ status: "failed", message: "m" }, list))
          .toBe(true);
      });

      it("returns true for a list of the open sessions", () => {
        const sessions = [
          { name: "bank", kind: "locked-down", site: SITE, away: true },
          { name: "r1", kind: "read-only", site: null, away: false },
          {
            name: "r2",
            kind: "read-only",
            site: "http://shop.example",
            away: false,
          },
        ];

        expect(isBrowserHostResult({ status: "ok", sessions }, list)).toBe(
          true,
        );
        expect(isBrowserHostResult({ status: "ok", sessions: [] }, list))
          .toBe(true);
      });

      it("returns false without the list, or for an entry with a malformed name, an away read-only session, or a locked-down one bound to no https site", () => {
        const entry = {
          name: "bank",
          kind: "locked-down",
          site: SITE,
          away: false,
        };
        const lists = [
          undefined,
          entry,
          [{ ...entry, name: "a b" }],
          [{ ...entry, kind: "read-only", away: true }],
          [{ ...entry, site: null }],
          [{ ...entry, site: "http://shop.example" }],
          [{ ...entry, away: "no" }],
          [{ ...entry, kind: "signed-in" }],
        ];
        for (const sessions of lists) {
          expect(isBrowserHostResult({ status: "ok", sessions }, list))
            .toBe(false);
        }
      });
    });

    describe("sign-in", () => {
      const signIn = (
        from: "weaver-profile" | "owner",
      ): BrowserHostRequest => ({
        session: "bank",
        operation: { action: "sign-in", from },
      });

      it("returns true for the count of cookies copied, with how the owner ended it when they were asked", () => {
        expect(
          isBrowserHostResult(
            { status: "ok", page: PAGE, signIn: { copied: 3 } },
            signIn("weaver-profile"),
          ),
        ).toBe(true);
        expect(
          isBrowserHostResult(
            {
              status: "ok",
              page: PAGE,
              signIn: { copied: 0 },
              handoff: "declined",
            },
            signIn("owner"),
          ),
        ).toBe(true);
      });

      it("returns false without a count, for a count that is not one, or with a hand-off exactly when the owner was not asked", () => {
        const results: [unknown, "weaver-profile" | "owner"][] = [
          [{ status: "ok", page: PAGE }, "weaver-profile"],
          [
            { status: "ok", page: PAGE, signIn: { copied: -1 } },
            "weaver-profile",
          ],
          [
            { status: "ok", page: PAGE, signIn: { copied: 1.5 } },
            "weaver-profile",
          ],
          [
            { status: "ok", page: PAGE, signIn: { copied: "3" } },
            "weaver-profile",
          ],
          [
            {
              status: "ok",
              page: PAGE,
              signIn: { copied: 3 },
              handoff: "done",
            },
            "weaver-profile",
          ],
          [{ status: "ok", page: PAGE, signIn: { copied: 3 } }, "owner"],
        ];
        for (const [result, from] of results) {
          expect(isBrowserHostResult(result, signIn(from))).toBe(false);
        }
      });
    });

    describe("evaluate", () => {
      const evaluate: BrowserHostRequest = {
        session: "r1",
        operation: { action: "evaluate", script: "document.title" },
      };

      it("returns true only with the completion value's text", () => {
        expect(
          isBrowserHostResult(
            { status: "ok", page: PAGE, text: '"Cart"' },
            evaluate,
          ),
        ).toBe(true);
        expect(isBrowserHostResult({ status: "ok", page: PAGE }, evaluate))
          .toBe(false);
      });

      it("returns true for a script that failed only with the page its message came from, and for another refusal or operation without one", () => {
        const failed = { status: "failed", message: "Error: from the page" };

        expect(isBrowserHostResult({ ...failed, page: PAGE }, evaluate))
          .toBe(true);
        expect(isBrowserHostResult(failed, evaluate)).toBe(false);
        expect(isBrowserHostResult({ ...failed, status: "invalid" }, evaluate))
          .toBe(true);
        expect(isBrowserHostResult(failed, RELOAD)).toBe(true);
      });
    });

    describe("describe", () => {
      const describeRef: BrowserHostRequest = {
        session: "bank",
        operation: { action: "describe", ref: "@e4" },
      };

      it("returns true for the element's facts, with or without its input type and autocomplete", () => {
        const elements = [
          ELEMENT,
          { ...ELEMENT, inputType: "submit", autocomplete: "off" },
        ];
        for (const element of elements) {
          expect(
            isBrowserHostResult(
              { status: "ok", page: PAGE, element },
              describeRef,
            ),
          ).toBe(true);
        }
      });

      it("returns false without the element, or for one missing a fact or with a fact of the wrong type", () => {
        const { name: _name, ...nameless } = ELEMENT;
        const elements = [
          undefined,
          nameless,
          { ...ELEMENT, isSubmit: "yes" },
          { ...ELEMENT, inputType: 7 },
          { ...ELEMENT, autocomplete: false },
          { ...ELEMENT, formHas: { password: false, oneTimeCode: false } },
          { ...ELEMENT, formHas: null },
        ];
        for (const element of elements) {
          expect(
            isBrowserHostResult(
              { status: "ok", page: PAGE, element },
              describeRef,
            ),
          ).toBe(false);
        }
      });
    });
  });
});
