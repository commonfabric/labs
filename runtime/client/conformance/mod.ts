/** Starts a disposable signed deployment for the C.18 contract matrix. */

import { fromFileUrl, join } from "@std/path";

import { createSpace, instantiate } from "../integration/directory.ts";

import { buildFixture } from "../scripts/native-fixture.ts";
import { spaceDatabase, spacePath } from "../scripts/space-path.ts";
import { RowDriver } from "../src/driver/mod.ts";
import { SigningKey } from "../src/identity/mod.ts";
import type { Deployment } from "./matrix.ts";

export * from "./matrix.ts";
export { vectorChecks, vectors } from "./vectors.ts";

/** Starts one process and drains its log until it exits, including on startup failure. */
async function start(server: string, seed: string, config: string) {
  const child = new Deno.Command(server, {
    args: ["--compile-mode", "in-process", config],
    env: { CF_SIGNING_SEED_FILE: seed },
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
  key = new SigningKey(),
  issuers: readonly SigningKey[] = [],
): Promise<T> {
  const dir = await Deno.makeTempDir({ prefix: "row-conformance-" });
  try {
    const { fixture, server } = await buildFixture(
      dir,
      fromFileUrl(
        new URL("../../core/server/tests/driver.rs", import.meta.url),
      ),
    );
    const other = new SigningKey();
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const identity = new SigningKey(seed).did;
    const file = join(dir, "deployment.seed");
    await Deno.writeFile(file, seed, { mode: 0o600 });
    const config = join(dir, "server.json");
    const assets = join(dir, "public");
    await Deno.mkdir(assets);
    await Deno.writeTextFile(
      config,
      JSON.stringify({
        listen: "127.0.0.1:0",
        server: identity,
        static_dir: assets,
        data_dir: dir,
      }),
    );
    const extraIssuers = issuers.filter((issuer) => issuer.did !== key.did);
    await Deno.writeTextFile(
      join(dir, "creation.json"),
      JSON.stringify({
        creators: {
          [key.did]: 8,
          ...Object.fromEntries(extraIssuers.map((issuer) => [issuer.did, 1])),
        },
        invitation_lifetime_ms: 120000,
      }),
    );
    let process: Awaited<ReturnType<typeof start>> | undefined;
    try {
      process = await start(server, file, config);
      for (const issuer of [key, ...extraIssuers]) {
        await createSpace(
          process.origin,
          identity,
          issuer,
          undefined,
          undefined,
          issuer,
        );
      }
      const lineage = "01".repeat(32);
      const { space } = await createSpace(
        process.origin,
        identity,
        key,
        lineage,
        other.did,
      );
      const privateSpace = await createSpace(process.origin, identity, key);
      const database = spaceDatabase(dir, space);
      await process.stop();
      process = undefined;
      const installed = await new Deno.Command(fixture, {
        cwd: dir,
        args: [database],
      }).output();
      if (!installed.success) {
        throw new Error(new TextDecoder().decode(installed.stderr));
      }
      process = await start(server, file, config);
      const driver = await RowDriver.connectDirectory(
        process.origin,
        key,
        identity,
        space,
      );
      try {
        await instantiate(driver, lineage);
      } finally {
        await driver.close();
      }
      return await run({
        key,
        other,
        identity,
        space,
        get origin() {
          if (!process) throw new Error("Deployment stopped");
          return process.origin + "/spaces/" + space;
        },
        async restart(raiseGeneration) {
          if (!process) throw new Error("Deployment stopped");
          const current = process;
          process = undefined;
          await current.stop();
          if (raiseGeneration) {
            const path = spacePath(dir, "records", space);
            const record = JSON.parse(await Deno.readTextFile(path));
            record.Active.generation = 1;
            await Deno.writeTextFile(path, JSON.stringify(record));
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
          if (!process) throw new Error("Deployment stopped");
          await check(process.origin);
        },
        async delegation() {
          // The native adapter exercises signed CRAB envelopes on live sockets.
          const names = [
            "authority_is_rechecked_for_every_directory_request",
            "installed_verbs_use_their_declared_roles",
            "multiplex::t_conn_14",
            "multiplex::t_ident_14",
            "multiplex::t_ident_14_private_home",
          ];
          const bin = Deno.env.get("CF_TEST_BIN_DIR");
          const result = await new Deno.Command(
            bin ? join(bin, "space_admin_wire") : "cargo",
            {
              cwd: new URL("../../core/", import.meta.url),
              args: [
                ...bin ? [] : [
                  "test",
                  "--locked",
                  "-p",
                  "commonfabric-core-server",
                  "--test",
                  "space_admin_wire",
                  "--",
                ],
                "--exact",
                ...names,
                "--color",
                "never",
              ],
            },
          ).output();
          const output = new TextDecoder().decode(result.stdout);
          if (
            !result.success ||
            names.some((name) => !output.includes("test " + name + " ... ok"))
          ) {
            throw new Error(output + new TextDecoder().decode(result.stderr));
          }
        },
        async withPrivateTarget(check) {
          if (!process) throw new Error("Deployment stopped");
          await check(
            process.origin,
            privateSpace.space,
            privateSpace.instance,
          );
        },
      });
    } finally {
      await process?.stop();
    }
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}
