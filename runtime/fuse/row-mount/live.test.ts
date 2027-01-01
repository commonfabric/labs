import { expect } from "@std/expect";
import { join } from "@std/path";

import { decodeServerMessage } from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { withDeployment } from "../../client/conformance/mod.ts";
import { didFromDigest, SigningKey } from "../../client/src/identity/mod.ts";
import { openRowPeer, RowMountVfs, rowServer, selectRowMount } from "./mod.ts";

describe("row mount connections", () => {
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
