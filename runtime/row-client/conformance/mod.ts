/** Starts a disposable signed deployment for the C.18 contract matrix. */

import { fromFileUrl, join } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";

import { buildFixture } from "../scripts/native-fixture.ts";
import { RowDriver } from "../src/driver/mod.ts";
import { SigningKey } from "../src/identity/mod.ts";
import type { Deployment } from "./matrix.ts";

export * from "./matrix.ts";
export { vectorChecks, vectors } from "./vectors.ts";

/** Starts one process and drains its log until it exits, including on startup failure. */
async function start(server: string, seed: string, config: string) {
  const child = new Deno.Command(server, {
    args: ["--compile-mode", "in-process", config],
    env: { CF_ROW_SIGNING_SEED_FILE: seed },
    stdout: "null",
    stderr: "piped",
  }).spawn();
  const ready = Promise.withResolvers<string>();
  let log = "";
  const logs = child.stderr.pipeThrough(new TextDecoderStream()).pipeTo(
    new WritableStream({
      write(chunk) {
        log = (log + chunk).slice(-8192);
        const address =
          /^Compiled-row server listening on (127\.0\.0\.1:\d+)\n/m.exec(log);
        if (address) ready.resolve("http://" + address[1]);
      },
      close() {
        ready.reject(new Error("Server exited before listening\n" + log));
      },
      abort(reason) {
        ready.reject(reason);
      },
    }),
  );
  async function stop() {
    try {
      child.kill("SIGTERM");
    } catch (error) {
      if (!(error instanceof Deno.errors.NotFound)) throw error;
    }
    const [status] = await Promise.all([child.status, logs]);
    if (!status.success) throw new Error("Server failed\n" + log);
  }
  try {
    return { origin: await ready.promise, stop };
  } catch (error) {
    await stop();
    throw error;
  }
}

/** Owns the server, principals, database and the private home used for ADDR-15. */
export async function withDeployment<T>(
  run: (deployment: Deployment) => Promise<T>,
): Promise<T> {
  const dir = await Deno.makeTempDir({ prefix: "row-conformance-" });
  try {
    const { fixture, server } = await buildFixture(
      dir,
      fromFileUrl(
        new URL("../../core/server/tests/driver.rs", import.meta.url),
      ),
    );
    const installed = await new Deno.Command(fixture, { cwd: dir }).output();
    if (!installed.success) {
      throw new Error(new TextDecoder().decode(installed.stderr));
    }
    const key = new SigningKey(), other = new SigningKey();
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const identity = new SigningKey(seed).did;
    const file = join(dir, "deployment.seed");
    await Deno.writeFile(file, seed, { mode: 0o600 });
    const space = "01".repeat(32);
    const database = join(dir, "space.sqlite");
    const plan = join(dir, "root.plan");
    const config = join(dir, "server.json");
    const options = {
      listen: "127.0.0.1:0",
      server: identity,
      principals: [key.did, other.did],
      static_dir: join(dir, "public"),
    };
    await Deno.mkdir(options.static_dir);
    await Deno.writeTextFile(
      config,
      JSON.stringify({
        ...options,
        space,
        database,
        plans: [plan],
        pattern_owners: { [space]: key.did },
      }),
    );
    let process: Awaited<ReturnType<typeof start>> | undefined;
    try {
      process = await start(server, file, config);
      return await run({
        key,
        other,
        identity,
        space,
        get origin() {
          if (!process) throw new Error("Deployment stopped");
          return process.origin;
        },
        async restart(raiseGeneration) {
          if (!process) throw new Error("Deployment stopped");
          const current = process;
          process = undefined;
          await current.stop();
          if (raiseGeneration) {
            // Simulate the restore boundary only in this stopped, disposable store.
            const raised = await new Deno.Command("sqlite3", {
              args: [
                database,
                "UPDATE meta SET v=X'0100000000000000' WHERE k='generation' AND v=X'0000000000000000'; SELECT changes();",
              ],
            }).output();
            if (
              !raised.success ||
              new TextDecoder().decode(raised.stdout).trim() !== "1"
            ) {
              throw new Error("Could not raise the fixture generation");
            }
          }
          process = await start(server, file, config);
        },
        async withDirectory(check) {
          const path = join(dir, "directory.json");
          await Deno.writeTextFile(
            path,
            JSON.stringify({
              ...options,
              spaces: [],
              plans_dir: dir,
            }),
          );
          await Deno.writeTextFile(
            join(dir, "creation.json"),
            JSON.stringify({
              creators: { [key.did]: 2 },
              plans: ["root.plan"],
              invitation_lifetime_ms: 120_000,
            }),
          );
          const directory = await start(server, file, path);
          try {
            await check(directory.origin);
          } finally {
            await directory.stop();
          }
        },
        async delegation() {
          // The native adapter supplies the operator's revocation provider.
          const name = "authority_is_rechecked_for_every_directory_request";
          const result = await new Deno.Command("cargo", {
            cwd: new URL("../../core/", import.meta.url),
            args: [
              "test",
              "--locked",
              "-p",
              "commonfabric-core-server",
              "--test",
              "space_admin_wire",
              "--",
              "--exact",
              name,
              "--color",
              "never",
            ],
          }).output();
          const output = new TextDecoder().decode(result.stdout);
          if (!result.success || !output.includes("test " + name + " ... ok")) {
            throw new Error(output + new TextDecoder().decode(result.stderr));
          }
        },
        async withPrivateTarget(check) {
          // Both signers are writers in the shared fixture. A personal space
          // gives the same two authenticated sessions different access.
          const hash = sha256(await Deno.readFile(plan)).toHex();
          await Deno.copyFile(plan, join(dir, hash + ".plan"));
          const homes = join(dir, "homes.json");
          await Deno.writeTextFile(
            homes,
            JSON.stringify({
              ...options,
              spaces: [],
              home_plan_hash: hash,
              plans_dir: dir,
            }),
          );
          const home = await start(server, file, homes);
          try {
            const id = sha256(
              new TextEncoder().encode("cf-row-home/v1\0" + key.did),
            ).toHex();
            const driver = await RowDriver.connect(
              home.origin + "/spaces/" + id,
              key,
              identity,
            );
            try {
              await check(home.origin, id, driver.root.instanceId);
            } finally {
              await driver.close();
            }
          } finally {
            await home.stop();
          }
        },
      });
    } finally {
      await process?.stop();
    }
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}
