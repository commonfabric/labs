import { toUnpaddedBase64url } from "@commonfabric/bytes/base64url";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import { getLogger } from "@commonfabric/logger";
import {
  type JSONSchema,
  type NormalizedFullLink,
  OAuth2TokenSchema,
} from "@commonfabric/runner";
import type { Context } from "@hono/hono";
import { deleteCookie, getCookie, setCookie } from "@hono/hono/cookie";

import {
  ACL_UNREADABLE_MESSAGE,
  authorizeSpaceWriter,
  type SpaceAuthorityDeps,
  type SpaceWriterAuthority,
} from "@/lib/space-authority.ts";
import type { AppBindings } from "@/lib/types.ts";
import type {
  CallbackResult,
  OAuth2HandlerOptions,
  OAuth2ProviderConfig,
  OAuth2Tokens,
  UserInfo,
} from "./oauth2-common.types.ts";
import {
  clearAuthData,
  createCallbackResponse,
  createLoginErrorResponse,
  createLoginSuccessResponse,
  createLogoutErrorResponse,
  createLogoutSuccessResponse,
  createOAuth2Client,
  createRefreshErrorResponse,
  createRefreshSuccessResponse,
  fetchUserInfo,
  getAuthCell,
  getBaseUrl,
  persistTokens,
  tokenToGenericAuthData,
} from "./oauth2-common.utils.ts";
import {
  OAUTH_STATE_LIFETIME_MS,
  openOAuthState,
  sealOAuthState,
} from "./oauth2-state.ts";

/** What the OAuth routes answer a caller who may not write the auth cell. */
export const NOT_AUTH_CELL_WRITER_MESSAGE =
  "The identity you are signed in with may not write the space this sign-in " +
  "stores its tokens in.";

/**
 * Returns the DID `requireFirstPartyHttpAuth()` verified for the request `c`.
 *
 * @throws If no proof was verified for `c`, which means the route was wired
 *   without that middleware.
 */
function verifiedCaller(c: Context<AppBindings>): string {
  const callerDid = c.get("verifiedUserDid");
  if (callerDid === undefined) {
    throw new Error("The request carries no verified caller");
  }
  return callerDid;
}

/**
 * Strip the `schema` field from a serialized cell-link JSON string.
 *
 * The frontend sends the full CellRef (including the JSON Schema) inside
 * `authCellId`.  The schema is large and redundant here – the callback
 * handler already receives the correct schema from the provider descriptor's
 * `authSchema` option.  Removing it keeps the OAuth `state` parameter small
 * enough for providers with strict URL-length limits (e.g. Airtable).
 *
 * This is safe because `getAuthCell()` falls back to `cell.asSchema(schema)`
 * using the separately-provided schema when the link itself has none.
 */
function stripSchemaFromCellId(authCellId: string): string {
  const { schema: _, ...rest } = JSON.parse(authCellId);
  return JSON.stringify(rest);
}

const EMPTY_OAUTH2_DATA: Record<string, unknown> = {
  accessToken: "",
  tokenType: "",
  scope: [],
  expiresIn: 0,
  expiresAt: 0,
  refreshToken: "",
  user: { email: "", name: "", picture: "" },
};

export interface OAuth2HandlerDeps {
  /**
   * What the check that a caller may write an auth cell's space reads. Its
   * runtime is the one the auth cells are read and written through.
   */
  authority: () => SpaceAuthorityDeps;

  /** The key a login's `state` is sealed under; see `oauthStateKey()`. */
  stateKey: CryptoKey;
}

/**
 * Create a set of OAuth2 route handlers for a given provider.
 *
 * Returns plain async handler functions (not Hono-typed AppRouteHandler).
 * The caller wires them to the appropriate route definitions, and puts
 * `requireFirstPartyHttpAuth()` in front of every one but the callback,
 * which the provider sends the user's browser to.
 */
/**
 * What the OAuth handlers' check of an auth cell decides: the cell to work on,
 * or the message and status to refuse with, 503 where a space's ACL could not
 * be read, which decides nothing about the caller, and 403 otherwise.
 */
type AuthCellVerdict =
  | { ok: true; link: NormalizedFullLink }
  | { ok: false; message: string; status: 403 | 503 };

export function createOAuth2Handlers(
  config: OAuth2ProviderConfig,
  deps: OAuth2HandlerDeps,
  options: OAuth2HandlerOptions = {},
) {
  const logger = getLogger(`${config.name}-oauth`);
  const tokenMapper = options.tokenMapper ?? tokenToGenericAuthData;
  const authSchema: JSONSchema = options.authSchema ?? OAuth2TokenSchema;
  const emptyAuthData = options.emptyAuthData ?? EMPTY_OAUTH2_DATA;
  const callbackPath = `/api/integrations/${config.name}-oauth/callback`;

  // The cookie a login sets in the browser that started it, named after the
  // login so that two logins in one browser do not replace each other's. The
  // callback requires it, so a provider URL started by one user and opened by
  // another writes nothing.
  const browserCookie = (browserNonce: string) =>
    `cf-oauth-${config.name}-${browserNonce.slice(0, 16)}`;

  /**
   * Helper for the handlers, which returns the link to the cell the links of
   * the auth cell `authCellId` lead to, when `callerDid` may write both the
   * space the link names and the space of that cell. The server reads and
   * writes the cell with its own authority, so the check refuses the server's
   * own principals, which the space check admits everywhere.
   *
   * @throws If `authCellId` is not a serialized cell link.
   */
  async function authorize(
    authCellId: string,
    callerDid: string,
  ): Promise<AuthCellVerdict> {
    const authority = deps.authority();
    const refuse = (logDetail: string, unreadable = false): AuthCellVerdict => {
      logger.warn(
        unreadable ? "Could not check an auth cell" : "Refused an auth cell",
        callerDid,
        logDetail,
      );
      return unreadable
        ? { ok: false, message: ACL_UNREADABLE_MESSAGE, status: 503 }
        : { ok: false, message: NOT_AUTH_CELL_WRITER_MESSAGE, status: 403 };
    };
    const decline = (denial: Extract<SpaceWriterAuthority, { ok: false }>) =>
      refuse(denial.logDetail, denial.kind === "acl-unreadable");
    if (
      callerDid === authority.operatorDid ||
      authority.serviceDids.includes(callerDid)
    ) {
      return refuse("the caller is one of the server's own principals");
    }
    const named = authority.runtime.getCellFromLink(JSON.parse(authCellId));
    const { space } = named.getAsNormalizedFullLink();
    // The named space first, so that a caller who may not write it makes the
    // server read nothing. Following the links reads each document on the
    // way, whatever its space.
    const verdict = await authorizeSpaceWriter(authority, space, callerDid);
    if (!verdict.ok) return decline(verdict);
    const link = (await getAuthCell(authority.runtime, named, authSchema))
      .resolveAsCell().getAsNormalizedFullLink();
    if (link.space !== space) {
      const target = await authorizeSpaceWriter(
        authority,
        link.space,
        callerDid,
      );
      if (!target.ok) return decline(target);
    }
    return { ok: true, link };
  }

  function redirectUriFor(c: Context): string {
    return `${getBaseUrl(c.req.url)}${callbackPath}`;
  }

  // Requests tokens from the provider's token endpoint with HTTP Basic client
  // authentication, for providers configured with `tokenAuthMethod: "basic"`.
  async function requestBasicTokens(
    params: Record<string, string>,
  ): Promise<OAuth2Tokens> {
    const response = await fetch(config.tokenUri, {
      method: "POST",
      headers: {
        "Content-Type": "application/x-www-form-urlencoded",
        "Authorization": `Basic ${
          btoa(`${config.clientId}:${config.clientSecret}`)
        }`,
      },
      body: new URLSearchParams(params),
    });
    if (!response.ok) {
      throw new Error(
        `Token request failed: ${response.status} ${await response.text()}`,
      );
    }
    const raw = await response.json();
    return {
      accessToken: raw.access_token,
      tokenType: raw.token_type ?? "Bearer",
      scope: raw.scope?.split(" "),
      expiresIn: raw.expires_in,
      refreshToken: raw.refresh_token,
    };
  }

  async function login(c: Context<AppBindings>) {
    const callerDid = verifiedCaller(c);
    try {
      const payload = await c.req.json();
      logger.info(`Received ${config.name} OAuth login request`, payload);

      if (!payload.authCellId) {
        logger.error("Missing authCellId in request payload");
        return createLoginErrorResponse(c, "Missing authCellId in request");
      }

      const verdict = await authorize(payload.authCellId, callerDid);
      if (!verdict.ok) {
        return createLoginErrorResponse(c, verdict.message, verdict.status);
      }

      const redirectUri = redirectUriFor(c);
      const client = createOAuth2Client(config, redirectUri, payload.scopes);
      const { uri, codeVerifier } = await client.code.getAuthorizationUri();
      const browserNonce = toUnpaddedBase64url(
        crypto.getRandomValues(new Uint8Array(16)),
      );
      setCookie(c, browserCookie(browserNonce), browserNonce, {
        path: callbackPath,
        httpOnly: true,
        sameSite: "Lax",
        secure: redirectUri.startsWith("https:"),
        maxAge: OAUTH_STATE_LIFETIME_MS / 1000,
      });

      uri.searchParams.set(
        "state",
        await sealOAuthState(deps.stateKey, config.name, {
          authCellId: stripSchemaFromCellId(payload.authCellId),
          codeVerifier,
          scopes: payload.scopes,
          callerDid,
          browserNonce,
          expiresAt: Date.now() + OAUTH_STATE_LIFETIME_MS,
        }),
      );
      for (const [key, value] of Object.entries(config.extraAuthParams ?? {})) {
        uri.searchParams.set(key, value);
      }

      return createLoginSuccessResponse(c, uri.toString());
    } catch (error) {
      logger.error("Failed to process login request", error);
      return createLoginErrorResponse(c, "Failed to process login request");
    }
  }

  async function callback(c: Context) {
    const query = c.req.query();
    logger.info(`Received ${config.name} OAuth callback`);

    try {
      const { code, state, scope, error: oauthError } = query;

      if (oauthError) {
        logger.error("OAuth error received", oauthError);
        return createCallbackResponse(c, {
          success: false,
          error: `Authentication failed: ${oauthError}`,
        });
      }

      if (!code || !state) {
        const errorMsg = !code
          ? "No authorization code received"
          : "No state parameter received";
        return createCallbackResponse(c, { success: false, error: errorMsg });
      }

      const decodedState = await openOAuthState(
        deps.stateKey,
        config.name,
        state,
      );
      if (!decodedState) {
        return createCallbackResponse(c, {
          success: false,
          error: "Invalid or expired state parameter",
        });
      }
      const { browserNonce } = decodedState;
      const presented = getCookie(c, browserCookie(browserNonce));
      deleteCookie(c, browserCookie(browserNonce), { path: callbackPath });
      if (presented !== browserNonce) {
        return createCallbackResponse(c, {
          success: false,
          error: "This sign-in was started in another browser",
        });
      }

      // The caller's grant may have changed since the login.
      const verdict = await authorize(
        decodedState.authCellId,
        decodedState.callerDid,
      );
      if (!verdict.ok) {
        // The cookie is gone, so this page cannot be loaded again; only a new
        // sign-in can try again.
        return createCallbackResponse(c, {
          success: false,
          error: verdict.status === 503
            ? "Could not check access to the auth cell. Start the sign-in again."
            : verdict.message,
        });
      }

      const { codeVerifier } = decodedState;
      const redirectUri = redirectUriFor(c);

      let tokens: OAuth2Tokens;
      try {
        tokens = config.tokenAuthMethod === "basic"
          ? await requestBasicTokens({
            grant_type: "authorization_code",
            code,
            redirect_uri: redirectUri,
            code_verifier: codeVerifier,
          })
          : await createOAuth2Client(config, redirectUri, decodedState.scopes)
            .code.getToken(
              `${redirectUri}?code=${encodeURIComponent(code)}`,
              { codeVerifier },
            );
      } catch (error) {
        logger.error("Token exchange failed", error);
        return createCallbackResponse(c, {
          success: false,
          error: "Token exchange failed",
        });
      }

      const userInfo: UserInfo = config.userInfoEndpoint
        ? await fetchUserInfo(
          tokens.accessToken,
          config.userInfoEndpoint,
          config.userInfoMapper,
        )
        : {};

      // Map tokens to the auth cell data shape
      const tokenData = tokenMapper(tokens);
      if (!userInfo.error) {
        tokenData.user = {
          email: userInfo.email || "",
          name: userInfo.name || "",
          picture: userInfo.picture || "",
        };
      }

      await persistTokens(
        deps.authority().runtime,
        tokenData,
        verdict.link,
        authSchema,
      );

      const callbackResult: CallbackResult = {
        success: true,
        message: "Authentication successful",
        details: {
          scope,
          tokenInfo: tokenData,
          userInfo,
          timestamp: new Date().toISOString(),
        },
      };
      return createCallbackResponse(c, callbackResult);
    } catch (error) {
      logger.error("Failed to process callback", error);
      return createCallbackResponse(c, {
        success: false,
        error: "Failed to process callback",
      });
    }
  }

  async function refresh(c: Context<AppBindings>) {
    const callerDid = verifiedCaller(c);
    try {
      const payload = await c.req.json();
      if (!payload.authCellId) {
        return createRefreshErrorResponse(c, "No authCellId provided");
      }
      const verdict = await authorize(payload.authCellId, callerDid);
      if (!verdict.ok) {
        return createRefreshErrorResponse(c, verdict.message, verdict.status);
      }
      const { runtime } = deps.authority();
      // Read the value as it is stored, following no link stored on the way
      // or in a field into a space the caller was not authorized for.
      const stored = runtime.readTx().readValueOrThrow(verdict.link);
      if (
        !isObjectNotArray(stored) ||
        typeof stored.refreshToken !== "string" ||
        stored.refreshToken === ""
      ) {
        return createRefreshErrorResponse(
          c,
          "The auth cell holds no refresh token",
        );
      }
      const { refreshToken } = stored;

      let tokens: OAuth2Tokens;
      try {
        tokens = config.tokenAuthMethod === "basic"
          ? await requestBasicTokens({
            grant_type: "refresh_token",
            refresh_token: refreshToken,
          })
          : await createOAuth2Client(config, redirectUriFor(c)).refreshToken
            .refresh(refreshToken);
      } catch (error) {
        logger.error("Token refresh failed", error);
        return createRefreshErrorResponse(c, "Failed to refresh token");
      }

      const newTokenData = tokenMapper(tokens);
      // Preserve existing refresh token if not returned
      if (!newTokenData.refreshToken) {
        newTokenData.refreshToken = refreshToken;
      }
      await persistTokens(
        runtime,
        { ...stored, ...newTokenData },
        verdict.link,
        authSchema,
      );

      return createRefreshSuccessResponse(c, "success");
    } catch (_error) {
      return createRefreshErrorResponse(
        c,
        "Failed to process refresh request",
      );
    }
  }

  async function logout(c: Context<AppBindings>) {
    const callerDid = verifiedCaller(c);
    try {
      const payload = await c.req.json();
      if (!payload.authCellId) {
        return createLogoutErrorResponse(c, "No authCellId provided", 400);
      }

      const verdict = await authorize(payload.authCellId, callerDid);
      if (!verdict.ok) {
        return createLogoutErrorResponse(c, verdict.message, verdict.status);
      }

      try {
        await clearAuthData(
          deps.authority().runtime,
          verdict.link,
          authSchema,
          emptyAuthData,
        );
        return createLogoutSuccessResponse(c, "Successfully logged out");
      } catch (error: unknown) {
        const errorMessage = describeFailure(error);
        return createLogoutErrorResponse(
          c,
          `Failed to clear authentication data: ${errorMessage}`,
          500,
        );
      }
    } catch (_error: unknown) {
      return createLogoutErrorResponse(
        c,
        "Failed to process logout request",
        400,
      );
    }
  }

  return { login, callback, refresh, logout };
}
