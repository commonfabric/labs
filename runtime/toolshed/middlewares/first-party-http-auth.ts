import type { MiddlewareHandler } from "@hono/hono";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { verifyFirstPartyHttpRequest } from "@commonfabric/runner/toolshed-http-auth";
import { trace } from "@opentelemetry/api";
import env from "@/env.ts";
import type { AppBindings } from "@/lib/types.ts";

/**
 * The origins the toolshed is reached at: its public origin, the listener its
 * own runtimes send their requests to, and the origin its sandboxes call it
 * at.
 */
const servedOrigins = () =>
  [env.API_URL, env.API_INTERNAL_URL, env.SANDBOX_TOOLSHED_URL]
    .flatMap((origin) => origin ? [new URL(origin)] : []);

/**
 * Admit only a request carrying a valid first-party proof; the verified
 * DID lands on the context for the route's own authorization. A route
 * whose refusals carry a stable code passes the code its 401 should name,
 * so a client branches on it the way it branches on the route's others.
 * A refusal is logged with the request's origin and user agent, so that a
 * caller that does not sign can be found.
 */
export function requireFirstPartyHttpAuth(
  options: { code?: string } = {},
): MiddlewareHandler<AppBindings> {
  return async (c, next) => {
    let userDid: string;
    try {
      ({ userDid } = await verifyFirstPartyHttpRequest({
        request: c.req.raw,
        servedOrigins: servedOrigins(),
      }));
    } catch (error) {
      c.get("logger").warn(
        {
          path: c.req.path,
          method: c.req.method,
          origin: c.req.header("Origin"),
          userAgent: c.req.header("User-Agent"),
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
    c.set("verifiedUserDid", userDid);
    // Enrich the active request span (started by the otel middleware, which
    // runs earlier in the chain) with the verified user. Defensive: no-op if
    // no span/provider is active.
    trace.getActiveSpan()?.setAttribute("user.did", userDid);
    // TODO(auth): Check that the verified DID is authorized for this
    // privileged route before continuing. Authorization is per-route because
    // it depends on the resource: see lib/space-authority.ts, where the
    // ingest control plane resolves the verified DID against the target
    // space's ACL. Routes that spend server-held authority (agent-tools,
    // sandbox, image, voice, link-preview, LLM) still have no such check.
    await next();
  };
}
