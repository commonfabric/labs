import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import {
  decodeControl,
  decodeServerMessage,
  encodeControl,
  type Open,
} from "@commonfabric/row-client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { buildFixture } from "../../row-client/scripts/native-fixture.ts";
import {
  didFromDigest,
  SigningKey,
} from "../../row-client/src/identity/mod.ts";
import { openRowPeer, RowMountVfs, rowServer, selectRowMount } from "./mod.ts";

function stop(child: Deno.ChildProcess) {
  try {
    child.kill("SIGTERM");
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
}

describe("row mount connections", () => {
  it("presents the supplied links and read scope without retrying a refused open", async () => {
    const key = new SigningKey(), deployment = new SigningKey();
    const encoder = new TextEncoder();
    const opens: Open[] = [];
    const peer = Deno.serve({
      hostname: "127.0.0.1",
      port: 0,
      onListen: () => {},
    }, (request) => {
      const { host, pathname } = new URL(request.url);
      if (pathname === "/.well-known/cf-server") {
        const body = { identity: deployment.did, socket: "/socket" };
        const signature = deployment.sign(
          encoder.encode(
            "cf-row/description\0" + host + "\0" + JSON.stringify(body),
          ),
        );
        return Response.json({ ...body, signature: signature.toHex() });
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
      const chain = ["abcd", "1234"];
      await expect(
        openRowPeer("http://127.0.0.1:" + peer.addr.port, key, deployment.did, [
          key.did,
        ], { chain, spaces: [deployment.did], role: "reader" }),
      ).rejects.toThrow("authentication");
      expect(opens).toHaveLength(1);
      expect(opens[0].chain.map((link) => link.toHex())).toEqual(chain);
      const scope = new TextDecoder().decode(opens[0].scope);
      expect(scope).toContain(key.did);
      expect(scope).toContain(deployment.did);
    } finally {
      await peer.shutdown();
    }
  });

  // A shared Cargo output directory keeps the live build outside the checkout.
  it(
    "delivers a committed add on a signed mount and refuses unsupported bounds",
    {
      ignore: !Deno.env.get("CARGO_TARGET_DIR"),
    },
    async () => {
      using cleanup = new DisposableStack();
      const dir = await Deno.makeTempDir();
      cleanup.defer(() => Deno.removeSync(dir, { recursive: true }));
      const { server, fixture } = await buildFixture(
        dir,
        fromFileUrl(
          new URL("../../core/server/tests/driver.rs", import.meta.url),
        ),
      );
      expect((await new Deno.Command(fixture, { cwd: dir }).output()).success)
        .toBe(true);
      const seed = crypto.getRandomValues(new Uint8Array(32));
      const ownerSeed = crypto.getRandomValues(new Uint8Array(32));
      const owner = new SigningKey(ownerSeed);
      const ownerFile = join(dir, "owner.seed");
      await Deno.writeFile(ownerFile, ownerSeed, { mode: 0o600 });
      const identity = new SigningKey(seed).did;
      const space = "01".repeat(32);
      const did = didFromDigest(Uint8Array.fromHex(space));
      const config = join(dir, "config.json");
      const file = join(dir, "deployment.seed");
      await Deno.writeFile(file, seed, { mode: 0o600 });
      await Deno.mkdir(join(dir, "public"));
      await Deno.writeTextFile(
        config,
        JSON.stringify({
          listen: "127.0.0.1:0",
          server: identity,
          principals: [owner.did],
          pattern_owners: { [space]: owner.did },
          static_dir: join(dir, "public"),
          database: join(dir, "space.sqlite"),
          space,
          plans: [join(dir, "root.plan")],
        }),
      );
      const child = new Deno.Command(server, {
        env: { CF_ROW_SIGNING_SEED_FILE: file },
        args: ["--compile-mode", "in-process", config],
        stderr: "piped",
      }).spawn();
      const listening = Promise.withResolvers<string>();
      let log = "";
      const logs = child.stderr.pipeThrough(new TextDecoderStream()).pipeTo(
        new WritableStream({
          write(chunk) {
            log += chunk;
            const host = /Compiled-row server listening on (127\.0\.0\.1:\d+)\n/
              .exec(log)?.[1];
            if (host) listening.resolve(host);
          },
          close() {
            listening.reject(new Error(log));
          },
        }),
      );
      let mount: RowMountVfs | undefined;
      try {
        const host = await listening.promise;
        const url = "http://" + host;
        expect(await rowServer(url)).toBe(identity);
        await expect(selectRowMount(url, ownerFile, [did], "public")).rejects
          .toThrow();
        mount = await selectRowMount(url, ownerFile, [did]);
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
          listen(deliver, lost) {
            peer.listen((bytes) => {
              if (bytes[5] === 5) {
                const frame = decodeServerMessage(bytes);
                if (frame.kind === "frame" && frame.outcomes.length) {
                  lost();
                  return;
                }
              }
              deliver(bytes);
            }, lost);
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
        mount = await selectRowMount(url, ownerFile, [did]);
        if (!mount) throw new Error("Expected a remounted space");
        expect(
          JSON.parse(await mount.read("/" + did + "/~outcomes/" + id)).kind,
        ).toBe("committed");
        expect(mount.unsettled).toEqual([]);
        expect(await mount.readdir(root + "/[UI]")).toHaveLength(2);
      } finally {
        mount?.close();
        stop(child);
        await Promise.all([child.status, logs]);
      }
    },
  );
});
