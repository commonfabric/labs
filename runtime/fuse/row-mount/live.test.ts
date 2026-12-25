import { expect } from "@std/expect";
import { join } from "@std/path";

import {
  decodeControl,
  decodeServerMessage,
  encodeControl,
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
} from "../../client/src/identity/mod.ts";
import { openRowPeer, RowMountVfs, rowServer, selectRowMount } from "./mod.ts";

describe("row mount connections", () => {
  it("presents the supplied links and read scope without retrying a refused open", async () => {
    const key = new SigningKey(), deployment = new SigningKey();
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
      const { socket, response } = Deno.upgradeWebSocket(request, {
        protocol: "cf-row-v1",
      });
      socket.binaryType = "arraybuffer";
      socket.onopen = () =>
        socket.send(
          encodeControl({
            kind: "challenge",
            nonce: new Uint8Array(16),
            identity: deployment.did,
            time: BigInt(Date.now()),
            offers: ["base"],
            requires: ["base"],
          }),
        );
      socket.onmessage = ({ data }) => {
        const open = decodeControl(new Uint8Array(data));
        if (open.kind !== "open") throw new Error("Missing Open");
        opens.push(open);
        socket.send(
          encodeControl({
            kind: "refused",
            reason: "authentication",
            features: [],
          }),
        );
      };
      return response;
    });
    try {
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
        openRowPeer("http://127.0.0.1:" + peer.addr.port, key, deployment.did, [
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
    } finally {
      await peer.shutdown();
    }
  });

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
