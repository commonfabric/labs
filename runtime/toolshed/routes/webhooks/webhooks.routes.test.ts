/**
 * Smoke tests: confirm each route is mounted and its first-line validation
 * returns a sensible error. These deliberately hit only the fast-fail paths
 * (bad input / missing auth) that reject *before* any runtime/storage access,
 * so they need no runtime fixture. End-to-end delivery is covered separately.
 * A request to a route that takes a first-party proof carries one, so that
 * the validation behind the proof check is reached.
 *
 * Driven through the real `app`, to show the router `webhooks.index.ts` builds
 * is mounted. The handlers against a real runtime are tested in
 * webhooks.handlers.test.ts.
 */

import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import { signFirstPartyHttpRequest } from "@commonfabric/runner/toolshed-http-auth";
import { describe, it } from "@commonfabric/test-support/test";
import app from "@/app.ts";
import env from "@/env.ts";

if (env.ENV !== "test") {
  throw new Error("ENV must be 'test'");
}

const signer = await Identity.fromPassphrase("webhook routes");

/** Sends a request to `path` on the app, with a proof `signer` made. */
const signed = async (
  path: string,
  init: { method: string; body?: string },
) =>
  app.request(path, {
    ...init,
    headers: await signFirstPartyHttpRequest({
      url: new URL(path, env.API_URL),
      method: init.method,
      headers: init.body === undefined
        ? {}
        : { "Content-Type": "application/json" },
      body: init.body,
      signer,
    }),
  });

describe("Webhook routes (smoke: wired up + error paths)", () => {
  it("POST /api/webhooks rejects an invalid cellLink with 400", async () => {
    const res = await signed("/api/webhooks", {
      method: "POST",
      body: JSON.stringify({
        name: "x",
        cellLink: "not-a-cell-link",
        confidentialCellLink: "fcl1:{}",
      }),
    });
    expect(res.status).toBe(400);
  });

  it("POST /api/webhooks rejects a malformed body with 422", async () => {
    const res = await signed("/api/webhooks", {
      method: "POST",
      // Missing `cellLink` and `confidentialCellLink` -> schema validation.
      body: JSON.stringify({ name: "x" }),
    });
    expect(res.status).toBe(422);
  });

  it("POST /api/webhooks/:id without a bearer token is 401", async () => {
    const res = await app.request("/api/webhooks/wh_nope", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ any: "payload" }),
    });
    expect(res.status).toBe(401);
  });

  it("GET /api/webhooks without a space is rejected (422)", async () => {
    const res = await signed("/api/webhooks", { method: "GET" });
    expect(res.status).toBe(422);
  });

  it("DELETE /api/webhooks/:id without a request proof is 401", async () => {
    const res = await app.request("/api/webhooks/wh_nope", {
      method: "DELETE",
    });
    expect(res.status).toBe(401);
  });
});
