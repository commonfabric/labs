/**
 * Design spec: docs/specs/webhook-ingress/README.md
 *
 * Creating, listing, and deleting webhooks takes a first-party request proof
 * and a write grant on the space each named cell is in. Delivery takes the
 * webhook's bearer secret.
 */

import type { Context } from "@hono/hono";
import { bodyLimit } from "@hono/hono/body-limit";
import { cors } from "@hono/hono/cors";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import type { Runtime } from "@commonfabric/runner";
import env from "@/env.ts";
import { createRouter } from "@/lib/create-app.ts";
import {
  authorizeSpaceWriter,
  NOT_WRITER_MESSAGE,
  type SpaceAuthorityDeps,
} from "@/lib/space-authority.ts";
import type { AppBindings, AppRouteHandler } from "@/lib/types.ts";
import { requireFirstPartyHttpAuth } from "@/middlewares/first-party-http-auth.ts";
import * as routes from "./webhooks.routes.ts";
import {
  addToServiceIndex,
  deleteRegistration,
  extractSpaceFromCellLink,
  generateWebhookId,
  generateWebhookSecret,
  getRegistration,
  getServiceIndex,
  removeFromServiceIndex,
  saveRegistration,
  sendToStream,
  verifyWebhookSecret,
  writeConfidentialConfig,
} from "./webhooks.utils.ts";

const DUMMY_HASH = "0".repeat(64);

/** What the webhook handlers reach outside the request. */
export interface WebhookHandlerDeps {
  /**
   * The runtime that holds the registrations and the cells they target. A
   * function, because the server assigns its runtime after the module graph
   * loads.
   */
  runtime: () => Runtime;

  /** What a check of a caller against a space's ACL reads, for the same reason a function. */
  authority: () => SpaceAuthorityDeps;
}

/** The webhook route handlers, over `deps`. */
export function createWebhookHandlers(deps: WebhookHandlerDeps) {
  /**
   * Helper for the handlers, which returns whether `did` may write each of
   * `spaces`, logging why not. The server's own principals, which the memory
   * server lets write every space, are refused: a webhook is made for a
   * person.
   *
   * @throws Error where a space's ACL could not be read, which decides
   *   nothing about `did`.
   */
  const mayWrite = async (
    logger: AppBindings["Variables"]["logger"],
    did: string,
    ...spaces: string[]
  ): Promise<boolean> => {
    const authority = deps.authority();
    const deny = (space: string, detail: string) => {
      logger.warn({ space, did, detail }, "Webhook refused");
      return false;
    };
    for (const space of new Set(spaces)) {
      if (
        did === authority.operatorDid || authority.serviceDids.includes(did)
      ) {
        return deny(space, "a server principal");
      }
      const decision = await authorizeSpaceWriter(authority, space, did);
      if (decision.ok) continue;
      if (decision.kind === "acl-unreadable") {
        throw new Error(decision.logDetail);
      }
      return deny(space, decision.logDetail);
    }
    return true;
  };

  /**
   * Helper for the admin handlers, which returns the DID the request's proof
   * names.
   *
   * @throws Error for a request no proof check admitted.
   */
  const callerOf = (c: Context<AppBindings>): string => {
    const callerDid = c.get("verifiedUserDid");
    if (callerDid === undefined) {
      throw new Error("A webhook route was reached without a proof check.");
    }
    return callerDid;
  };

  const create: AppRouteHandler<routes.CreateRoute> = async (c) => {
    const logger = c.get("logger");
    const creator = callerOf(c);

    try {
      const {
        name,
        cellLink,
        confidentialCellLink,
      } = c.req.valid("json");

      // Validate cellLink format and extract space
      let space: string;
      try {
        space = extractSpaceFromCellLink(cellLink);
      } catch {
        return c.json({ error: "Invalid cellLink format" }, 400);
      }

      // Validate confidentialCellLink format
      let configSpace: string;
      try {
        configSpace = extractSpaceFromCellLink(confidentialCellLink);
      } catch {
        return c.json({ error: "Invalid confidentialCellLink format" }, 400);
      }

      if (!await mayWrite(logger, creator, space, configSpace)) {
        return c.json({ error: NOT_WRITER_MESSAGE }, 403);
      }

      const id = generateWebhookId();
      const { secret, hashPromise } = generateWebhookSecret();
      const secretHash = await hashPromise;

      // Write URL+secret to the pattern's config cell FIRST.
      // If this fails, no registration is persisted (no orphaned webhook).
      const url = `${env.API_URL}/api/webhooks/${id}`;
      const written = await writeConfidentialConfig(
        deps.runtime(),
        confidentialCellLink,
        url,
        secret,
      );
      if (!written) {
        logger.warn(
          { space: configSpace, creator },
          "Webhook config cell links out of its space",
        );
        return c.json({
          error: "The confidential config cell links out of its space.",
        }, 403);
      }

      const registration = {
        id,
        name,
        cellLink,
        secretHash,
        createdBy: space,
        creator,
        createdAt: new Date().toISOString(),
        enabled: true,
      };

      // Store registration in toolshed's service space
      await saveRegistration(deps.runtime(), registration);

      // Update the per-space index. If this fails the webhook is functional
      // (config written, registration stored) — just not discoverable via list.
      try {
        await addToServiceIndex(deps.runtime(), space, id);
      } catch (indexError) {
        logger.warn(
          { id, space, error: indexError },
          "Webhook created but failed to update service index",
        );
      }

      logger.info({ id, name, space }, "Webhook created");

      return c.json({ id, name }, 200);
    } catch (error) {
      const msg = describeFailure(error);
      const stack = error instanceof Error ? error.stack : undefined;
      logger.error({ error: msg, stack }, "Failed to create webhook");
      return c.json({ error: "Failed to create webhook" }, 500);
    }
  };

  const ingest: AppRouteHandler<routes.IngestRoute> = async (c) => {
    const logger = c.get("logger");
    const { id } = c.req.param();

    // Extract bearer token FIRST (before any storage lookup)
    const authHeader = c.req.header("Authorization");
    if (!authHeader?.startsWith("Bearer ")) {
      return c.json({ error: "Invalid request" }, 401);
    }
    const token = authHeader.slice(7);

    // Look up registration from shared storage. Storage errors must not be
    // swallowed — they should 502, not masquerade as 401.
    let registration: Awaited<ReturnType<typeof getRegistration>>;
    try {
      registration = await getRegistration(deps.runtime(), id);
    } catch (error) {
      logger.error(
        { error, id },
        "Storage error looking up webhook registration",
      );
      return c.json({ error: "Failed to process webhook" }, 502);
    }

    if (!registration || !registration.enabled) {
      // Match the real verification path to prevent timing oracle on missing
      // webhooks
      await verifyWebhookSecret(token, DUMMY_HASH);
      return c.json({ error: "Invalid request" }, 401);
    }

    // Verify bearer token
    const valid = await verifyWebhookSecret(token, registration.secretHash);
    if (!valid) {
      return c.json({ error: "Invalid request" }, 401);
    }

    // The sender holds the secret, so a distinct answer tells it nothing it
    // could not learn by asking the webhook's owner.
    if (registration.creator === undefined) {
      logger.warn({ id }, "Webhook refused: it names no creator");
      return c.json({
        error: "The webhook does not name its creator. Create it again.",
      }, 403);
    }
    let admitted: boolean;
    try {
      admitted = await mayWrite(
        logger,
        registration.creator,
        registration.createdBy,
      );
    } catch (error) {
      logger.error({ error, id }, "Could not check a webhook's creator");
      return c.json({ error: "Failed to process webhook" }, 502);
    }
    if (!admitted) {
      return c.json({
        error: "The webhook's creator may no longer write its space.",
      }, 403);
    }

    let payload: unknown;
    try {
      payload = await c.req.json();
    } catch {
      return c.json({ error: "Invalid JSON payload" }, 400);
    }

    try {
      await sendToStream(deps.runtime(), registration.cellLink, payload);
      logger.info({ id }, "Webhook payload received");
      return c.json({ received: true }, 200);
    } catch (error) {
      logger.error({ error, id }, "Failed to write webhook payload to cell");
      return c.json({ error: "Failed to write payload" }, 502);
    }
  };

  const list: AppRouteHandler<routes.ListRoute> = async (c) => {
    const logger = c.get("logger");
    const space = c.req.query("space");

    if (!space) {
      return c.json({ error: "Missing required query parameter: space" }, 400);
    }

    try {
      if (!await mayWrite(logger, callerOf(c), space)) {
        return c.json({ error: NOT_WRITER_MESSAGE }, 403);
      }

      // Read per-space index to get webhook IDs
      const webhookIds = await getServiceIndex(deps.runtime(), space);

      // Fetch each registration and strip secretHash
      const registrations = await Promise.all(
        webhookIds.map((webhookId) =>
          getRegistration(deps.runtime(), webhookId)
        ),
      );
      const webhooks = registrations
        .filter((reg): reg is NonNullable<typeof reg> => reg !== null)
        .map(({ secretHash: _, ...rest }) => rest);

      return c.json({ webhooks }, 200);
    } catch (error) {
      logger.error({ error }, "Failed to list webhooks");
      return c.json({ error: "Failed to list webhooks" }, 500);
    }
  };

  const remove: AppRouteHandler<routes.RemoveRoute> = async (c) => {
    const logger = c.get("logger");
    const { id } = c.req.param();

    try {
      const registration = await getRegistration(deps.runtime(), id);

      // One answer for a webhook that does not exist and one the caller may
      // not delete, so that the answer does not say which ids exist.
      if (
        !registration ||
        !await mayWrite(logger, callerOf(c), registration.createdBy)
      ) {
        return c.json({ error: "Webhook not found" }, 404);
      }

      // Deactivate the webhook first so it can't accept payloads,
      // then clean up the index. A ghost index entry is harmless;
      // a ghost active webhook is not.
      await deleteRegistration(deps.runtime(), id);

      // Try to clean up the service index, but don't fail if cellLink is
      // corrupted
      try {
        const indexSpace = extractSpaceFromCellLink(registration.cellLink);
        await removeFromServiceIndex(deps.runtime(), indexSpace, id);
      } catch {
        logger.warn(
          { id },
          "Could not derive space from cellLink; index entry may be orphaned",
        );
      }

      logger.info({ id }, "Webhook deleted");

      return c.json({ deleted: true }, 200);
    } catch (error) {
      logger.error({ error, id }, "Failed to delete webhook");
      return c.json({ error: "Failed to delete webhook" }, 500);
    }
  };

  return { create, ingest, list, remove };
}

/** The webhook router, over `deps`. */
export function createWebhooksRouter(deps: WebhookHandlerDeps) {
  const handlers = createWebhookHandlers(deps);
  const router = createRouter();
  // `/api/webhooks/*` also matches `/api/webhooks` itself. The body limit
  // comes first, since the proof check reads the whole body to hash it.
  router.use(
    "/api/webhooks/*",
    bodyLimit({
      maxSize: 1_000_000,
      onError: (c) => c.json({ error: "Payload too large (max 1MB)" }, 413),
    }),
  );
  // Create and list, and delete, which shares its path with delivery. A
  // proof from any key is valid, so these answer no cross-origin request:
  // the proof check refuses a preflight to `/api/webhooks`, and the
  // delivery CORS below allows a preflight to a webhook's path POST alone.
  router.use("/api/webhooks", requireFirstPartyHttpAuth());
  router.on("DELETE", "/api/webhooks/:id", requireFirstPartyHttpAuth());
  // Delivery, from any origin.
  router.use(
    "/api/webhooks/:id",
    cors({
      origin: "*",
      allowMethods: ["POST"],
      allowHeaders: ["Content-Type", "Authorization"],
      exposeHeaders: ["Content-Length"],
      maxAge: 3600,
    }),
  );
  return router
    .openapi(routes.create, handlers.create)
    .openapi(routes.ingest, handlers.ingest)
    .openapi(routes.list, handlers.list)
    .openapi(routes.remove, handlers.remove);
}
