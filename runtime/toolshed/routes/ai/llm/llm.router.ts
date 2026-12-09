import { cors } from "@hono/hono/cors";

import { createLLMHandlers, type LLMHandlerDeps } from "./llm.handlers.ts";
import * as routes from "./llm.routes.ts";
import { createRouter } from "@/lib/create-app.ts";
import { requireFirstPartyHttpAuth } from "@/middlewares/first-party-http-auth.ts";

/**
 * Builds the LLM routes over the given models and response cache. The model
 * list is public. A model call spends the server's provider credentials. It
 * requires a first-party proof, which names the key that made the call, and
 * allows no cross-origin request, so that a web page cannot make a key of its
 * own and sign with it.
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
  router.on(["POST", "OPTIONS"], "/api/ai/llm/*", requireFirstPartyHttpAuth());

  return router
    .openapi(routes.getModels, handlers.getModels)
    .openapi(routes.generateText, handlers.generateText)
    .openapi(routes.generateObject, handlers.generateObject);
}
