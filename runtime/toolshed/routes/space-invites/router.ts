/** Signed invitation HTTP boundary with bounded, strictly validated request bodies. */
import { bodyLimit } from "@hono/hono/body-limit";
import { cors } from "@hono/hono/cors";
import { z } from "@hono/zod-openapi";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import {
  INVITE_ACCESS,
  normalizeInviteHost,
  SPACE_INVITE_CAPABILITY,
  SpaceInviteError,
} from "@commonfabric/memory/space-invites";
import type { Server } from "@commonfabric/memory/v2/server";
import { verifyFirstPartyHttpRequest } from "@commonfabric/runner/toolshed-http-auth";
import { createRouter } from "@/lib/create-app.ts";
import { isValidSpaceDid } from "@/lib/space-authority.ts";
import { createRateLimiter, rateLimit } from "@/middlewares/rate-limit.ts";

const BASE = "/api/spaces/:space/invites";
const inviteId = z.string().regex(/^[A-Za-z0-9_-]{22,64}$/);
const secret = z.string().regex(/^[A-Za-z0-9_-]{43}$/);
const schemas = {
  create: z.object({
    inviteId,
    codeVerifier: secret,
    access: z.enum(INVITE_ACCESS),
    ttlSeconds: z.number().int().min(1).max(
      SPACE_INVITE_CAPABILITY.maxTtlSeconds,
    ),
    maxUses: z.number().int().min(1).max(SPACE_INVITE_CAPABILITY.maxUses)
      .optional(),
    // The service judges the suggestion's values; the schema admits its shape.
    suggestedProfile: z.object({
      name: z.string(),
      picture: z.string().optional(),
    }).strict().optional(),
    // The service judges the names', the kind's and the addressee's values
    // too.
    spaceName: z.string().optional(),
    issuerName: z.string().optional(),
    spaceKind: z.string().optional(),
    addressee: z.object({
      principal: z.string(),
      profile: z.string(),
    }).strict().optional(),
  }).strict(),
  redeem: z.object({ inviteId, code: secret }).strict(),
  preview: z.object({ inviteId, code: secret }).strict(),
  revoke: z.object({ inviteId }).strict(),
  list: z.object({}).strict(),
  receipts: z.object({ inviteId: inviteId.optional() }).strict(),
};

// Every body fits in 4 KiB but a `create` carrying a suggested picture, which
// may add that picture's base64url text.
const BODY_LIMIT = 4096;
const CREATE_BODY_LIMIT = BODY_LIMIT +
  4 * Math.ceil(SPACE_INVITE_CAPABILITY.suggestedProfile.maxPictureBytes / 3);

/** Builds routes around the serving memory instance; tests supply a controlled clock. */
export function createSpaceInviteRouter(
  options: { server: Server; now?: () => number; host?: string },
) {
  const router = createRouter();
  const failures = new WeakMap<Error, {
    failureKind: string;
    operation: string;
  }>();
  router.onError((error, c) => {
    c.get("logger")?.error(
      failures.get(error) ??
        { failureKind: "unknown", operation: "middleware" },
      "Space invitation service failed",
    );
    return c.json({ code: "service-error" }, 500);
  });
  const now = options.now ?? Date.now;
  const configuredHost = options.host === undefined
    ? undefined
    : normalizeInviteHost(options.host);
  router.use(
    "/api/space-invites",
    cors({ origin: "*", allowMethods: ["GET", "OPTIONS"] }),
  );
  router.get("/api/space-invites", (c) => c.json(SPACE_INVITE_CAPABILITY));
  router.use(
    `${BASE}/*`,
    cors({
      origin: "*",
      allowMethods: ["POST", "OPTIONS"],
      allowHeaders: [
        "Content-Type",
        "CF-User-DID",
        "CF-Request-Auth",
        "CF-Request-Proof",
        "CF-Request-Body-SHA256",
      ],
    }),
  );
  const mutationLimiter = createRateLimiter({
    capacity: 60,
    refillPerSecond: 1,
  });
  const revocationLimiter = createRateLimiter({
    capacity: 30,
    refillPerSecond: 0.5,
  });
  for (
    const operation of [
      "create",
      "redeem",
      "preview",
      "revoke",
      "list",
      "receipts",
    ] as const
  ) {
    router.use(
      `${BASE}/${operation}`,
      bodyLimit({
        maxSize: operation === "create" ? CREATE_BODY_LIMIT : BODY_LIMIT,
        onError: (c) => c.json({ code: "invalid-request" }, 413),
      }),
    );
    router.use(
      `${BASE}/${operation}`,
      rateLimit(operation === "revoke" ? revocationLimiter : mutationLimiter, {
        code: "rate-limited",
      }),
    );
    router.post(`${BASE}/${operation}`, async (c) => {
      const time = now();
      let principal: string;
      try {
        principal = (await verifyFirstPartyHttpRequest({
          request: configuredHost === undefined ? c.req.raw : new Request(
            new URL(
              new URL(c.req.url).pathname + new URL(c.req.url).search,
              configuredHost,
            ),
            c.req.raw.clone(),
          ),
          nowSeconds: Math.floor(time / 1000),
          maxProofAgeSeconds: 300,
          futureSkewSeconds: 60,
        })).userDid;
      } catch (error) {
        // The audience is the configured public origin rather than the dialed
        // host, so a deployment carrying the wrong `API_URL` refuses every
        // correctly signed client. Name the authority the proof was checked
        // against; the proof, its signature, and the body stay out of the log.
        c.get("logger")?.warn(
          {
            path: c.req.path,
            method: c.req.method,
            // Production always passes the configured `API_URL` as the host; the
            // dialed origin is only for fixtures that build the router without one.
            authority: configuredHost ?? new URL(c.req.url).origin,
            error: describeFailure(error),
          },
          "Rejected unauthenticated first-party HTTP request",
        );
        return c.json({ code: "invalid-proof" }, 401);
      }
      const space = c.req.param("space");
      if (!isValidSpaceDid(space)) {
        return c.json({ code: "invalid-request" }, 400);
      }
      let body: unknown;
      try {
        body = await c.req.json();
      } catch {
        return c.json({ code: "invalid-request" }, 400);
      }
      try {
        const host = configuredHost ??
          normalizeInviteHost(new URL(c.req.url).origin);
        // Each branch carries the schema's exact inferred body type into the
        // service. Unknown fields, including a proposed recipient DID, fail.
        const envelope = { host, space, principal, now };
        switch (operation) {
          case "create":
            return c.json(
              await options.server.invite({
                ...envelope,
                operation,
                body: schemas.create.parse(body),
              }),
            );
          case "redeem":
            return c.json(
              await options.server.invite({
                ...envelope,
                operation,
                body: schemas.redeem.parse(body),
              }),
            );
          case "preview":
            return c.json(
              await options.server.invite({
                ...envelope,
                operation,
                body: schemas.preview.parse(body),
              }),
            );
          case "revoke":
            return c.json(
              await options.server.invite({
                ...envelope,
                operation,
                body: schemas.revoke.parse(body),
              }),
            );
          case "list":
            return c.json(
              await options.server.invite({
                ...envelope,
                operation,
                body: schemas.list.parse(body),
              }),
            );
          case "receipts":
            return c.json(
              await options.server.invite({
                ...envelope,
                operation,
                body: schemas.receipts.parse(body),
              }),
            );
        }
      } catch (error) {
        if (error instanceof z.ZodError) {
          return c.json({ code: "invalid-request" }, 400);
        }
        if (error instanceof SpaceInviteError) {
          return c.json(
            { code: error.code },
            error.code === "not-owner" || error.code === "not-addressee"
              ? 403
              : error.code === "space-deleted"
              ? 410
              : error.code === "invalid-request" ||
                  error.code === "invalid-host"
              ? 400
              : 409,
          );
        }
        // Error names can contain request data. Only known classifications
        // cross into diagnostics; the original error is not retained.
        const name = error instanceof Error ? error.name : "";
        const failureKind =
          ["SqliteError", "TypeError", "RangeError", "SyntaxError", "Error"]
              .includes(name)
            ? name
            : "unknown";
        const sanitized = new Error("Space invitation service failed");
        failures.set(sanitized, { failureKind, operation });
        throw sanitized;
      }
    });
  }
  return router;
}
