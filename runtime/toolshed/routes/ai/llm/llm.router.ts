import { cors } from "@hono/hono/cors";
import { isLoopbackHostname } from "@commonfabric/runner/space-host";
import { FIRST_PARTY_HTTP_AUTH_HEADERS } from "@commonfabric/runner/toolshed-http-auth";

import { createLLMHandlers, type LLMHandlerDeps } from "./llm.handlers.ts";
import * as routes from "./llm.routes.ts";
import { createRouter } from "@/lib/create-app.ts";
import { requireFirstPartyHttpAuth } from "@/middlewares/first-party-http-auth.ts";

/**
 * `origin` if it is the origin of a page served from the caller's loopback
 * interface, such as a local Loom or a local development shell; otherwise
 * `undefined`, which leaves the response without an
 * `Access-Control-Allow-Origin` header.
 */
function loopbackOrigin(origin: string): string | undefined {
  const url = URL.parse(origin);
  return url?.origin === origin && isLoopbackHostname(url.hostname)
    ? origin
    : undefined;
}

/**
 * Builds the LLM routes over the given models and response cache. The model
 * list is public. A model call spends the server's provider credentials, so
 * it requires a first-party proof, which names the key that made the call.
 * Of other origins, only pages on this machine's loopback interface may make
 * one, so that a remote website cannot have its visitors' browsers make model
 * calls with keys of its own.
 */
export function createLLMRouter(deps: LLMHandlerDeps) {
  const handlers = createLLMHandlers(deps);
  const router = createRouter();

  router.use(
    routes.getModels.path,
    cors({
      origin: "*",
      allowMethods: ["GET", "OPTIONS"],
      allowHeaders: ["Content-Type"],
      maxAge: 3600,
    }),
  );
  // A cross-origin call carrying proof headers preflights. The `cors()` here
  // answers the preflight, before the proof check, and grants it only to a
  // loopback origin; any other origin's preflight gets no
  // `Access-Control-Allow-Origin`, so the browser sends nothing.
  for (const route of [routes.generateText, routes.generateObject]) {
    router.use(
      route.path,
      cors({
        origin: loopbackOrigin,
        allowMethods: ["POST", "OPTIONS"],
        allowHeaders: [
          "Content-Type",
          ...Object.values(FIRST_PARTY_HTTP_AUTH_HEADERS),
        ],
        exposeHeaders: ["x-cf-llm-trace-id"],
        maxAge: 3600,
      }),
      requireFirstPartyHttpAuth(),
    );
  }

  return router
    .openapi(routes.getModels, handlers.getModels)
    .openapi(routes.generateText, handlers.generateText)
    .openapi(routes.generateObject, handlers.generateObject);
}
