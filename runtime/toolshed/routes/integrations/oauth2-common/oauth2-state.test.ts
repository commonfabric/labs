import { expect } from "@std/expect";
import { fromBase64url } from "@commonfabric/bytes/base64url";
import { Identity } from "@commonfabric/identity";
import { beforeEach, describe, it } from "@commonfabric/test-support/test";

import {
  type OAuthState,
  oauthStateKey,
  openOAuthState,
  sealOAuthState,
} from "./oauth2-state.ts";

const NOW = 1_800_000_000_000;

const STATE: OAuthState = {
  authCellId: '{"id":"of:abc","space":"did:key:z6Mkexample"}',
  codeVerifier: "verifier-that-must-stay-secret",
  scopes: ["read", "write"],
  callerDid: "did:key:z6Mkcaller",
  browserNonce: "nonce-that-must-stay-secret",
  expiresAt: NOW + 1000,
};

describe("oauth2-state", () => {
  let key: CryptoKey;

  beforeEach(async () => {
    key = await oauthStateKey(await Identity.fromPassphrase("oauth2-state"));
  });

  it("returns the sealed state on opening it for the same provider", async () => {
    const sealed = await sealOAuthState(key, "acme", STATE);

    expect(await openOAuthState(key, "acme", sealed, NOW)).toEqual(STATE);
  });

  it("returns a sealed state that shows none of its fields", async () => {
    const sealed = await sealOAuthState(key, "acme", STATE);
    const text = new TextDecoder().decode(fromBase64url(sealed));

    for (
      const field of [
        STATE.codeVerifier,
        STATE.callerDid,
        STATE.browserNonce,
        "of:abc",
      ]
    ) {
      expect(sealed).not.toContain(field);
      expect(text).not.toContain(field);
    }
  });

  it("derives the same key from the same identity", async () => {
    const again = await oauthStateKey(
      await Identity.fromPassphrase("oauth2-state"),
    );
    const sealed = await sealOAuthState(key, "acme", STATE);

    expect(await openOAuthState(again, "acme", sealed, NOW)).toEqual(STATE);
  });

  describe("returns `null` for", () => {
    it("a state sealed for another provider", async () => {
      const sealed = await sealOAuthState(key, "acme", STATE);

      expect(await openOAuthState(key, "other", sealed, NOW)).toBe(null);
    });

    it("a state sealed under another identity's key", async () => {
      const other = await oauthStateKey(
        await Identity.fromPassphrase("another server"),
      );
      const sealed = await sealOAuthState(other, "acme", STATE);

      expect(await openOAuthState(key, "acme", sealed, NOW)).toBe(null);
    });

    it("a state at or after its expiry", async () => {
      const sealed = await sealOAuthState(key, "acme", STATE);

      expect(await openOAuthState(key, "acme", sealed, STATE.expiresAt))
        .toBe(null);
    });

    it("a state altered after sealing", async () => {
      const sealed = await sealOAuthState(key, "acme", STATE);
      const last = sealed.at(-2) === "A" ? "B" : "A";
      const altered = `${sealed.slice(0, -2)}${last}${sealed.at(-1)}`;

      expect(await openOAuthState(key, "acme", altered, NOW)).toBe(null);
    });

    it("a state that is not base64url, or too short to hold a nonce", async () => {
      for (const sealed of ["%%%", "", "AAAA"]) {
        expect(await openOAuthState(key, "acme", sealed, NOW)).toBe(null);
      }
    });

    it("an unsealed JSON state", async () => {
      const unsealed = btoa(JSON.stringify({ a: "{}", v: "v", x: NOW + 1 }));

      expect(await openOAuthState(key, "acme", unsealed, NOW)).toBe(null);
    });
  });
});
