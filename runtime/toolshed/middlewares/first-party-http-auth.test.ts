import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import { signFirstPartyHttpRequest } from "@commonfabric/runner/toolshed-http-auth";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { pino } from "pino";

import { requireFirstPartyHttpAuth } from "./first-party-http-auth.ts";
import env from "@/env.ts";
import { createRouter } from "@/lib/create-app.ts";
import { firstPartyRequest } from "@/test/support/first-party-request.ts";

const caller = await Identity.fromPassphrase("first-party http auth");
const body = JSON.stringify({ messages: [] });

/**
 * A router that answers `POST /call` behind `requireFirstPartyHttpAuth()`
 * with the DID it verified, and the lines it logged.
 */
function routed() {
  const logged: string[] = [];
  const logger = pino({}, { write: (line: string) => logged.push(line) });
  const router = createRouter();
  router.use("*", async (c, next) => {
    c.set("logger", logger);
    await next();
  });
  router.post(
    "/call",
    requireFirstPartyHttpAuth(),
    (c) => c.text(c.get("verifiedUserDid") ?? ""),
  );
  return { router, logged };
}

/** A logged line whose message is `message`, from `origin`. */
function line(message: string, origin: string) {
  const field = (name: string, value: string) =>
    `(?=.*"${name}":"${value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}")`;
  return expect.stringMatching(
    new RegExp(field("msg", message) + field("origin", origin)),
  );
}

describe("first-party-http-auth", () => {
  describe("requireFirstPartyHttpAuth", () => {
    it("admits a signed call with the DID that signed it", async () => {
      const { router, logged } = routed();
      const response = await firstPartyRequest(router, "/call", {
        method: "POST",
        body,
        by: caller,
      });

      expect(response.status).toBe(200);
      expect(await response.text()).toBe(caller.did());
      expect(logged).toEqual([]);
    });

    it("refuses with 401 an unsigned call, logging its origin", async () => {
      const { router, logged } = routed();
      const response = await router.request("/call", {
        method: "POST",
        headers: { Origin: "https://elsewhere.example" },
        body,
      });

      expect(response.status).toBe(401);
      expect(await response.json()).toEqual({ error: "Unauthorized" });
      expect(logged).toEqual([
        line(
          "Rejected unauthenticated first-party HTTP request",
          "https://elsewhere.example",
        ),
      ]);
    });

    it("refuses with 401 a call whose proof was made for another body", async () => {
      const { router } = routed();
      const response = await router.request("/call", {
        method: "POST",
        headers: await signFirstPartyHttpRequest({
          url: new URL("/call", "http://localhost"),
          method: "POST",
          body: JSON.stringify({ messages: ["other"] }),
          signer: caller,
        }),
        body,
      });

      expect(response.status).toBe(401);
      expect(await response.json()).toEqual({ error: "Unauthorized" });
    });

    describe("with the toolshed reached at named origins", () => {
      const origins = {
        API_URL: "https://public.example",
        API_INTERNAL_URL: "http://internal.example:8007",
        SANDBOX_TOOLSHED_URL: "http://sandbox.example:8000",
      };
      let previous: Pick<typeof env, keyof typeof origins>;
      beforeEach(() => {
        previous = {
          API_URL: env.API_URL,
          API_INTERNAL_URL: env.API_INTERNAL_URL,
          SANDBOX_TOOLSHED_URL: env.SANDBOX_TOOLSHED_URL,
        };
        Object.assign(env, origins);
      });
      afterEach(() => {
        Object.assign(env, previous);
      });

      /** The status of a call sent to `sentTo` with a proof for `signedFor`. */
      async function status(sentTo: string, signedFor = sentTo) {
        const { router } = routed();
        const response = await router.request(new URL("/call", sentTo), {
          method: "POST",
          headers: await signFirstPartyHttpRequest({
            url: new URL("/call", signedFor),
            method: "POST",
            body,
            signer: caller,
          }),
          body,
        });
        return response.status;
      }

      it("admits a call to each origin's host, localhost, or an IP address, signed for it", async () => {
        for (
          const origin of [
            ...Object.values(origins),
            "http://localhost:8000",
            "http://127.0.0.1:8000",
          ]
        ) {
          expect(await status(origin)).toBe(200);
        }
      });

      it("admits a call to the internal listener signed for the public origin", async () => {
        expect(await status(origins.API_INTERNAL_URL, origins.API_URL)).toBe(
          200,
        );
      });

      it("refuses with 401 a call to another host, whatever its proof names", async () => {
        // A page on a domain that resolves to the toolshed's address sends
        // same-origin calls naming that domain, signed by a key the page made.

        const rebound = "http://rebound.example:8000";
        expect(await status(rebound)).toBe(401);
        expect(await status(rebound, origins.API_URL)).toBe(401);
      });
    });
  });
});
