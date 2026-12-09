import type { Context, MiddlewareHandler } from "@hono/hono";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { verifyFirstPartyHttpRequest } from "@commonfabric/runner/toolshed-http-auth";
import { trace } from "@opentelemetry/api";
import env from "@/env.ts";
import type { AppBindings } from "@/lib/types.ts";

/**
 * Verifies the first-party proof of `c`'s request, putting the verified DID
 * on the context for the route's own authorization, or throws.
 */
async function verifyProof(c: Context<AppBindings>): Promise<void> {
  const { userDid } = await verifyFirstPartyHttpRequest({
    request: c.req.raw,
    publicOrigin: new URL(env.API_URL),
  });
  c.set("verifiedUserDid", userDid);
  // Enrich the active request span (started by the otel middleware, which
  // runs earlier in the chain) with the verified user. Defensive: no-op if
  // no span/provider is active.
  trace.getActiveSpan()?.setAttribute("user.did", userDid);
}

/**
 * Admit only a request carrying a valid first-party proof; the verified
 * DID lands on the context for the route's own authorization. A route
 * whose refusals carry a stable code passes the code its 401 should name,
 * so a client branches on it the way it branches on the route's others.
 */
export function requireFirstPartyHttpAuth(
  options: { code?: string } = {},
): MiddlewareHandler<AppBindings> {
  return async (c, next) => {
    try {
      await verifyProof(c);
      // TODO(auth): Check that the verified DID is authorized for this
      // privileged route before continuing. Authorization is per-route because
      // it depends on the resource: see lib/space-authority.ts, where the
      // ingest control plane resolves the verified DID against the target
      // space's ACL. Routes that spend server-held authority (agent-tools,
      // sandbox, image, voice, link-preview, LLM) still have no such check.
    } catch (error) {
      const logger = c.get("logger");
      logger.warn(
        {
          path: c.req.path,
          method: c.req.method,
          error: describeFailure(error),
        },
        "Rejected unauthenticated first-party HTTP request",
      );
      return c.json(
        options.code === undefined
          ? { error: "Unauthorized" }
          : { error: "Unauthorized", code: options.code },
        401,
      );
    }
    await next();
  };
}

/**
 * Admit every request, verifying the first-party proof of a request that
 * carries one, as {@link requireFirstPartyHttpAuth} does. A request without a
 * valid proof is logged with where it came from, so that the callers that
 * still send such requests can be found and changed before the route
 * requires a proof.
 */
export function reportFirstPartyHttpAuth(): MiddlewareHandler<AppBindings> {
  return async (c, next) => {
    try {
      await verifyProof(c);
    } catch (error) {
      const logger = c.get("logger");
      logger.warn(
        {
          path: c.req.path,
          method: c.req.method,
          origin: c.req.header("Origin"),
          userAgent: c.req.header("User-Agent"),
          error: describeFailure(error),
        },
        "Admitted first-party HTTP request without a valid proof",
      );
    }
    await next();
  };
}
