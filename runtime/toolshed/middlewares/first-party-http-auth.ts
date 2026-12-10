import type { Context, MiddlewareHandler } from "@hono/hono";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { verifyFirstPartyHttpRequest } from "@commonfabric/runner/toolshed-http-auth";
import { trace } from "@opentelemetry/api";
import env from "@/env.ts";
import type { AppBindings } from "@/lib/types.ts";

/** The origin the toolshed's own pages, and proofs made for it, name. */
const publicOrigin = () => new URL(env.API_URL);

/**
 * Verifies the first-party proof of `c`'s request, putting the verified DID
 * on the context for the route's own authorization. Returns why the request
 * has no valid proof, or `undefined` when it has one.
 */
async function verifyProof(
  c: Context<AppBindings>,
): Promise<string | undefined> {
  try {
    const { userDid } = await verifyFirstPartyHttpRequest({
      request: c.req.raw,
      publicOrigin: publicOrigin(),
    });
    c.set("verifiedUserDid", userDid);
    // Enrich the active request span (started by the otel middleware, which
    // runs earlier in the chain) with the verified user. Defensive: no-op if
    // no span/provider is active.
    trace.getActiveSpan()?.setAttribute("user.did", userDid);
    return undefined;
  } catch (error) {
    return describeFailure(error);
  }
}

/** Logs `message` about `c`'s request, with where it came from. */
function warn(
  c: Context<AppBindings>,
  message: string,
  error?: string,
): void {
  c.get("logger").warn(
    {
      path: c.req.path,
      method: c.req.method,
      origin: c.req.header("Origin"),
      userAgent: c.req.header("User-Agent"),
      error,
    },
    message,
  );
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
    const failure = await verifyProof(c);
    if (failure !== undefined) {
      warn(c, "Rejected unauthenticated first-party HTTP request", failure);
      return c.json(
        options.code === undefined
          ? { error: "Unauthorized" }
          : { error: "Unauthorized", code: options.code },
        401,
      );
    }
    // TODO(auth): Check that the verified DID is authorized for this
    // privileged route before continuing. Authorization is per-route because
    // it depends on the resource: see lib/space-authority.ts, where the
    // ingest control plane resolves the verified DID against the target
    // space's ACL. Routes that spend server-held authority (agent-tools,
    // sandbox, image, voice, link-preview, LLM) still have no such check.
    await next();
  };
}

/**
 * Admit every request, verifying the first-party proof of a request that
 * carries one, as {@link requireFirstPartyHttpAuth} does. A request without a
 * valid proof is logged with where it came from, and so is a signed request
 * that a page on another origin sent, so that the callers that
 * still send such requests can be found and changed before the route
 * requires a proof and refuses other origins.
 */
export function reportFirstPartyHttpAuth(): MiddlewareHandler<AppBindings> {
  return async (c, next) => {
    const failure = await verifyProof(c);
    const origin = c.req.header("Origin");
    if (failure !== undefined) {
      warn(
        c,
        "Admitted first-party HTTP request without a valid proof",
        failure,
      );
    } else if (origin !== undefined && origin !== publicOrigin().origin) {
      warn(c, "Admitted first-party HTTP request from another origin");
    }
    await next();
  };
}
