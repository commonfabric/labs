import { expect } from "@std/expect";

import {
  decodeControl,
  encodeControl,
  type EndSession,
  joseToBeSigned,
  jws,
  type Open,
} from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import {
  descriptionStatement,
  PUBLIC_KEY_LENGTH,
  SIGNATURE_LENGTH,
  SigningKey,
  welcomeStatement,
} from "../../client/src/identity/mod.ts";
import {
  attachSession,
  sessionAnchor,
} from "../../client/src/trusted/interaction.ts";
import { type MountError, openRowPeer, RowMountVfs } from "./mod.ts";

/**
 * Serves one session for each entry of `ends`. A `refused` answers the `open`.
 * A `closing` answers the first request of a welcomed session, and `lost`
 * drops the connection there. Any further `open` is refused as `unavailable`.
 */
function scripted(key: SigningKey, ends: (EndSession | "lost")[]) {
  const deployment = new SigningKey();
  const nonce = new Uint8Array(16);
  const opens: Open[] = [];
  const peer = Deno.serve({
    hostname: "127.0.0.1",
    port: 0,
    onListen: () => {},
  }, (request) => {
    const { host, pathname } = new URL(request.url);
    if (pathname === "/.well-known/cf-server") {
      const body = {
        identity: deployment.did,
        requires: ["base"],
        socket: "/socket",
      };
      const signature = deployment.sign(
        joseToBeSigned(descriptionStatement(host, body)),
      );
      return Response.json({
        ...body,
        ...jws(signature, deployment.publicKey),
      });
    }
    if (pathname !== "/socket") return new Response(null, { status: 404 });
    const { socket, response } = Deno.upgradeWebSocket(request, {
      protocol: "cf-row-v1",
    });
    const end = ends[opens.length] ?? refused("unavailable");
    let welcomed = false;
    socket.binaryType = "arraybuffer";
    socket.onopen = () =>
      socket.send(
        encodeControl({
          kind: "challenge",
          nonce,
          identity: deployment.did,
          time: BigInt(Date.now()),
          offers: ["base", "d52-compact"],
          requires: ["base"],
        }),
      );
    socket.onmessage = ({ data }) => {
      if (welcomed) {
        if (end === "lost") socket.close();
        else socket.send(encodeControl(end));
        return;
      }
      const open = decodeControl(new Uint8Array(data));
      if (open.kind !== "open") throw new Error("Missing Open");
      opens.push(open);
      if (end !== "lost" && end.kind === "refused") {
        socket.send(encodeControl(end));
        return;
      }
      welcomed = true;
      const welcome = encodeControl({
        kind: "welcome",
        offers: ["base", "d52-compact"],
        principal: key.did,
        expires: BigInt(Date.now() + 60000),
        renewalNonce: new Uint8Array(16),
        retryWindowMs: 100n,
        limits: { message: 65536, window: 50, eventsPerSecond: 1 },
        token: new Uint8Array(32),
        serverKey: deployment.publicKey,
        serverSignature: deployment.signCoseSign1(
          welcomeStatement(open.clientNonce, key.did),
        ),
      });
      socket.send(attachSession(welcome, {
        sessionSlot: 0,
        sessionAnchor: sessionAnchor(
          deployment.did,
          nonce,
          open.clientNonce,
          key.publicKey,
        ),
        welcome: {
          microMacKey: new Uint8Array(32),
          sealAgeMs: 500,
          maxUnsealedFrames: 32,
          maxUnsealedBytes: 65536,
          sealDeadlineMs: 1000,
          renderValidityMs: 100n,
        },
      }));
    };
    return response;
  });
  return {
    did: deployment.did,
    opens,
    url: "http://127.0.0.1:" + peer.addr.port,
    [Symbol.asyncDispose]: () => peer.shutdown(),
  };
}

function closing(
  reason: Extract<EndSession, { kind: "closing" }>["reason"],
): EndSession {
  return { kind: "closing", reason };
}

function refused(
  reason: Extract<EndSession, { kind: "refused" }>["reason"],
): EndSession {
  return { kind: "refused", reason, features: [] };
}

/**
 * Returns the code and the message of each of `count` successive operations,
 * on a mount that opens its sessions as `ends` says, and how many it opened.
 */
async function failures(ends: (EndSession | "lost")[], count: number) {
  const key = new SigningKey();
  await using deployment = scripted(key, ends);
  const reopen = () => openRowPeer(deployment.url, key, deployment.did);
  const mount = new RowMountVfs(await reopen(), {
    authority: { host: "127.0.0.1", port: null },
    spaces: [key.did],
    reopen,
  });
  const errors: [string, string][] = [];
  try {
    for (let i = 0; i < count; i++) {
      const error: MountError = await mount.readdir("/").then(
        () => Promise.reject(new Error("Expected a failure")),
        (error) => error,
      );
      errors.push([error.code, error.message]);
    }
  } finally {
    mount.close();
  }
  return { errors, opened: deployment.opens.length };
}

describe("connection", () => {
  it("presents the supplied links and read scope without retrying a refused open", async () => {
    const key = new SigningKey();
    await using deployment = scripted(key, [refused("authentication")]);
    const { opens } = deployment;
    // A supplied link ends with the byte string of its issuer's key,
    // which `open` carries apart from the link.
    const links = [1, 2].map((fill) =>
      Uint8Array.of(
        ...new Uint8Array(4 + SIGNATURE_LENGTH).fill(fill),
        ...Uint8Array.fromHex("5907a0"),
        ...new Uint8Array(PUBLIC_KEY_LENGTH).fill(fill),
      )
    );
    const chain = links.map((link) => link.toHex());
    await expect(
      openRowPeer(deployment.url, key, deployment.did, [
        key.did,
      ], { chain, spaces: [deployment.did], role: "reader" }),
    ).rejects.toThrow("authentication");
    expect(opens).toHaveLength(1);
    expect(opens[0].chain.map((link) => link.toHex())).toEqual(
      links.map((link) => link.subarray(0, -PUBLIC_KEY_LENGTH - 3).toHex()),
    );
    expect(opens[0].keys?.map((key) => key.toHex())).toEqual(
      links.map((link) => link.subarray(-PUBLIC_KEY_LENGTH).toHex()),
    );
    const scope = new TextDecoder().decode(opens[0].scope);
    expect(scope).toContain(key.did);
    expect(scope).toContain(deployment.did);
  });

  for (
    const [reason, code] of [["authority", "EACCES"], [
      "features",
      "EIO",
    ]] as const
  ) {
    it(`fails with \`${code}\` and opens no session after \`${reason}\``, async () => {
      expect(await failures([closing(reason)], 3)).toEqual({
        errors: Array(3).fill([code, reason]),
        opened: 1,
      });
    });
  }

  it("opens a session for the next operation after a lost connection, `restart`, `expired` and `unavailable`", async () => {
    const ends = [
      "lost",
      closing("restart"),
      closing("expired"),
      refused("unavailable"),
      closing("authority"),
    ] as const;
    expect(await failures([...ends], 6)).toEqual({
      errors: [
        ["EAGAIN", "EAGAIN"],
        ["EAGAIN", "restart"],
        ["EAGAIN", "expired"],
        ["EAGAIN", "unavailable"],
        ["EACCES", "authority"],
        ["EACCES", "authority"],
      ],
      opened: 5,
    });
  });

  for (
    const end of [closing("unknown"), refused("unknown")]
  ) {
    it(`waits for the time that the server states after a \`${end.kind}\` with an unknown reason, and stops without one (T-CONN-18)`, async () => {
      const first = end.kind === "refused" ? ["lost" as const] : [];
      const lost = first.map(() => ["EAGAIN", "EAGAIN"]);
      const told = (code: string) => Array(3).fill([code, "unknown"]);
      expect(await failures([...first, { ...end, retryAfterMs: 60_000 }], 3))
        .toEqual({
          errors: [...lost, ...told("EAGAIN")].slice(0, 3),
          opened: 1 + first.length,
        });
      expect(await failures([...first, end], 3)).toEqual({
        errors: [...lost, ...told("EIO")].slice(0, 3),
        opened: 1 + first.length,
      });
      // The time has passed at the next operation.
      const { opened } = await failures([
        ...first,
        { ...end, retryAfterMs: 0 },
        closing("authority"),
      ], 3);
      expect(opened).toBe(2 + first.length);
    });
  }

  for (
    const [reason, code] of [
      ["authentication", "EACCES"],
      ["features", "EIO"],
      ["update-required", "EIO"],
    ] as const
  ) {
    it(`stops opening sessions when one is refused for \`${reason}\``, async () => {
      expect(await failures(["lost", refused(reason)], 3)).toEqual({
        errors: [["EAGAIN", "EAGAIN"], [code, reason], [code, reason]],
        opened: 2,
      });
    });
  }
});
