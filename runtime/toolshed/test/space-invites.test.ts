import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";
import { ensureDir } from "@std/fs";
import { dirname, fromFileUrl, toFileUrl } from "@std/path";

import { SqliteError } from "@db/sqlite";
import { pino } from "pino";

import { toUnpaddedBase64url } from "@commonfabric/bytes/base64url";
import { Identity } from "@commonfabric/identity";
import { hashOf } from "@commonfabric/data-model";
import { FabricBytes } from "@commonfabric/data-model/fabric-primitives";
import { aclDocId } from "@commonfabric/memory/acl";
import { MEMORY_PROTOCOL } from "@commonfabric/memory/v2";
import { connect, loopback } from "@commonfabric/memory/v2/client";
import * as Engine from "@commonfabric/memory/v2/engine";
import { Server } from "@commonfabric/memory/v2/server";
import { verifySessionOpenAuthorization } from "@commonfabric/memory/v2/session-open-auth";
import { resolveSpaceStoreUrl } from "@commonfabric/memory/v2/storage-path";
import {
  createInviteCredentials,
  inviteCodeVerifier,
  SPACE_INVITE_CAPABILITY,
  SpaceInviteClient,
} from "@commonfabric/runner/space-invites";
import { signFirstPartyHttpRequest } from "@commonfabric/runner/toolshed-http-auth";
import { describe, it } from "@commonfabric/test-support/test";
import { createSpaceInviteRouter } from "@/routes/space-invites/router.ts";
import { createRouter, createTestApp } from "@/lib/create-app.ts";

async function fixture(publicHost?: string, captureErrors = true) {
  const directory = await Deno.makeTempDir();
  let closeEngine: (() => void) | undefined;
  let closeServer: (() => Promise<void>) | undefined;
  let closeHttp: (() => Promise<void>) | undefined;
  const close = async () => {
    try {
      await closeHttp?.();
    } finally {
      try {
        await closeServer?.();
      } finally {
        try {
          closeEngine?.();
        } finally {
          await Deno.remove(directory, { recursive: true });
        }
      }
    }
  };
  try {
    const store = toFileUrl(directory + "/");
    const space = (await Identity.generate({ implementation: "noble" })).did();
    const owner = await Identity.generate({ implementation: "noble" });
    const guest = await Identity.generate({ implementation: "noble" });
    const dbUrl = resolveSpaceStoreUrl(store, space);
    await ensureDir(dirname(fromFileUrl(dbUrl)));
    const engine = await Engine.open({ url: dbUrl });
    closeEngine = () => Engine.close(engine);
    Engine.applyCommit(engine, {
      space,
      sessionId: "seed",
      commitClass: "system",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: aclDocId(space),
          value: { value: { [owner.did()]: "OWNER" } },
        }],
      },
    });
    Engine.close(engine);
    closeEngine = undefined;
    const server = new Server({
      store,
      acl: { mode: "enforce" },
      authorizeSessionOpen: verifySessionOpenAuthorization,
      sessionOpenAuth: { audience: owner.did() },
      subscriptionRefreshDelayMs: 0,
    });
    closeServer = () => server.close();
    let now = Date.now();
    const router = createSpaceInviteRouter({
      server,
      now: () => now,
      host: publicHost,
    });
    const errors: Error[] = [];
    if (captureErrors) {
      router.onError((error, c) => {
        errors.push(error);
        return c.json({ code: "service-error" }, 500);
      });
    }
    const diagnostics: Record<string, unknown>[] = [];
    const logger = pino({ level: "warn" }, {
      write(message) {
        diagnostics.push(JSON.parse(message));
      },
    });
    const mounted = createRouter();
    mounted.use("*", async (c, next) => {
      c.set("logger", logger);
      await next();
    });
    mounted.route("/", router);
    const app = captureErrors ? mounted : createTestApp(mounted);
    const http = Deno.serve({
      hostname: "127.0.0.1",
      port: 0,
      onListen: () => {},
    }, (req) => app.fetch(req));
    closeHttp = () => http.shutdown();
    const host = `http://127.0.0.1:${http.addr.port}`;
    const client = (signer: Identity) =>
      new SpaceInviteClient({
        host: publicHost ?? host,
        space,
        signer,
        fetch: (input, init) =>
          fetch(new URL(new URL(String(input)).pathname, host), init),
      });
    const raw = async (
      operation: string,
      body: object,
      signer: Identity = owner,
      options: {
        age?: number;
        audience?: string;
        tamper?: boolean;
        forged?: boolean;
      } = {},
    ) => {
      const url = new URL(`/api/spaces/${space}/invites/${operation}`, host);
      const payload = JSON.stringify(body);
      const headers = await signFirstPartyHttpRequest({
        url: options.audience ? new URL(url.pathname, options.audience) : url,
        method: "POST",
        body: payload,
        signer,
        nowSeconds: Math.floor(now / 1000) + (options.age ?? 0),
      });
      if (options.forged) headers.set("CF-Request-Proof", "A".repeat(86));
      return await fetch(url, {
        method: "POST",
        headers,
        body: options.tamper ? payload + " " : payload,
      });
    };
    const memory = async (signer: Identity) => {
      const client = await connect({ transport: loopback(server) });
      try {
        const session = await client.mount(
          space,
          {},
          async (space, session, context) => {
            const invocation = {
              iss: signer.did(),
              sub: space,
              cmd: "session.open",
              args: { protocol: MEMORY_PROTOCOL, session },
              aud: context.audience,
              challenge: context.challenge.value,
              iat: Math.floor(Date.now() / 1000),
              exp: Math.floor(Date.now() / 1000) + 300,
            };
            const signature = await signer.sign(hashOf(invocation).bytes);
            if (signature.error) throw signature.error;
            return {
              invocation,
              authorization: { signature: new FabricBytes(signature.ok) },
            };
          },
        );
        return { client, session };
      } catch (error) {
        await client.close();
        throw error;
      }
    };
    return {
      directory,
      store,
      space,
      owner,
      guest,
      server,
      errors,
      diagnostics,
      host,
      client,
      raw,
      memory,
      advance(ms: number) {
        now += ms;
      },
      close,
    };
  } catch (error) {
    await close();
    throw error;
  }
}

describe("space-invites", () => {
  it("answers each operation on a deleted space with `space-deleted` and 410, after the proof verifies", async () => {
    const f = await fixture();
    try {
      // Nothing the server admits writes a deletion tombstone yet, so the
      // case writes one through a second connection to the space's store.
      const engine = await Engine.open({
        url: resolveSpaceStoreUrl(f.store, f.space),
      });
      try {
        Engine.applyCommit(engine, {
          space: f.space,
          sessionId: "deletion-stand-in",
          commitClass: "system",
          commit: {
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            operations: [{
              op: "set",
              id: aclDocId(f.space),
              value: { value: { deleted: { by: f.owner.did() } } },
            }],
          },
        });
      } finally {
        Engine.close(engine);
      }
      const credentials = createInviteCredentials();
      for (
        const [operation, body] of [
          ["list", {}],
          ["receipts", {}],
          ["revoke", { inviteId: credentials.inviteId }],
          ["redeem", {
            inviteId: credentials.inviteId,
            code: credentials.code,
          }],
          ["preview", {
            inviteId: credentials.inviteId,
            code: credentials.code,
          }],
          ["create", {
            inviteId: credentials.inviteId,
            codeVerifier: inviteCodeVerifier({
              host: f.host,
              space: f.space,
              ...credentials,
            }),
            access: "READ",
            ttlSeconds: 60,
          }],
        ] as const
      ) {
        const refused = await f.raw(operation, body);
        expect({ operation, status: refused.status }).toEqual({
          operation,
          status: 410,
        });
        expect(await refused.json()).toEqual({ code: "space-deleted" });
      }
      const forged = await f.raw("list", {}, f.owner, { forged: true });
      expect(forged.status).toBe(401);
      await forged.body?.cancel();
    } finally {
      await f.close();
    }
  });

  it("removes fixture storage when setup fails before listening", async () => {
    const directory = await Deno.makeTempDir();
    using _tempDirectory = stub(
      Deno,
      "makeTempDir",
      () => Promise.resolve(directory),
    );
    try {
      await expect(fixture("not an origin")).rejects.toThrow("invalid-host");
      await expect(Deno.stat(directory)).rejects.toBeInstanceOf(
        Deno.errors.NotFound,
      );
    } finally {
      await Deno.remove(directory, { recursive: true }).catch((error) => {
        if (!(error instanceof Deno.errors.NotFound)) throw error;
      });
    }
  });
  it("rejects oversized bodies, invalid spaces, and signed malformed JSON before admission", async () => {
    const f = await fixture();
    try {
      for (
        const [space, body, status] of [
          [f.space, "x".repeat(4097), 413],
          ["not-a-did", "{}", 400],
          [f.space, "{", 400],
        ] as const
      ) {
        const url = new URL(`/api/spaces/${space}/invites/list`, f.host);
        const headers = await signFirstPartyHttpRequest({
          url,
          method: "POST",
          body,
          signer: f.owner,
        });
        const response = await fetch(url, { method: "POST", body, headers });
        expect(response.status).toBe(status);
        expect(await response.json()).toEqual({ code: "invalid-request" });
      }
      expect(await f.client(f.owner).list()).toEqual([]);
      expect(await f.client(f.owner).receipts()).toEqual([]);
    } finally {
      await f.close();
    }
  });
  it("returns the service error envelope with the production error boundary", async () => {
    const f = await fixture(undefined, false);
    try {
      await Deno.writeTextFile(
        resolveSpaceStoreUrl(f.store, f.space),
        "private storage failure",
      );
      const response = await f.raw("list", {});
      expect(response.status).toBe(500);
      expect(response.headers.get("content-type")).toContain(
        "application/json",
      );
      expect(await response.json()).toEqual({ code: "service-error" });
      expect(f.diagnostics).toHaveLength(1);
      expect(f.diagnostics[0]).toMatchObject({
        failureKind: "Error",
        operation: "list",
        msg: "Space invitation service failed",
      });
      expect(JSON.stringify(f.diagnostics)).not.toContain("private storage");
      expect(JSON.stringify(f.diagnostics)).not.toContain(f.directory);
    } finally {
      await f.close();
    }
  });
  it("classifies service failures without logging their private name, cause, or body", async () => {
    const f = await fixture(undefined, false);
    try {
      const credentials = createInviteCredentials();
      const privateValue = credentials.code;
      const error = new Error(privateValue, { cause: { code: privateValue } });
      error.name = privateValue;
      const failures = [
        error,
        new TypeError(privateValue),
        new SqliteError(1, privateValue),
        privateValue,
      ];
      using _failure = stub(f.server, "invite", () => {
        throw failures.shift();
      });
      for (
        const failureKind of ["unknown", "TypeError", "SqliteError", "unknown"]
      ) {
        const response = await f.raw("redeem", credentials);
        expect(response.status).toBe(500);
        expect(await response.json()).toEqual({ code: "service-error" });
        expect(f.diagnostics.at(-1)).toMatchObject({
          failureKind,
          operation: "redeem",
          msg: "Space invitation service failed",
        });
      }
      expect(f.diagnostics).toHaveLength(4);
      expect(JSON.stringify(f.diagnostics)).not.toContain(privateValue);
      expect(JSON.stringify(f.diagnostics)).not.toContain(credentials.inviteId);
      expect(f.diagnostics.every((row) => !("err" in row) && !("cause" in row)))
        .toBe(true);
    } finally {
      await f.close();
    }
  });
  it("redacts private storage failures at the HTTP boundary", async () => {
    const f = await fixture();
    try {
      await Deno.writeTextFile(
        resolveSpaceStoreUrl(f.store, f.space),
        "private storage diagnostic: invalid SQLite file",
      );
      const response = await f.raw("list", {});
      expect(response.status).toBe(500);
      expect(await response.json()).toEqual({ code: "service-error" });
      expect(f.errors).toHaveLength(1);
      expect(f.errors[0]?.message).toBe("Space invitation service failed");
      expect(f.errors[0]?.cause).toBeUndefined();
      expect(JSON.stringify(f.errors)).not.toContain("private storage");
    } finally {
      await f.close();
    }
  });
  it("admits a persisted browser identity through HTTP before it has target READ", async () => {
    const f = await fixture();
    try {
      await expect(f.memory(f.guest)).rejects.toThrow();
      const invite = await f.client(f.owner).create({
        access: "READ",
        ttlSeconds: 60,
        maxUses: 2,
      });
      const receipt = await f.client(f.guest).redeem({
        inviteId: invite.inviteId,
        code: invite.code,
      });
      expect(receipt).toMatchObject({
        outcome: "redeemed",
        currentAccess: "READ",
        redemption: { did: f.guest.did() },
      });
      const { client, session } = await f.memory(f.guest);
      try {
        const write = session.transact({
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: [{
            op: "set",
            id: "of:guest-write",
            value: { value: { no: true } },
          }],
        });
        await expect(write).rejects.toThrow("lacks WRITE");
      } finally {
        await client.close();
      }
      const imported = await Identity.fromKeyFile(f.guest.toKeyFile(), {
        implementation: "noble",
      });
      expect(
        (await f.client(imported).redeem({
          inviteId: invite.inviteId,
          code: invite.code,
        })).outcome,
      ).toBe("already-redeemed");
      expect(await f.client(f.owner).list()).toMatchObject([{
        usedCount: 1,
        remainingUses: 1,
      }]);
      const fresh = await Identity.generate({ implementation: "noble" });
      await f.client(fresh).redeem({
        inviteId: invite.inviteId,
        code: invite.code,
      });
      expect(await f.client(f.owner).list()).toEqual([]);
      expect(await f.client(f.owner).receipts(invite.inviteId)).toHaveLength(2);
    } finally {
      await f.close();
    }
  });
  it("refuses forged, stale, wrong-audience, tampered, and recipient-substitution requests", async () => {
    const f = await fixture();
    try {
      const invite = await f.client(f.owner).create({
        access: "WRITE",
        ttlSeconds: 60,
      });
      const body = { inviteId: invite.inviteId, code: invite.code };
      for (
        const options of [
          { age: -400 },
          { age: 100 },
          {
            audience: "https://other.example",
          },
          { tamper: true },
          { forged: true },
        ]
      ) {
        const response = await f.raw("redeem", body, f.guest, options);
        expect(response.status).toBe(401);
        expect(await response.json()).toEqual({ code: "invalid-proof" });
      }
      const substituted = await f.raw(
        "redeem",
        { ...body, did: f.owner.did() },
        f.guest,
      );
      expect(substituted.status).toBe(400);
      await substituted.body?.cancel();
      const unsigned = await fetch(
        `${f.host}/api/spaces/${f.space}/invites/redeem`,
        { method: "POST", body: JSON.stringify(body) },
      );
      expect(unsigned.status).toBe(401);
      await unsigned.body?.cancel();
      expect(await f.client(f.owner).receipts()).toEqual([]);
      expect((await f.client(f.guest).redeem(body)).currentAccess).toBe(
        "WRITE",
      );
      const { client, session } = await f.memory(f.guest);
      try {
        const write = await session.transact({
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: [{
            op: "set",
            id: "of:guest-write",
            value: { value: { yes: true } },
          }],
        });
        expect(write.seq).toBeGreaterThan(1);
      } finally {
        await client.close();
      }
    } finally {
      await f.close();
    }
  });
  it("issues and redeems an OWNER invitation, refusing non-owner issuers and a body edited after signing", async () => {
    const f = await fixture();
    try {
      const writer = await Identity.generate({ implementation: "noble" });
      const invite = await f.client(f.owner).create({
        access: "OWNER",
        ttlSeconds: 60,
      });
      expect(invite).toMatchObject({ access: "OWNER", maxUses: 1 });
      expect(
        await f.client(f.guest).redeem({
          inviteId: invite.inviteId,
          code: invite.code,
        }),
      ).toMatchObject({ outcome: "redeemed", currentAccess: "OWNER" });
      // The new owner administers the space: it grants WRITE by invitation
      // and changes the ACL document over its own session.
      const writeInvite = await f.client(f.guest).create({
        access: "WRITE",
        ttlSeconds: 60,
      });
      expect(
        (await f.client(writer).redeem({
          inviteId: writeInvite.inviteId,
          code: writeInvite.code,
        })).currentAccess,
      ).toBe("WRITE");
      // A WRITE holder can issue no invitation, OWNER or otherwise.
      for (const access of ["OWNER", "WRITE"] as const) {
        const credentials = createInviteCredentials();
        const refused = await f.raw("create", {
          inviteId: credentials.inviteId,
          codeVerifier: inviteCodeVerifier({
            host: f.host,
            space: f.space,
            ...credentials,
          }),
          access,
          ttlSeconds: 60,
        }, writer);
        expect(refused.status).toBe(403);
        expect(await refused.json()).toEqual({ code: "not-owner" });
      }
      // The owner signs a WRITE issuance; the same proof carrying OWNER
      // is refused, because the proof covers the body's digest.
      const credentials = createInviteCredentials();
      const signed = {
        inviteId: credentials.inviteId,
        codeVerifier: inviteCodeVerifier({
          host: f.host,
          space: f.space,
          ...credentials,
        }),
        access: "WRITE",
        ttlSeconds: 60,
      };
      const url = new URL(`/api/spaces/${f.space}/invites/create`, f.host);
      const headers = await signFirstPartyHttpRequest({
        url,
        method: "POST",
        body: JSON.stringify(signed),
        signer: f.owner,
      });
      const edited = await fetch(url, {
        method: "POST",
        headers,
        body: JSON.stringify({ ...signed, access: "OWNER" }),
      });
      expect(edited.status).toBe(401);
      expect(await edited.json()).toEqual({ code: "invalid-proof" });
      // A redemption body cannot name the access it wants.
      const asking = await f.raw("redeem", {
        inviteId: writeInvite.inviteId,
        code: writeInvite.code,
        access: "OWNER",
      }, writer);
      expect(asking.status).toBe(400);
      await asking.body?.cancel();
      const { client, session } = await f.memory(f.guest);
      try {
        const acl = await session.transact({
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: [{
            op: "set",
            id: aclDocId(f.space),
            value: {
              value: {
                [f.owner.did()]: "OWNER",
                [f.guest.did()]: "OWNER",
                [writer.did()]: "READ",
              },
            },
          }],
        });
        expect(acl.seq).toBeGreaterThan(1);
      } finally {
        await client.close();
      }
      expect(await f.client(f.owner).list()).toEqual([]);
    } finally {
      await f.close();
    }
  });
  it("does not recreate revoked admission when a still-fresh signed create proof is replayed", async () => {
    const f = await fixture();
    try {
      const credentials = createInviteCredentials();
      const body = {
        inviteId: credentials.inviteId,
        codeVerifier: inviteCodeVerifier({
          host: f.host,
          space: f.space,
          ...credentials,
        }),
        access: "READ",
        ttlSeconds: 60,
      };
      const url = new URL(`/api/spaces/${f.space}/invites/create`, f.host);
      const payload = JSON.stringify(body);
      const headers = await signFirstPartyHttpRequest({
        url,
        method: "POST",
        body: payload,
        signer: f.owner,
      });
      const first = await fetch(url, {
        method: "POST",
        headers,
        body: payload,
      });
      expect(first.status).toBe(200);
      await first.body?.cancel();
      await f.client(f.owner).revoke(credentials.inviteId);
      const replay = await fetch(url, {
        method: "POST",
        headers,
        body: payload,
      });
      expect(replay.status).toBe(409);
      expect(await replay.json()).toEqual({ code: "invite-id-unavailable" });
      f.advance(362000);
      const stale = await fetch(url, {
        method: "POST",
        headers,
        body: payload,
      });
      expect(stale.status).toBe(401);
      await stale.body?.cancel();
      expect(
        await f.server.invite({
          host: f.host,
          space: f.space,
          principal: f.owner.did(),
          now: Date.now() + 362000,
          operation: "list",
          body: {},
        }),
      ).toEqual([]);
    } finally {
      await f.close();
    }
  });
  it("publishes capability and allows signed requests from an independent shell origin", async () => {
    const f = await fixture();
    try {
      const capability = await fetch(`${f.host}/api/space-invites`, {
        headers: { Origin: "https://shell.example" },
      });
      expect(capability.headers.get("access-control-allow-origin")).toBe("*");
      // `access` names what this service can issue, `suggestedProfile`
      // bounds the profile an invitation may suggest, `preview` the names a
      // holder reads before redeeming, and `addressee` says an invitation may
      // be addressed to one profile. A service without one of these fields
      // predates it and refuses a create that uses it.
      expect(await capability.json()).toEqual({
        version: 1,
        maxUses: 1000,
        maxTtlSeconds: 2592000,
        access: ["READ", "WRITE", "OWNER"],
        suggestedProfile: { maxNameLength: 128, maxPictureBytes: 65536 },
        preview: { maxNameLength: 128, maxKindLength: 32 },
        addressee: true,
      });
      const preflight = await fetch(
        `${f.host}/api/spaces/${f.space}/invites/redeem`,
        {
          method: "OPTIONS",
          headers: {
            Origin: "https://shell.example",
            "Access-Control-Request-Method": "POST",
            "Access-Control-Request-Headers":
              "content-type,cf-user-did,cf-request-auth,cf-request-proof,cf-request-body-sha256",
          },
        },
      );
      expect(preflight.status).toBe(204);
      expect(preflight.headers.get("access-control-allow-origin")).toBe("*");
      expect(preflight.headers.get("access-control-allow-methods")).toContain(
        "POST",
      );
      expect(
        preflight.headers.get("access-control-allow-headers")?.toLowerCase(),
      ).toContain("cf-request-proof");
      expect(preflight.headers.has("access-control-allow-credentials")).toBe(
        false,
      );
      await preflight.body?.cancel();
    } finally {
      await f.close();
    }
  });
  it("carries a suggested profile with the largest picture from create to the redeemer, and refuses a larger create body", async () => {
    const f = await fixture();
    try {
      const { maxPictureBytes } = SPACE_INVITE_CAPABILITY.suggestedProfile;
      const suggestedProfile = {
        name: "Sam Lee",
        picture: toUnpaddedBase64url(
          new Uint8Array(maxPictureBytes).fill(7),
        ),
      };
      const invite = await f.client(f.owner).create({
        access: "WRITE",
        ttlSeconds: 60,
        suggestedProfile,
      });
      expect(invite).toMatchObject({ maxUses: 1, remainingUses: 1 });
      expect(
        await f.client(f.guest).redeem({
          inviteId: invite.inviteId,
          code: invite.code,
        }),
      ).toEqual({
        outcome: "redeemed",
        redemption: { inviteId: invite.inviteId, did: f.guest.did() },
        currentAccess: "WRITE",
        suggestedProfile,
      });
      const credentials = createInviteCredentials();
      const oversized = await f.raw("create", {
        inviteId: credentials.inviteId,
        codeVerifier: inviteCodeVerifier({
          host: f.host,
          space: f.space,
          ...credentials,
        }),
        access: "READ",
        ttlSeconds: 60,
        suggestedProfile: {
          name: "Sam",
          picture: "A".repeat(4 * Math.ceil(maxPictureBytes / 3) + 4096),
        },
      });
      expect(oversized.status).toBe(413);
      expect(await oversized.json()).toEqual({ code: "invalid-request" });
      expect(await f.client(f.owner).list()).toEqual([]);
    } finally {
      await f.close();
    }
  });
  it("previews an invitation's names and suggestion over HTTP without consuming it, and refuses a wrong code as unavailable", async () => {
    const f = await fixture();
    try {
      const suggestedProfile = { name: "Sam Lee" };
      const invite = await f.client(f.owner).create({
        access: "WRITE",
        ttlSeconds: 60,
        suggestedProfile,
        spaceName: "Garden plans",
        issuerName: "Pat Example",
      });
      const request = { inviteId: invite.inviteId, code: invite.code };
      expect(await f.client(f.guest).preview(request)).toEqual({
        access: "WRITE",
        spaceName: "Garden plans",
        issuerName: "Pat Example",
        suggestedProfile,
      });
      expect(await f.client(f.owner).list()).toEqual([
        expect.objectContaining({ usedCount: 0, remainingUses: 1 }),
      ]);
      const wrong = await f.raw("preview", {
        inviteId: invite.inviteId,
        code: createInviteCredentials().code,
      });
      expect(wrong.status).toBe(409);
      expect(await wrong.json()).toEqual({ code: "invite-unavailable" });
      const unknown = await f.raw("preview", createInviteCredentials());
      expect(unknown.status).toBe(409);
      expect(await unknown.json()).toEqual({ code: "invite-unavailable" });
      expect(await f.client(f.guest).redeem(request)).toMatchObject({
        outcome: "redeemed",
        suggestedProfile,
      });
    } finally {
      await f.close();
    }
  });
  it("previews the kind an invitation names its space as over HTTP", async () => {
    const f = await fixture();
    try {
      const invite = await f.client(f.owner).create({
        access: "WRITE",
        ttlSeconds: 60,
        spaceKind: "fabrichat-room",
      });
      expect(
        await f.client(f.guest).preview({
          inviteId: invite.inviteId,
          code: invite.code,
        }),
      ).toEqual({ access: "WRITE", spaceKind: "fabrichat-room" });
    } finally {
      await f.close();
    }
  });
  it("refuses an invitation addressed to a profile, with `not-addressee` and 403, to every identity but its principal, granting nothing, and admits that principal", async () => {
    const f = await fixture();
    try {
      const stranger = await Identity.generate({ implementation: "noble" });
      const addressee = {
        principal: f.guest.did(),
        profile: (await Identity.generate({ implementation: "noble" })).did(),
      };
      const invite = await f.client(f.owner).create({
        access: "WRITE",
        ttlSeconds: 60,
        addressee,
      });
      const body = { inviteId: invite.inviteId, code: invite.code };

      for (const operation of ["preview", "redeem"]) {
        const response = await f.raw(operation, body, stranger);
        expect(response.status).toBe(403);
        expect(await response.json()).toEqual({ code: "not-addressee" });
      }
      expect((await f.server.readDocument(f.space, aclDocId(f.space)))?.value)
        .toEqual({ [f.owner.did()]: "OWNER" });
      await expect(f.memory(stranger)).rejects.toThrow();
      expect(await f.client(f.owner).receipts()).toEqual([]);
      expect(await f.client(f.owner).list()).toMatchObject([{
        usedCount: 0,
        addressee,
      }]);

      expect(await f.client(f.guest).preview(body)).toEqual({
        access: "WRITE",
        addressee,
      });
      expect(await f.client(f.guest).redeem(body)).toEqual({
        outcome: "redeemed",
        redemption: { inviteId: invite.inviteId, did: f.guest.did() },
        currentAccess: "WRITE",
        addressee,
      });
      const { client } = await f.memory(f.guest);
      await client.close();
      await expect(f.memory(stranger)).rejects.toThrow();
    } finally {
      await f.close();
    }
  });
  it("pins proof and verifier audiences to the configured public origin behind a proxy", async () => {
    const f = await fixture("https://public.example");
    try {
      const invite = await f.client(f.owner).create({
        access: "READ",
        ttlSeconds: 60,
      });
      expect(
        (await f.client(f.guest).redeem({
          inviteId: invite.inviteId,
          code: invite.code,
        })).outcome,
      ).toBe("redeemed");
      const wrong = await f.raw("list", {}, f.owner);
      expect(wrong.status).toBe(401);
      await wrong.body?.cancel();
    } finally {
      await f.close();
    }
  });
  it("logs the configured authority and no secret when it refuses a proof", async () => {
    const f = await fixture("https://public.example");
    try {
      const invite = await f.client(f.owner).create({
        access: "READ",
        ttlSeconds: 60,
      });
      // Signed for the dialed host, which the pinned audience refuses.
      const url = new URL(`/api/spaces/${f.space}/invites/redeem`, f.host);
      const body = JSON.stringify({
        inviteId: invite.inviteId,
        code: invite.code,
      });
      const headers = await signFirstPartyHttpRequest({
        url,
        method: "POST",
        body,
        signer: f.guest,
      });
      const refused = await fetch(url, { method: "POST", headers, body });
      expect(refused.status).toBe(401);
      await refused.body?.cancel();
      expect(f.diagnostics).toHaveLength(1);
      expect(f.diagnostics[0]).toMatchObject({
        path: `/api/spaces/${f.space}/invites/redeem`,
        method: "POST",
        authority: "https://public.example",
        error: "Invalid signature",
        msg: "Rejected unauthenticated first-party HTTP request",
      });
      const logged = JSON.stringify(f.diagnostics);
      expect(logged).not.toContain(invite.code);
      expect(logged).not.toContain(invite.inviteId);
      const signed = [...headers].filter(([name]) =>
        name.startsWith("cf-request-")
      );
      expect(signed.map(([name]) => name).sort()).toEqual([
        "cf-request-auth",
        "cf-request-body-sha256",
        "cf-request-proof",
      ]);
      for (const [, value] of signed) expect(logged).not.toContain(value);
    } finally {
      await f.close();
    }
  });
  it("invalidates live capability caches on upgrades and never restores removed access", async () => {
    const f = await fixture();
    try {
      const read = await f.client(f.owner).create({
        access: "READ",
        ttlSeconds: 60,
      });
      await f.client(f.guest).redeem({
        inviteId: read.inviteId,
        code: read.code,
      });
      const guest = await f.memory(f.guest);
      const owner = await f.memory(f.owner);
      try {
        const aclWatch = await owner.session.watchSet([{
          id: "acl",
          kind: "query",
          query: {
            roots: [{
              id: aclDocId(f.space),
              selector: { path: [], schema: true },
            }],
          },
        }]);
        await expect(
          guest.session.transact({
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            operations: [{
              op: "set",
              id: "of:denied",
              value: { value: true },
            }],
          }),
        ).rejects.toThrow("lacks WRITE");
        const write = await f.client(f.owner).create({
          access: "WRITE",
          ttlSeconds: 60,
        });
        await f.client(f.guest).redeem({
          inviteId: write.inviteId,
          code: write.code,
        });
        await f.server.flushSessions();
        expect(aclWatch.entities[0]?.document?.value).toMatchObject({
          [f.guest.did()]: "WRITE",
        });
        expect(
          (await guest.session.transact({
            localSeq: 2,
            reads: { confirmed: [], pending: [] },
            operations: [{
              op: "set",
              id: "of:permitted",
              value: { value: true },
            }],
          })).seq,
        ).toBeGreaterThan(1);
        await owner.session.transact({
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: [{
            op: "set",
            id: aclDocId(f.space),
            value: { value: { [f.owner.did()]: "OWNER" } },
          }],
        });
        expect(
          await f.client(f.guest).redeem({
            inviteId: write.inviteId,
            code: write.code,
          }),
        ).toMatchObject({ outcome: "already-redeemed", currentAccess: null });
        expect(guest.session.closeError?.name).toBe("AuthorizationError");
        await expect(f.memory(f.guest)).rejects.toThrow();
      } finally {
        await guest.client.close();
        await owner.client.close();
      }
    } finally {
      await f.close();
    }
  });
});
