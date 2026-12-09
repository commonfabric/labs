import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import { signFirstPartyHttpRequest } from "@commonfabric/runner/toolshed-http-auth";
import { describe, it } from "@commonfabric/test-support/test";
import type { MiddlewareHandler } from "@hono/hono";
import { pino } from "pino";

import {
  reportFirstPartyHttpAuth,
  requireFirstPartyHttpAuth,
} from "./first-party-http-auth.ts";
import env from "@/env.ts";
import { createRouter } from "@/lib/create-app.ts";
import type { AppBindings } from "@/lib/types.ts";
import { firstPartyRequest } from "@/test/support/first-party-request.ts";

const caller = await Identity.fromPassphrase("first-party http auth");
const body = JSON.stringify({ messages: [] });

/**
 * A router that answers `POST /call` behind `middleware` with the DID it
 * verified, or `none`, and the lines it logged.
 */
function routed(middleware: MiddlewareHandler<AppBindings>) {
  const logged: string[] = [];
  const logger = pino({}, { write: (line: string) => logged.push(line) });
  const router = createRouter();
  router.use("*", async (c, next) => {
    c.set("logger", logger);
    await next();
  });
  router.post(
    "/call",
    middleware,
    (c) => c.text(c.get("verifiedUserDid") ?? "none"),
  );
  return { router, logged };
}

/** A logged line whose message is `message`, from `origin` if given. */
function line(message: string, origin?: string) {
  const field = (name: string, value: string) =>
    `(?=.*"${name}":"${value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}")`;
  return expect.stringMatching(
    new RegExp(
      field("msg", message) +
        (origin === undefined ? "" : field("origin", origin)),
    ),
  );
}

/** `router`'s answer to a call whose proof was made for another body. */
async function alteredCall(router: ReturnType<typeof createRouter>) {
  return await router.request("/call", {
    method: "POST",
    headers: await signFirstPartyHttpRequest({
      url: new URL("/call", "http://localhost"),
      method: "POST",
      body: JSON.stringify({ messages: ["other"] }),
      signer: caller,
    }),
    body,
  });
}

describe("first-party-http-auth", () => {
  describe("requireFirstPartyHttpAuth", () => {
    it("admits a signed call with the DID that signed it", async () => {
      const { router, logged } = routed(requireFirstPartyHttpAuth());
      const response = await firstPartyRequest(router, "/call", {
        method: "POST",
        body,
        by: caller,
      });

      expect(response.status).toBe(200);
      expect(await response.text()).toBe(caller.did());
      expect(logged).toEqual([]);
    });

    it("refuses with 401 a call whose proof was made for another body", async () => {
      const { router, logged } = routed(requireFirstPartyHttpAuth());
      const response = await alteredCall(router);

      expect(response.status).toBe(401);
      expect(await response.json()).toEqual({ error: "Unauthorized" });
      expect(logged).toEqual([
        line("Rejected unauthenticated first-party HTTP request"),
      ]);
    });
  });

  describe("reportFirstPartyHttpAuth", () => {
    it("admits a signed call with the DID that signed it, logging nothing", async () => {
      const { router, logged } = routed(reportFirstPartyHttpAuth());
      const response = await firstPartyRequest(router, "/call", {
        method: "POST",
        body,
        by: caller,
      });

      expect(response.status).toBe(200);
      expect(await response.text()).toBe(caller.did());
      expect(logged).toEqual([]);
    });

    it("admits a signed call from the toolshed's own origin, logging nothing", async () => {
      const { router, logged } = routed(reportFirstPartyHttpAuth());
      const response = await firstPartyRequest(router, "/call", {
        method: "POST",
        headers: { Origin: new URL(env.API_URL).origin },
        body,
        by: caller,
      });

      expect(await response.text()).toBe(caller.did());
      expect(logged).toEqual([]);
    });

    it("admits a signed call from another origin with its DID, logging the origin", async () => {
      const { router, logged } = routed(reportFirstPartyHttpAuth());
      const response = await firstPartyRequest(router, "/call", {
        method: "POST",
        headers: { Origin: "https://elsewhere.example" },
        body,
        by: caller,
      });

      expect(response.status).toBe(200);
      expect(await response.text()).toBe(caller.did());
      expect(logged).toEqual([
        line(
          "Admitted first-party HTTP request from another origin",
          "https://elsewhere.example",
        ),
      ]);
    });

    it("admits an unsigned call with no DID, logging where it came from", async () => {
      const { router, logged } = routed(reportFirstPartyHttpAuth());
      const response = await router.request("/call", {
        method: "POST",
        headers: { Origin: "https://elsewhere.example" },
        body,
      });

      expect(response.status).toBe(200);
      expect(await response.text()).toBe("none");
      expect(logged).toEqual([
        line(
          "Admitted first-party HTTP request without a valid proof",
          "https://elsewhere.example",
        ),
      ]);
    });

    it("admits a call whose proof was made for another body with no DID, logging it", async () => {
      const { router, logged } = routed(reportFirstPartyHttpAuth());
      const response = await alteredCall(router);

      expect(response.status).toBe(200);
      expect(await response.text()).toBe("none");
      expect(logged).toEqual([
        line("Admitted first-party HTTP request without a valid proof"),
      ]);
    });
  });
});
