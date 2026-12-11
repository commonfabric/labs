import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import { signFirstPartyHttpRequest } from "@commonfabric/runner/toolshed-http-auth";
import { describe, it } from "@commonfabric/test-support/test";
import { pino } from "pino";

import { requireFirstPartyHttpAuth } from "./first-party-http-auth.ts";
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
  });
});
