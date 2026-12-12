import { expect } from "@std/expect";
import { encodeBase64Url } from "@std/encoding/base64url";
import type { FabricValue } from "@commonfabric/data-model";
import { Identity } from "@commonfabric/identity";
import type { ACL } from "@commonfabric/memory/acl";
import { OAuth2TokenSchema, Runtime } from "@commonfabric/runner";
import { StorageManager } from "@commonfabric/runner/storage/cache.deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { createRouter, createTestApp } from "@/lib/create-app.ts";
import { createProviderRouters } from "@/routes/integrations/provider-routers.ts";
import { startFakeOAuth2Provider } from "@/test/support/fake-oauth2-provider.ts";
import { firstPartyRequest } from "@/test/support/first-party-request.ts";
import {
  createOAuth2Handlers,
  NOT_AUTH_CELL_WRITER_MESSAGE,
} from "./oauth2-common.handlers.ts";
import type { ProviderDescriptor } from "./oauth2-common.types.ts";
import { discoverProviderConfig, getBaseUrl } from "./oauth2-common.utils.ts";
import {
  oauthStateKey,
  openOAuthState,
  sealOAuthState,
} from "./oauth2-state.ts";

const BASE = "/api/integrations/acme-oauth";
const REDIRECT_URI = `http://localhost${BASE}/callback`;

const json = (body: unknown, status = 200) => () =>
  Response.json(body, { status });

const tokenResponse = json({
  access_token: "access-1",
  token_type: "Bearer",
  expires_in: 3600,
  refresh_token: "refresh-1",
  scope: "read write",
});

const userInfoResponse = json({
  email: "ada@example.com",
  name: "Ada",
  picture: "https://example.com/ada.png",
});

// Reads the result object the callback page posts to its opener.
async function callbackResult(response: Response) {
  const match = (await response.text()).match(/result: (\{.*\})\n/);
  if (!match) throw new Error("no callback result in the page");
  return JSON.parse(match[1]);
}

async function sha256Base64Url(text: string): Promise<string> {
  return encodeBase64Url(
    await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)),
  );
}

describe("oauth2-common", () => {
  let signer: Identity;
  let stranger: Identity;
  let operator: Identity;
  let stateKey: CryptoKey;

  /** The ACL of the space the auth cells are in. */
  let acl: ACL;

  /** The grants of every other space, beside its owner, the space's own key. */
  let grantsElsewhere: ACL;

  /** Runs when the route reads the ACL of a space other than the signer's. */
  let onReadingAclElsewhere: () => Promise<void>;

  /** Runs when the route reads the ACL of the signer's space. */
  let onReadingAcl: () => Promise<void>;

  /** The cookie the browser of the test holds, as a `Cookie` header value. */
  let browser: string | undefined;
  let storageManager: ReturnType<typeof StorageManager.emulate>;
  let runtime: Runtime;
  let causeCount = 0;

  beforeEach(async () => {
    signer = await Identity.fromPassphrase("oauth2-common-test");
    stranger = await Identity.fromPassphrase("oauth2-common-stranger");
    operator = await Identity.fromPassphrase("oauth2-common-operator");
    stateKey = await oauthStateKey(signer);
    acl = { [signer.did()]: "OWNER" };
    grantsElsewhere = {};
    onReadingAclElsewhere = () => Promise.resolve();
    onReadingAcl = () => Promise.resolve();
    browser = undefined;
    storageManager = StorageManager.emulate({ as: signer });
    runtime = new Runtime({
      apiUrl: new URL("https://oauth2-common-test.invalid"),
      storageManager,
    });
  });

  afterEach(async () => {
    await runtime.dispose();
    await storageManager.close();
  });

  // Returns a fresh auth cell, read without a schema so the stored value comes
  // back as written, and the link to it the way the browser sends it: a
  // normalized link carrying the cell's schema.
  function newAuthCell() {
    const cell = runtime.getCell<Record<string, unknown>>(
      signer.did(),
      `oauth2-auth-${causeCount++}`,
    );
    const link = cell.getAsNormalizedFullLink();
    return {
      cell,
      bareLink: JSON.stringify(link),
      authCellId: JSON.stringify({ ...link, schema: OAuth2TokenSchema }),
    };
  }

  async function storedValue(cell: ReturnType<typeof newAuthCell>["cell"]) {
    await runtime.storageManager.synced();
    return cell.get();
  }

  async function routerFor(descriptor: Partial<ProviderDescriptor>) {
    const [router] = await createProviderRouters([{
      name: "acme",
      clientId: "client-id",
      clientSecret: "client-secret",
      authorizationEndpoint: "https://auth.acme.invalid/authorize",
      tokenEndpoint: "https://auth.acme.invalid/token",
      defaultScopes: "profile email",
      ...descriptor,
    }], {
      authority: () => ({
        runtime,
        operatorDid: operator.did(),
        serviceDids: ["did:key:z6MkServiceDidForOAuthTests"],
        spaceKeyRetired: () => Promise.resolve(false),
        readAcl: async (space) => {
          if (space === signer.did()) {
            await onReadingAcl();
            return acl;
          }
          await onReadingAclElsewhere();
          return { [space]: "OWNER", ...grantsElsewhere };
        },
      }),
      stateKey,
    });
    return createTestApp(router);
  }

  /**
   * Sends `router` the `action` request `body`, signed by `as`: as JSON, or
   * as it is and with no content type when it is a string. The browser of the
   * test keeps the cookie the response sets.
   */
  async function post(
    router: Awaited<ReturnType<typeof routerFor>>,
    action: string,
    body: unknown,
    as: Identity = signer,
  ) {
    const response = await firstPartyRequest(
      router,
      `${BASE}/${action}`,
      typeof body === "string" ? { method: "POST", body, by: as } : {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(body),
        by: as,
      },
    );
    browser = response.headers.get("Set-Cookie")?.split(";")[0] ?? browser;
    return response;
  }

  /** Opens a state the router under test sealed. */
  async function opened(state: string) {
    const contents = await openOAuthState(stateKey, "acme", state);
    if (!contents) throw new Error("not a state the login sealed");
    return contents;
  }

  /** Sends `router` the callback for `params`, from the browser of the test. */
  function callback(
    router: Awaited<ReturnType<typeof routerFor>>,
    params: Record<string, string>,
  ) {
    return router.request(`${BASE}/callback?${new URLSearchParams(params)}`, {
      headers: browser === undefined ? {} : { Cookie: browser },
    });
  }

  /** Returns a fresh cell in the stranger's space, holding `value`. */
  async function cellElsewhere(value: Record<string, unknown>) {
    const cell = runtime.getCell<Record<string, unknown>>(
      stranger.did(),
      `oauth2-elsewhere-${causeCount++}`,
    );
    await store(cell, value);
    return cell;
  }

  /** Stores `value` in `cell` as it is, links included. */
  async function storeRaw(
    cell: ReturnType<typeof newAuthCell>["cell"],
    value: FabricValue,
  ) {
    const raw = runtime.getCellFromLink<unknown>(
      cell.getAsNormalizedFullLink(),
    );
    const { error } = await runtime.editWithRetry((tx) => {
      raw.withTx(tx).setRaw(value);
    });
    if (error) throw error;
  }

  /** Stores `value` in `cell`. */
  async function store(
    cell: ReturnType<typeof newAuthCell>["cell"],
    value: Record<string, unknown>,
  ) {
    const { error } = await runtime.editWithRetry((tx) => {
      cell.withTx(tx).set(value);
    });
    if (error) throw error;
  }

  // Starts a login and returns the state and verifier it issued.
  async function startLogin(
    router: Awaited<ReturnType<typeof routerFor>>,
    authCellId: string,
  ) {
    const { url } = await (await post(router, "login", { authCellId })).json();
    const state = new URL(url).searchParams.get("state")!;
    return { state, verifier: (await opened(state)).codeVerifier };
  }

  it("answers a server error for a route wired without the proof middleware", async () => {
    const handlers = createOAuth2Handlers({
      name: "acme",
      clientId: "client-id",
      clientSecret: "client-secret",
      authorizationEndpointUri: "https://auth.acme.invalid/authorize",
      tokenUri: "https://auth.acme.invalid/token",
      defaultScopes: "profile email",
    }, {
      authority: () => ({
        runtime,
        operatorDid: operator.did(),
        serviceDids: [],
        spaceKeyRetired: () => Promise.resolve(false),
      }),
      stateKey,
    });
    const router = createRouter();
    router.post(`${BASE}/login`, (c) => handlers.login(c));

    const response = await createTestApp(router).request(`${BASE}/login`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ authCellId: newAuthCell().authCellId }),
    });
    await response.text();

    expect(response.status).toBe(500);
  });

  for (const action of ["login", "refresh", "logout"]) {
    it(`returns a 401 for a \`${action}\` without a proof, and asks the provider nothing`, async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": tokenResponse,
      });
      const router = await routerFor({ tokenEndpoint: provider.url("/token") });

      const response = await router.request(`${BASE}/${action}`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          authCellId: newAuthCell().authCellId,
          refreshToken: "refresh-1",
        }),
      });

      expect(response.status).toBe(401);
      expect(provider.requests).toEqual([]);
    });
  }

  describe("login", () => {
    it("returns an authorization URL with a PKCE challenge and a sealed state carrying the auth cell, the verifier, and the caller", async () => {
      const router = await routerFor({
        extraAuthParams: { access_type: "offline" },
      });
      const { authCellId, bareLink } = newAuthCell();

      const response = await post(router, "login", {
        authCellId,
        scopes: ["read", "write"],
      });

      expect(response.status).toBe(200);
      const url = new URL((await response.json()).url);
      expect(`${url.origin}${url.pathname}`).toBe(
        "https://auth.acme.invalid/authorize",
      );
      const params = url.searchParams;
      expect(params.get("response_type")).toBe("code");
      expect(params.get("client_id")).toBe("client-id");
      expect(params.get("redirect_uri")).toBe(REDIRECT_URI);
      expect(params.get("scope")).toBe("read write");
      expect(params.get("access_type")).toBe("offline");
      expect(params.get("code_challenge_method")).toBe("S256");

      const state = await opened(params.get("state")!);
      expect(state.authCellId).toBe(bareLink);
      expect(state.scopes).toEqual(["read", "write"]);
      expect(state.callerDid).toBe(signer.did());
      expect(response.headers.get("Set-Cookie")).toBe(
        `cf-oauth-acme-${state.browserNonce.slice(0, 16)}=` +
          `${state.browserNonce}; Max-Age=900; Path=${BASE}/callback; ` +
          "HttpOnly; SameSite=Lax",
      );
      expect(params.get("code_challenge")).toBe(
        await sha256Base64Url(state.codeVerifier),
      );
    });

    it("requests the provider's default scopes when the request names none", async () => {
      const router = await routerFor({});

      const response = await post(router, "login", {
        authCellId: newAuthCell().authCellId,
      });

      const url = new URL((await response.json()).url);
      expect(url.searchParams.get("scope")).toBe("profile email");
      expect((await opened(url.searchParams.get("state")!)).scopes)
        .toBeUndefined();
    });

    it("returns a 403 for a caller who may not write the auth cell's space", async () => {
      const router = await routerFor({});
      const { authCellId } = newAuthCell();

      const refused = await post(router, "login", { authCellId }, stranger);
      acl = { ...acl, [stranger.did()]: "WRITE" };
      const admitted = await post(router, "login", { authCellId }, stranger);

      expect(refused.status).toBe(403);
      expect(await refused.json()).toEqual({
        error: NOT_AUTH_CELL_WRITER_MESSAGE,
      });
      expect(admitted.status).toBe(200);
    });

    it("returns a 503 from login, refresh, and logout when the auth cell's space's ACL cannot be read", async () => {
      const router = await routerFor({});
      const { authCellId } = newAuthCell();
      onReadingAcl = () => Promise.reject(new Error("disk unavailable"));

      for (const action of ["login", "refresh", "logout"]) {
        const response = await post(router, action, { authCellId });

        expect(response.status).toBe(503);
        expect((await response.json()).error).toBe(
          "Could not read the space's ACL. Try again.",
        );
      }
    });

    it("returns a 503 when the ACL of the space the auth cell's link leads into cannot be read", async () => {
      const router = await routerFor({});
      grantsElsewhere = { [signer.did()]: "WRITE" };
      const elsewhere = await cellElsewhere({});
      const { cell, authCellId } = newAuthCell();
      await storeRaw(cell, elsewhere.getAsWriteRedirectLink());
      onReadingAclElsewhere = () =>
        Promise.reject(new Error("disk unavailable"));

      const response = await post(router, "login", { authCellId });

      expect(response.status).toBe(503);
    });

    it("returns a 403 for the server's own operator, even one the space's ACL names as an owner", async () => {
      const router = await routerFor({});
      acl = { ...acl, [operator.did()]: "OWNER" };

      const response = await post(
        router,
        "login",
        { authCellId: newAuthCell().authCellId },
        operator,
      );

      expect(response.status).toBe(403);
      expect(await response.json()).toEqual({
        error: NOT_AUTH_CELL_WRITER_MESSAGE,
      });
    });

    it("returns a 400 when the auth cell is empty", async () => {
      const router = await routerFor({});

      const response = await post(router, "login", { authCellId: "" });

      expect(response.status).toBe(400);
      expect(await response.json()).toEqual({
        error: "Missing authCellId in request",
      });
    });

    it("returns a 400 when the auth cell is not JSON", async () => {
      const router = await routerFor({});

      const response = await post(router, "login", { authCellId: "not json" });

      expect(response.status).toBe(400);
      expect(await response.json()).toEqual({
        error: "Failed to process login request",
      });
    });

    it("returns a 400 when the body is not JSON", async () => {
      const router = await routerFor({});

      const response = await post(router, "login", "not json");

      expect(response.status).toBe(400);
      expect(await response.json()).toEqual({
        error: "Failed to process login request",
      });
    });
  });

  describe("callback", () => {
    it("exchanges the code, fetches the user, and persists both in the auth cell", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": tokenResponse,
        "/user": userInfoResponse,
      });
      const router = await routerFor({
        tokenEndpoint: provider.url("/token"),
        userInfoEndpoint: provider.url("/user"),
      });
      const { cell, authCellId } = newAuthCell();
      const { state, verifier } = await startLogin(router, authCellId);
      const before = Date.now();

      const response = await callback(router, { code: "c+d&e", state });

      expect(response.headers.get("Content-Type")).toBe("text/html");
      expect(response.headers.get("Content-Security-Policy")).toBe(
        "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'",
      );
      expect(response.headers.get("X-Content-Type-Options")).toBe("nosniff");
      expect(response.headers.get("Cache-Control")).toBe("no-store");
      expect(response.headers.get("Set-Cookie")).toBe(
        `${browser!.split("=")[0]}=; Max-Age=0; Path=${BASE}/callback`,
      );
      const result = await callbackResult(response.clone());
      expect(result.success).toBe(true);
      expect(result.details.userInfo.email).toBe("ada@example.com");
      expect(JSON.stringify(result)).not.toContain(verifier);
      expect(await response.text()).toContain("Authentication Successful!");

      const [tokenRequest, userRequest] = provider.requests;
      expect(tokenRequest.method).toBe("POST");
      expect(Object.fromEntries(new URLSearchParams(tokenRequest.body)))
        .toEqual({
          grant_type: "authorization_code",
          code: "c+d&e",
          code_verifier: verifier,
          redirect_uri: REDIRECT_URI,
        });
      expect(userRequest.path).toBe("/user");
      expect(userRequest.headers.get("Authorization")).toBe("Bearer access-1");

      const stored = await storedValue(cell);
      expect(stored).toMatchObject({
        accessToken: "access-1",
        tokenType: "Bearer",
        scope: ["read", "write"],
        expiresIn: 3600,
        refreshToken: "refresh-1",
        user: {
          email: "ada@example.com",
          name: "Ada",
          picture: "https://example.com/ada.png",
        },
      });
      expect(stored.expiresAt).toBeGreaterThanOrEqual(before + 3600_000);
      expect(stored.expiresAt).toBeLessThanOrEqual(Date.now() + 3600_000);
    });

    it("persists the tokens without a user when the user-info request fails", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": tokenResponse,
        "/user": json({ error: "nope" }, 500),
      });
      const router = await routerFor({
        tokenEndpoint: provider.url("/token"),
        userInfoEndpoint: provider.url("/user"),
      });
      const { cell, authCellId } = newAuthCell();
      const { state } = await startLogin(router, authCellId);

      const result = await callbackResult(
        await callback(router, { code: "code", state }),
      );

      expect(result.success).toBe(true);
      expect(result.details.userInfo).toEqual({
        error: "Failed to fetch user info",
      });
      const stored = await storedValue(cell);
      expect(stored.accessToken).toBe("access-1");
      expect(stored.user).toBeUndefined();
    });

    it("persists an empty user when the provider has no user-info endpoint", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": tokenResponse,
      });
      const router = await routerFor({ tokenEndpoint: provider.url("/token") });
      const { cell, authCellId } = newAuthCell();
      const { state } = await startLogin(router, authCellId);

      await callback(router, { code: "code", state });

      expect(provider.requests.map((r) => r.path)).toEqual(["/token"]);
      expect((await storedValue(cell)).user).toEqual({
        email: "",
        name: "",
        picture: "",
      });
    });

    it("exchanges the code with HTTP Basic client authentication for a `basic` provider", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": json({ access_token: "basic-access", scope: "a b" }),
      });
      const router = await routerFor({
        tokenEndpoint: provider.url("/token"),
        tokenAuthMethod: "basic",
      });
      const { cell, authCellId } = newAuthCell();
      const { state, verifier } = await startLogin(router, authCellId);

      const result = await callbackResult(
        await callback(router, { code: "code", state }),
      );

      expect(result.success).toBe(true);
      const [tokenRequest] = provider.requests;
      expect(tokenRequest.headers.get("Authorization")).toBe(
        `Basic ${btoa("client-id:client-secret")}`,
      );
      expect(Object.fromEntries(new URLSearchParams(tokenRequest.body)))
        .toEqual({
          grant_type: "authorization_code",
          code: "code",
          redirect_uri: REDIRECT_URI,
          code_verifier: verifier,
        });
      expect(await storedValue(cell)).toMatchObject({
        accessToken: "basic-access",
        tokenType: "Bearer",
        scope: ["a", "b"],
      });
    });

    for (const tokenAuthMethod of ["body", "basic"] as const) {
      it(`reports a failed token exchange and persists nothing (\`${tokenAuthMethod}\`)`, async () => {
        await using provider = startFakeOAuth2Provider({
          "/token": json({ error: "invalid_grant" }, 400),
          "/user": userInfoResponse,
        });
        const router = await routerFor({
          tokenEndpoint: provider.url("/token"),
          userInfoEndpoint: provider.url("/user"),
          tokenAuthMethod,
        });
        const { cell, authCellId } = newAuthCell();
        const { state } = await startLogin(router, authCellId);

        const result = await callbackResult(
          await callback(router, { code: "code", state }),
        );

        expect(result).toEqual({
          success: false,
          error: "Token exchange failed",
        });
        expect(provider.requests.map((r) => r.path)).toEqual(["/token"]);
        expect(await storedValue(cell)).toBeUndefined();
      });
    }

    it("reports the provider's error parameter, escaped, without exchanging a code", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": tokenResponse,
      });
      const router = await routerFor({ tokenEndpoint: provider.url("/token") });

      const response = await callback(router, {
        error: "<b>access_denied</b>",
        code: "code",
      });

      const html = await response.clone().text();
      expect(html).toContain("Authentication Failed");
      expect(html).toContain("&lt;b&gt;access_denied&lt;/b&gt;");
      expect(html).not.toContain("<b>");
      expect(await callbackResult(response)).toEqual({
        success: false,
        error: "Authentication failed: <b>access_denied</b>",
      });
      expect(provider.requests).toEqual([]);
    });

    it("reports a missing code", async () => {
      const router = await routerFor({});

      const result = await callbackResult(
        await callback(router, { state: "state" }),
      );

      expect(result.error).toBe("No authorization code received");
    });

    it("reports a missing state", async () => {
      const router = await routerFor({});

      const result = await callbackResult(
        await callback(router, { code: "code" }),
      );

      expect(result.error).toBe("No state parameter received");
    });

    it("reports a state that is not one login issued", async () => {
      const router = await routerFor({});
      const { bareLink } = newAuthCell();

      for (const state of ["%%%", btoa(JSON.stringify({ a: bareLink }))]) {
        const result = await callbackResult(
          await callback(router, { code: "code", state }),
        );
        expect(result.error).toBe("Invalid or expired state parameter");
      }
    });

    it("stores the tokens in the cell a write redirect leads to, in another space the caller may write", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": tokenResponse,
      });
      const router = await routerFor({ tokenEndpoint: provider.url("/token") });
      grantsElsewhere = { [signer.did()]: "WRITE" };
      const elsewhere = await cellElsewhere({});
      const { cell, authCellId } = newAuthCell();
      await storeRaw(cell, elsewhere.getAsWriteRedirectLink());
      const { state } = await startLogin(router, authCellId);

      const result = await callbackResult(
        await callback(router, { code: "code", state }),
      );

      expect(result.success).toBe(true);
      expect((await storedValue(elsewhere)).accessToken).toBe("access-1");
    });

    it("reports that the caller lost the grant since the login, and exchanges and persists nothing", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": tokenResponse,
      });
      const router = await routerFor({ tokenEndpoint: provider.url("/token") });
      acl = { ...acl, [stranger.did()]: "WRITE" };
      const { cell, authCellId } = newAuthCell();
      const { url } = await (await post(
        router,
        "login",
        { authCellId },
        stranger,
      )).json();
      const state = new URL(url).searchParams.get("state")!;
      acl = { [signer.did()]: "OWNER" };

      const result = await callbackResult(
        await callback(router, { code: "code", state }),
      );

      expect(result).toEqual({
        success: false,
        error: NOT_AUTH_CELL_WRITER_MESSAGE,
      });
      expect(provider.requests).toEqual([]);
      expect(await storedValue(cell)).toBeUndefined();
    });

    it("reports that the auth cell's space could not be checked, asking for a new sign-in, and exchanges and persists nothing", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": tokenResponse,
      });
      const router = await routerFor({ tokenEndpoint: provider.url("/token") });
      const { cell, authCellId } = newAuthCell();
      const { state } = await startLogin(router, authCellId);
      onReadingAcl = () => Promise.reject(new Error("disk unavailable"));

      const result = await callbackResult(
        await callback(router, { code: "code", state }),
      );

      expect(result).toEqual({
        success: false,
        error:
          "Could not check access to the auth cell. Start the sign-in again.",
      });
      expect(provider.requests).toEqual([]);
      expect(await storedValue(cell)).toBeUndefined();
    });

    it("reports a failure when the state names no reachable auth cell", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": tokenResponse,
      });
      const router = await routerFor({ tokenEndpoint: provider.url("/token") });
      const state = await sealOAuthState(stateKey, "acme", {
        authCellId: "not a link",
        codeVerifier: "verifier",
        callerDid: signer.did(),
        browserNonce: "nonce",
        expiresAt: Date.now() + 60_000,
      });
      browser = "cf-oauth-acme-nonce=nonce";

      const result = await callbackResult(
        await callback(router, { code: "code", state }),
      );

      expect(result).toEqual({
        success: false,
        error: "Failed to process callback",
      });
      expect(provider.requests).toEqual([]);
    });

    it("reports a callback from a browser other than the one that started the login, and exchanges and persists nothing", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": tokenResponse,
      });
      const router = await routerFor({ tokenEndpoint: provider.url("/token") });
      const { cell, authCellId } = newAuthCell();
      const { state } = await startLogin(router, authCellId);
      const started = browser!.split("=")[0];

      const results = [];
      for (const other of [undefined, `${started}=another-login`]) {
        browser = other;
        results.push(
          await callbackResult(await callback(router, { code: "code", state })),
        );
      }

      expect(results).toEqual([
        {
          success: false,
          error: "This sign-in was started in another browser",
        },
        {
          success: false,
          error: "This sign-in was started in another browser",
        },
      ]);
      expect(provider.requests).toEqual([]);
      expect(await storedValue(cell)).toBeUndefined();
    });

    it("completes each of two logins started in one browser", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": tokenResponse,
      });
      const router = await routerFor({ tokenEndpoint: provider.url("/token") });
      const first = newAuthCell();
      const second = newAuthCell();
      const cookies: string[] = [];
      const states: string[] = [];
      for (const { authCellId } of [first, second]) {
        states.push((await startLogin(router, authCellId)).state);
        cookies.push(browser!);
      }
      browser = cookies.join("; ");

      for (const state of states) {
        expect(
          (await callbackResult(await callback(router, { code: "c", state })))
            .success,
        ).toBe(true);
      }

      expect((await storedValue(first.cell)).accessToken).toBe("access-1");
      expect((await storedValue(second.cell)).accessToken).toBe("access-1");
    });
  });

  describe("refresh", () => {
    const signedIn = {
      accessToken: "access-1",
      tokenType: "Bearer",
      refreshToken: "refresh-1",
      user: { email: "ada@example.com", name: "Ada", picture: "" },
    };

    it("writes the new tokens into the auth cell, keeping its refresh token and user when the provider returns none", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": json({ access_token: "access-2", token_type: "Bearer" }),
      });
      const router = await routerFor({ tokenEndpoint: provider.url("/token") });
      const { cell, authCellId } = newAuthCell();
      await store(cell, signedIn);

      const response = await post(router, "refresh", { authCellId });

      expect(response.status).toBe(200);
      expect(await response.json()).toEqual({
        success: true,
        message: "success",
      });
      expect(Object.fromEntries(new URLSearchParams(provider.requests[0].body)))
        .toMatchObject({
          grant_type: "refresh_token",
          refresh_token: "refresh-1",
        });
      expect(await storedValue(cell)).toMatchObject({
        accessToken: "access-2",
        refreshToken: "refresh-1",
        user: signedIn.user,
      });
    });

    it("writes the provider's new refresh token for a `basic` provider", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": json({
          access_token: "access-2",
          refresh_token: "refresh-2",
        }),
      });
      const router = await routerFor({
        tokenEndpoint: provider.url("/token"),
        tokenAuthMethod: "basic",
      });
      const { cell, authCellId } = newAuthCell();
      await store(cell, signedIn);

      await post(router, "refresh", { authCellId });

      const [request] = provider.requests;
      expect(request.headers.get("Authorization")).toBe(
        `Basic ${btoa("client-id:client-secret")}`,
      );
      expect(Object.fromEntries(new URLSearchParams(request.body))).toEqual({
        grant_type: "refresh_token",
        refresh_token: "refresh-1",
      });
      expect(await storedValue(cell)).toMatchObject({
        accessToken: "access-2",
        refreshToken: "refresh-2",
      });
    });

    for (const tokenAuthMethod of ["body", "basic"] as const) {
      it(`returns a 400 when the provider refuses the refresh, and leaves the cell as it was (\`${tokenAuthMethod}\`)`, async () => {
        await using provider = startFakeOAuth2Provider({
          "/token": json({ error: "invalid_grant" }, 400),
        });
        const router = await routerFor({
          tokenEndpoint: provider.url("/token"),
          tokenAuthMethod,
        });
        const { cell, authCellId } = newAuthCell();
        await store(cell, signedIn);

        const response = await post(router, "refresh", { authCellId });

        expect(response.status).toBe(400);
        expect(await response.json()).toEqual({
          error: "Failed to refresh token",
        });
        expect(await storedValue(cell)).toEqual(signedIn);
      });
    }

    it("returns a 403 for a caller who may not write the auth cell's space, and asks the provider nothing", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": tokenResponse,
      });
      const router = await routerFor({ tokenEndpoint: provider.url("/token") });
      const { cell, authCellId } = newAuthCell();
      await store(cell, signedIn);

      const response = await post(router, "refresh", { authCellId }, stranger);

      expect(response.status).toBe(403);
      expect(await response.json()).toEqual({
        error: NOT_AUTH_CELL_WRITER_MESSAGE,
      });
      expect(provider.requests).toEqual([]);
      expect(await storedValue(cell)).toEqual(signedIn);
    });

    it("writes the new tokens into the cell a write redirect leads to, in another space the caller may write", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": json({ access_token: "access-2", token_type: "Bearer" }),
      });
      const router = await routerFor({ tokenEndpoint: provider.url("/token") });
      grantsElsewhere = { [signer.did()]: "WRITE" };
      const elsewhere = await cellElsewhere(signedIn);
      const { cell, authCellId } = newAuthCell();
      await storeRaw(cell, elsewhere.getAsWriteRedirectLink());

      const response = await post(router, "refresh", { authCellId });

      expect(response.status).toBe(200);
      expect(await storedValue(elsewhere)).toMatchObject({
        accessToken: "access-2",
        refreshToken: "refresh-1",
      });
    });

    it("writes the new tokens into an auth cell partway into a document", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": json({ access_token: "access-2", token_type: "Bearer" }),
      });
      const router = await routerFor({ tokenEndpoint: provider.url("/token") });
      const { cell } = newAuthCell();
      await store(cell, { accounts: { main: signedIn } });

      const response = await post(router, "refresh", {
        authCellId: JSON.stringify(
          cell.key("accounts").key("main").getAsNormalizedFullLink(),
        ),
      });

      expect(response.status).toBe(200);
      expect((await storedValue(cell)).accounts).toMatchObject({
        main: { accessToken: "access-2", refreshToken: "refresh-1" },
      });
    });

    it("returns a 400, asking the provider nothing, when a link into another space is stored on the way after the check", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": tokenResponse,
      });
      const router = await routerFor({ tokenEndpoint: provider.url("/token") });
      grantsElsewhere = { [signer.did()]: "WRITE" };
      const victim = runtime.getCell<Record<string, unknown>>(
        operator.did(),
        `oauth2-victim-${causeCount++}`,
      );
      await store(victim, { b: { ...signedIn, refreshToken: "victim" } });
      const elsewhere = await cellElsewhere({ a: { b: signedIn } });
      const { cell } = newAuthCell();
      await storeRaw(cell, { x: elsewhere.getAsLink() });
      onReadingAclElsewhere = async () => {
        const raw = runtime.getCellFromLink<unknown>(
          elsewhere.getAsNormalizedFullLink(),
        );
        const { error } = await runtime.editWithRetry((tx) => {
          raw.withTx(tx).setRaw({ a: victim.getAsLink() });
        });
        if (error) throw error;
      };

      const response = await post(router, "refresh", {
        authCellId: JSON.stringify(
          cell.key("x").key("a").key("b").getAsNormalizedFullLink(),
        ),
      });

      expect(response.status).toBe(400);
      expect(await response.json()).toEqual({
        error: "The auth cell holds no refresh token",
      });
      expect(provider.requests).toEqual([]);
    });

    describe("asks the provider nothing for an auth cell that links into a space the caller may not write", () => {
      for (
        const [title, status, error, authCell] of [
          [
            "returns a 403 for a write redirect in place of its value",
            403,
            NOT_AUTH_CELL_WRITER_MESSAGE,
            async (cell: ReturnType<typeof newAuthCell>["cell"]) => {
              const elsewhere = await cellElsewhere(signedIn);
              await storeRaw(cell, elsewhere.getAsWriteRedirectLink());
              return cell.getAsNormalizedFullLink();
            },
          ],
          [
            "returns a 403 for a link partway along its path",
            403,
            NOT_AUTH_CELL_WRITER_MESSAGE,
            async (cell: ReturnType<typeof newAuthCell>["cell"]) => {
              const elsewhere = await cellElsewhere({ inner: signedIn });
              await storeRaw(cell, { x: elsewhere.getAsLink() });
              return cell.key("x").key("inner").getAsNormalizedFullLink();
            },
          ],
          [
            "returns a 400 for a link in place of its refresh token",
            400,
            "The auth cell holds no refresh token",
            async (cell: ReturnType<typeof newAuthCell>["cell"]) => {
              const elsewhere = await cellElsewhere(signedIn);
              await storeRaw(cell, {
                ...signedIn,
                refreshToken: elsewhere.key("refreshToken").getAsLink(),
              });
              return cell.getAsNormalizedFullLink();
            },
          ],
        ] as const
      ) {
        it(title, async () => {
          await using provider = startFakeOAuth2Provider({
            "/token": tokenResponse,
          });
          const router = await routerFor({
            tokenEndpoint: provider.url("/token"),
          });
          const link = await authCell(newAuthCell().cell);

          const response = await post(router, "refresh", {
            authCellId: JSON.stringify(link),
          });

          expect(response.status).toBe(status);
          expect(await response.json()).toEqual({ error });
          expect(provider.requests).toEqual([]);
        });
      }
    });

    it("returns a 400 when the auth cell holds no refresh token, and asks the provider nothing", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": tokenResponse,
      });
      const router = await routerFor({ tokenEndpoint: provider.url("/token") });
      const { cell, authCellId } = newAuthCell();
      await store(cell, { ...signedIn, refreshToken: "" });

      const response = await post(router, "refresh", { authCellId });

      expect(response.status).toBe(400);
      expect(await response.json()).toEqual({
        error: "The auth cell holds no refresh token",
      });
      expect(provider.requests).toEqual([]);
    });

    it("returns a 400 when the auth cell is empty", async () => {
      const router = await routerFor({});

      const response = await post(router, "refresh", { authCellId: "" });

      expect(response.status).toBe(400);
      expect(await response.json()).toEqual({
        error: "No authCellId provided",
      });
    });

    it("returns a 400 when the body is not JSON", async () => {
      const router = await routerFor({});

      const response = await post(router, "refresh", "not json");

      expect(response.status).toBe(400);
      expect(await response.json()).toEqual({
        error: "Failed to process refresh request",
      });
    });
  });

  describe("logout", () => {
    it("writes the empty auth data over the stored tokens", async () => {
      await using provider = startFakeOAuth2Provider({
        "/token": tokenResponse,
      });
      const router = await routerFor({ tokenEndpoint: provider.url("/token") });
      const { cell, authCellId } = newAuthCell();
      const { state } = await startLogin(router, authCellId);
      await callback(router, { code: "code", state });

      const response = await post(router, "logout", { authCellId });

      expect(response.status).toBe(200);
      expect(await response.json()).toEqual({
        success: true,
        message: "Successfully logged out",
      });
      expect(await storedValue(cell)).toEqual({
        accessToken: "",
        tokenType: "",
        scope: [],
        expiresIn: 0,
        expiresAt: 0,
        refreshToken: "",
        user: { email: "", name: "", picture: "" },
      });
    });

    it("writes the descriptor's own empty auth data", async () => {
      const router = await routerFor({ emptyAuthData: { cleared: true } });
      const { cell, authCellId } = newAuthCell();

      await post(router, "logout", { authCellId });

      expect(await storedValue(cell)).toEqual({ cleared: true });
    });

    it("returns a 400 when the auth cell is empty", async () => {
      const router = await routerFor({});

      const response = await post(router, "logout", { authCellId: "" });

      expect(response.status).toBe(400);
      expect(await response.json()).toEqual({
        success: false,
        error: "No authCellId provided",
      });
    });

    it("returns a 403 for a caller who may not write the auth cell's space, and clears nothing", async () => {
      const router = await routerFor({});
      const { cell, authCellId } = newAuthCell();
      const { error } = await runtime.editWithRetry((tx) => {
        cell.withTx(tx).set({ accessToken: "kept" });
      });
      if (error) throw error;

      const response = await post(router, "logout", { authCellId }, stranger);

      expect(response.status).toBe(403);
      expect(await response.json()).toEqual({
        success: false,
        error: NOT_AUTH_CELL_WRITER_MESSAGE,
      });
      expect(await storedValue(cell)).toEqual({ accessToken: "kept" });
    });

    it("clears the cell a write redirect leads to in another space the caller may write", async () => {
      const router = await routerFor({});
      grantsElsewhere = { [signer.did()]: "WRITE" };
      const elsewhere = await cellElsewhere({ accessToken: "elsewhere" });
      const { cell, authCellId } = newAuthCell();
      await storeRaw(cell, elsewhere.getAsWriteRedirectLink());

      const response = await post(router, "logout", { authCellId });

      expect(response.status).toBe(200);
      expect((await storedValue(elsewhere)).accessToken).toBe("");
    });

    it("returns a 403 for a write redirect into a space the caller may not write, clearing nothing there", async () => {
      const router = await routerFor({});
      const elsewhere = await cellElsewhere({ accessToken: "kept" });
      const { cell, authCellId } = newAuthCell();
      await storeRaw(cell, elsewhere.getAsWriteRedirectLink());

      const response = await post(router, "logout", { authCellId });

      expect(response.status).toBe(403);
      expect(await storedValue(elsewhere)).toEqual({ accessToken: "kept" });
    });

    it("returns a 500 when a field of the auth cell redirects into another space, clearing nothing there", async () => {
      const router = await routerFor({});
      const elsewhere = await cellElsewhere({ accessToken: "kept" });
      const { cell, authCellId } = newAuthCell();
      await storeRaw(cell, {
        accessToken: elsewhere.key("accessToken").getAsWriteRedirectLink(),
      });

      const response = await post(router, "logout", { authCellId });

      expect(response.status).toBe(500);
      const body = await response.json();
      expect(body.success).toBe(false);
      expect(body.error).toMatch(/^Failed to clear authentication data: /);
      expect(await storedValue(elsewhere)).toEqual({ accessToken: "kept" });
    });

    it("returns a 400 when the auth cell is not a link", async () => {
      const router = await routerFor({});

      const response = await post(router, "logout", {
        authCellId: "not a link",
      });

      expect(response.status).toBe(400);
      expect(await response.json()).toEqual({
        success: false,
        error: "Failed to process logout request",
      });
    });

    it("returns a 400 when the body is not JSON", async () => {
      const router = await routerFor({});

      const response = await post(router, "logout", "not json");

      expect(response.status).toBe(400);
      expect(await response.json()).toEqual({
        success: false,
        error: "Failed to process logout request",
      });
    });
  });

  describe("getBaseUrl()", () => {
    it("returns the origin upgraded to `https:`", () => {
      expect(getBaseUrl("http://toolshed.example.com:8000/a/b?c=d")).toBe(
        "https://toolshed.example.com:8000",
      );
    });

    it("returns a `localhost` origin unchanged", () => {
      expect(getBaseUrl("http://localhost:8000/a")).toBe(
        "http://localhost:8000",
      );
    });

    it("returns an `https:` origin unchanged", () => {
      expect(getBaseUrl("https://toolshed.example.com/a")).toBe(
        "https://toolshed.example.com",
      );
    });
  });

  describe("discoverProviderConfig()", () => {
    it("returns the endpoints the metadata document names, fetching it once", async () => {
      await using provider = startFakeOAuth2Provider({
        "/.well-known/oauth-authorization-server": json({
          authorization_endpoint: "https://auth.acme.invalid/authorize",
          token_endpoint: "https://auth.acme.invalid/token",
        }),
      });
      const metadataUrl = provider.url(
        "/.well-known/oauth-authorization-server",
      );

      const expected = {
        authorizationEndpoint: "https://auth.acme.invalid/authorize",
        tokenEndpoint: "https://auth.acme.invalid/token",
      };
      expect(await discoverProviderConfig(metadataUrl)).toEqual(expected);
      expect(await discoverProviderConfig(metadataUrl)).toEqual(expected);
      expect(provider.requests.length).toBe(1);
    });

    it("throws when the metadata request fails", async () => {
      await using provider = startFakeOAuth2Provider({});
      const metadataUrl = provider.url("/missing");

      await expect(discoverProviderConfig(metadataUrl)).rejects.toThrow(
        `Metadata discovery failed for ${metadataUrl}: 404`,
      );
    });

    it("throws when the metadata document lacks an endpoint", async () => {
      await using provider = startFakeOAuth2Provider({
        "/meta": json({ authorization_endpoint: "https://a.invalid/auth" }),
      });
      const metadataUrl = provider.url("/meta");

      await expect(discoverProviderConfig(metadataUrl)).rejects.toThrow(
        `Metadata document at ${metadataUrl} missing required fields`,
      );
    });
  });
});
