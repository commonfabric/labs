import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import { buildFixture } from "../../row-client/scripts/native-fixture.ts";
import {
  didFromDigest,
  SigningKey,
} from "../../row-client/src/identity/mod.ts";
import { type RowMountVfs, rowServer, selectRowMount } from "./mod.ts";

function stop(child: Deno.ChildProcess) {
  try {
    child.kill("SIGTERM");
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
}

describe("A native row server", () => {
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
      } finally {
        mount?.close();
        stop(child);
        await Promise.all([child.status, logs]);
      }
    },
  );
});
