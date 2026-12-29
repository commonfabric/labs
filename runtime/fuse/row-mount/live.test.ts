import { expect } from "@std/expect";
import { join } from "@std/path";

import {
  decodeControl,
  decodeServerMessage,
  encodeControl,
  type EndSession,
  joseToBeSigned,
  jws,
  type Open,
} from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { withDeployment } from "../../client/conformance/mod.ts";
import {
  descriptionStatement,
  didFromDigest,
  PUBLIC_KEY_LENGTH,
  SIGNATURE_LENGTH,
  SigningKey,
  welcomeStatement,
} from "../../client/src/identity/mod.ts";
import {
  attachSession,
  sessionAnchor,
} from "../../client/src/trusted/interaction.ts";
import {
  type MountError,
  openRowPeer,
  RowMountVfs,
  rowServer,
  selectRowMount,
} from "./mod.ts";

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

describe("row mount connections", () => {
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

  it(
    "delivers a committed add on a signed mount and recovers a lost receipt",
    async () => {
      using cleanup = new DisposableStack();
      const dir = await Deno.makeTempDir();
      cleanup.defer(() => Deno.removeSync(dir, { recursive: true }));
      const ownerSeed = crypto.getRandomValues(new Uint8Array(32));
      const owner = new SigningKey(ownerSeed);
      const ownerFile = join(dir, "owner.seed");
      await Deno.writeFile(ownerFile, ownerSeed, { mode: 0o600 });
      await withDeployment(async ({ identity, space, withDirectory }) => {
        const did = didFromDigest(Uint8Array.fromHex(space));
        await withDirectory(async (url) => {
          let mount: RowMountVfs | undefined;
          try {
            expect(await rowServer(url)).toBe(identity);
            await expect(selectRowMount(url, ownerFile, [did], undefined))
              .rejects.toThrow("EACCES");
            await expect(selectRowMount(url, ownerFile, [did], did)).rejects
              .toThrow("EACCES");
            const bounded = await selectRowMount(
              url,
              ownerFile,
              [did],
              identity,
              "public",
            );
            if (!bounded) throw new Error("Expected a bounded mount");
            try {
              // Not everyone can read this space, so a public bound shows
              // nothing of it (IDENT-17).
              await expect(bounded.readdir("/" + did + "/~space")).rejects
                .toThrow("ENOENT");
            } finally {
              bounded.close();
            }
            mount = await selectRowMount(url, ownerFile, [did], identity);
            if (!mount) throw new Error("Row server routed to legacy adapter");
            expect(await mount.readdir("/")).toEqual([did]);
            const root = "/" + did + "/~root";
            expect(await mount.readdir(root)).toContain("add");
            const verb = root + "/add";
            const args = '{"0":7}';
            expect(await mount.write(verb, args)).toBe(args.length);
            expect(JSON.parse(await mount.read(verb)).kind).toBe("committed");
            const rows = await mount.readdir(root + "/[UI]");
            expect(rows.length).toBe(1);
            expect(JSON.parse(await mount.read(root + "/[UI]/" + rows[0]))["0"])
              .toBe(7);

            // Drop the reply after the real commit, then start a new mount on disk.
            mount.close();
            const peer = await openRowPeer(url, owner, identity);
            const interrupted = new RowMountVfs({
              ...peer,
              listen(deliver, lost, consumed) {
                peer.listen(
                  (bytes) => {
                    if (bytes[5] === 5) {
                      const frame = decodeServerMessage(bytes);
                      if (frame.kind === "frame" && frame.outcomes.length) {
                        lost();
                        return;
                      }
                    }
                    deliver(bytes);
                  },
                  lost,
                  consumed,
                );
              },
            }, {
              spaces: [did],
              authority: { host: "127.0.0.1", port: Number(new URL(url).port) },
              journalDirectory: ownerFile + ".row-writes",
            });
            await expect(interrupted.write(verb, '{"0":8}')).rejects.toThrow(
              "EAGAIN",
            );
            const [id] = interrupted.unsettled;
            interrupted.close();
            mount = await selectRowMount(url, ownerFile, [did], identity);
            if (!mount) throw new Error("Expected a remounted space");
            expect(
              JSON.parse(await mount.read("/" + did + "/~outcomes/" + id)).kind,
            ).toBe("committed");
            expect(mount.unsettled).toEqual([]);
            expect(await mount.readdir(root + "/[UI]")).toHaveLength(2);
          } finally {
            mount?.close();
          }
        });
      }, owner);
    },
  );
});
