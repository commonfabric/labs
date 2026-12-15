/**
 * The routes that take a first-party proof, on the toolshed app as `app.ts`
 * composes it. Which `cors()` a request reaches turns on the order the app
 * mounts its routers, so a router alone does not show what a browser gets.
 */

import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import {
  FIRST_PARTY_HTTP_AUTH_HEADERS,
  signFirstPartyHttpRequest,
} from "@commonfabric/runner/toolshed-http-auth";
import { describe, it } from "@commonfabric/test-support/test";

import app from "@/app.ts";
import env from "@/env.ts";

if (env.ENV !== "test") {
  throw new Error("ENV must be 'test'");
}

const signer = await Identity.fromPassphrase("first-party routes");

/** The app's answer to a preflight from `origin` for a signed POST to `path`. */
async function preflight(path: string, origin: string) {
  const response = await app.request(path, {
    method: "OPTIONS",
    headers: {
      Origin: origin,
      "Access-Control-Request-Method": "POST",
      "Access-Control-Request-Headers": FIRST_PARTY_HTTP_AUTH_HEADERS.proof,
    },
  });
  await response.text();
  return response;
}

describe("first-party routes", () => {
  for (
    const [method, path] of [
      ["POST", "/api/agent-tools/web-read"],
      ["POST", "/api/agent-tools/web-search"],
      ["GET", "/api/ai/img"],
      ["POST", "/api/ai/img"],
      ["POST", "/api/ai/voice/transcribe"],
      ["GET", "/api/link-preview/x"],
      ["POST", "/api/sandbox/exec"],
      ["GET", "/api/webhooks"],
      ["POST", "/api/webhooks"],
    ] as const
  ) {
    it(`refuses the preflight of a cross-origin ${method} with proof headers to ${path}, with no CORS headers`, async () => {
      const response = await app.request(path, {
        method: "OPTIONS",
        headers: {
          Origin: "https://elsewhere.example",
          "Access-Control-Request-Method": method,
          "Access-Control-Request-Headers": FIRST_PARTY_HTTP_AUTH_HEADERS.proof,
        },
      });
      await response.text();

      expect(response.status).toBe(401);
      expect(response.headers.get("Access-Control-Allow-Origin")).toBe(null);
      expect(response.headers.get("Access-Control-Allow-Headers")).toBe(null);
    });
  }

  it("allows only delivery in the preflight of a cross-origin DELETE with proof headers to a webhook's path", async () => {
    const response = await app.request("/api/webhooks/wh_1", {
      method: "OPTIONS",
      headers: {
        Origin: "https://elsewhere.example",
        "Access-Control-Request-Method": "DELETE",
        "Access-Control-Request-Headers": FIRST_PARTY_HTTP_AUTH_HEADERS.proof,
      },
    });
    await response.text();

    expect(response.headers.get("Access-Control-Allow-Methods")).toBe("POST");
    expect(response.headers.get("Access-Control-Allow-Headers")).not.toContain(
      FIRST_PARTY_HTTP_AUTH_HEADERS.proof,
    );
  });

  describe("a model call", () => {
    // Each call names no model the server has, so a call the proof check
    // admits gets the handler's 400, where a refused one gets 401.

    const body = JSON.stringify({
      model: "no-such-model",
      messages: [{ role: "user", content: "hi" }],
      schema: { type: "object" },
    });

    for (const path of ["/api/ai/llm", "/api/ai/llm/generateObject"]) {
      it(`is refused with 401 without a proof, at ${path}`, async () => {
        const response = await app.request(path, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body,
        });

        expect(response.status).toBe(401);
        expect(await response.json()).toEqual({ error: "Unauthorized" });
      });

      it(`is admitted with a proof, at ${path}`, async () => {
        const response = await app.request(path, {
          method: "POST",
          headers: await signFirstPartyHttpRequest({
            url: new URL(path, env.API_URL),
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body,
            signer,
          }),
          body,
        });
        await response.text();

        expect(response.status).toBe(400);
      });

      for (
        const origin of [
          "http://localhost:9900",
          "http://127.0.0.1:5173",
          "http://[::1]:8000",
        ]
      ) {
        it(`grants a preflight from the loopback origin ${origin} the proof headers, at ${path}`, async () => {
          const response = await preflight(path, origin);

          expect(response.headers.get("Access-Control-Allow-Origin")).toBe(
            origin,
          );
          expect(response.headers.get("Access-Control-Allow-Headers"))
            .toContain(FIRST_PARTY_HTTP_AUTH_HEADERS.proof);
        });
      }

      for (
        const origin of [
          "https://elsewhere.example",
          "http://localhost.elsewhere.example",
          "null",
          "capacitor://localhost",
          "http://user@localhost",
        ]
      ) {
        it(`grants no preflight from the origin ${origin}, at ${path}`, async () => {
          const response = await preflight(path, origin);

          expect(response.headers.get("Access-Control-Allow-Origin")).toBe(
            null,
          );
        });
      }

      it(`answers a signed call from another origin with no CORS grant, at ${path}`, async () => {
        const headers = await signFirstPartyHttpRequest({
          url: new URL(path, env.API_URL),
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body,
          signer,
        });
        headers.set("Origin", "https://elsewhere.example");
        const response = await app.request(path, {
          method: "POST",
          headers,
          body,
        });
        await response.text();

        expect(response.headers.get("Access-Control-Allow-Origin")).toBe(null);
      });

      it(`admits a signed call from a loopback origin, exposing its trace header, at ${path}`, async () => {
        const headers = await signFirstPartyHttpRequest({
          url: new URL(path, env.API_URL),
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body,
          signer,
        });
        headers.set("Origin", "http://localhost:9900");
        const response = await app.request(path, {
          method: "POST",
          headers,
          body,
        });
        await response.text();

        expect(response.status).toBe(400);
        expect(response.headers.get("Access-Control-Allow-Origin")).toBe(
          "http://localhost:9900",
        );
        expect(response.headers.get("Access-Control-Expose-Headers")).toContain(
          "x-cf-llm-trace-id",
        );
      });
    }
  });

  it("serves a page on any origin the model list, without a proof", async () => {
    const response = await app.request("/api/ai/llm/models", {
      headers: { Origin: "https://elsewhere.example" },
    });
    await response.text();

    expect(response.status).toBe(200);
    expect(response.headers.get("Access-Control-Allow-Origin")).toBe("*");
  });

  it("serves a page on any origin the files under `/static/`", async () => {
    const response = await app.request("/static/missing", {
      headers: { Origin: "https://elsewhere.example" },
    });
    await response.text();

    expect(response.headers.get("Access-Control-Allow-Origin")).toBe("*");
  });

  describe("a request sent to another address than its proof names", () => {
    /** The status of a link preview signed for `origin` and sent elsewhere. */
    async function statusFor(origin: string): Promise<number> {
      const path = "/api/link-preview/not-a-url";
      const response = await app.request(`http://127.0.0.1:1${path}`, {
        headers: await signFirstPartyHttpRequest({
          url: new URL(path, origin),
          method: "GET",
          signer,
        }),
      });
      await response.text();
      return response.status;
    }

    it("is admitted when the proof names the server's public origin", async () => {
      expect(await statusFor(env.API_URL)).toBe(400);
    });

    it("is refused when the proof names another server", async () => {
      expect(await statusFor("https://elsewhere.example")).toBe(401);
    });
  });
});
