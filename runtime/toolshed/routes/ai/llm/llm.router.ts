import { cors } from "@hono/hono/cors";
import { FIRST_PARTY_HTTP_AUTH_HEADERS } from "@commonfabric/runner/toolshed-http-auth";

import { createLLMHandlers, type LLMHandlerDeps } from "./llm.handlers.ts";
import * as routes from "./llm.routes.ts";
import { createRouter } from "@/lib/create-app.ts";
import { reportFirstPartyHttpAuth } from "@/middlewares/first-party-http-auth.ts";

/**
 * Builds the LLM routes over the given models and response cache. The model
 * list is public. A model call spends the server's provider credentials. Its
 * first-party proof, which names the key that made the call, is verified when
 * the call carries one, and a call without a valid proof is logged and
 * answered, until every caller signs its calls.
 */
export function createLLMRouter(deps: LLMHandlerDeps) {
  const handlers = createLLMHandlers(deps);
  const router = createRouter();

  router.use(
    "/api/ai/llm/*",
    cors({
      origin: "*",
      allowMethods: ["GET", "POST", "PUT", "DELETE", "OPTIONS"],
      allowHeaders: [
        "Content-Type",
        "Authorization",
        ...Object.values(FIRST_PARTY_HTTP_AUTH_HEADERS),
      ],
      exposeHeaders: ["Content-Length", "X-Disk-Cache", "x-cf-llm-trace-id"],
      maxAge: 3600,
      credentials: true,
    }),
  );
  router.on("POST", "/api/ai/llm/*", reportFirstPartyHttpAuth());

  return router
    .openapi(routes.getModels, handlers.getModels)
    .openapi(routes.generateText, handlers.generateText)
    .openapi(routes.generateObject, handlers.generateObject);
}
