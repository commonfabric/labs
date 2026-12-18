/** Builds ordinary pattern bundles and runs a local signed directory. */

import { fromFileUrl, join } from "@std/path";

import { SigningKey } from "../../row-client/src/identity/mod.ts";
import type { Pattern } from "./directory.ts";

const root = fromFileUrl(new URL("../../../", import.meta.url));

/** Builds both binaries outside the checkout with the workspace lock frozen. */
export async function buildServer(dir: string, release = false) {
  const target = Deno.env.get("CARGO_TARGET_DIR") ?? join(dir, "target");
  const profile = release ? "release" : "debug";
  const cwd = join(root, "runtime/core");
  const result = await new Deno.Command("cargo", {
    cwd,
    args: [
      "build",
      "--locked",
      ...(release ? ["--release"] : []),
      "--target-dir",
      target,
      "-p",
      "commonfabric-core-server",
      "-p",
      "commonfabric-core-compiler",
    ],
  }).output();
  if (!result.success) throw new Error(new TextDecoder().decode(result.stderr));
  const patterns: Record<string, Pattern> = Object.create(null);
  for (
    const name of ["topics", "lunch-poll", "fabrichat", "notes", "directory"]
  ) {
    const source = join(root, "runtime/transition/patterns", name + ".ts");
    const out = join(dir, name);
    const lock = out + ".lock";
    const compiled = await new Deno.Command(
      join(target, profile, "commonfabric-compiler"),
      {
        cwd: dir,
        args: ["--compile", source, "--out-dir", out, "--init-lock", lock],
      },
    ).output();
    if (!compiled.success) {
      throw new Error(new TextDecoder().decode(compiled.stderr));
    }
    patterns[name] = { source, lock, plan: join(out, "root.plan") };
  }
  return { binary: join(target, profile, "commonfabric-row-server"), patterns };
}

/** A failed startup may have already terminated the child. */
function stop(child: Deno.ChildProcess) {
  try {
    child.kill("SIGTERM");
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
}

/** Runs a client only while the child is listening on loopback. */
export async function serveNative<T>(
  binary: string,
  config: string,
  privateFile: string,
  run: (url: string) => Promise<T>,
) {
  const child = new Deno.Command(binary, {
    args: ["--compile-mode", "in-process", config],
    env: { CF_SIGNING_SEED_FILE: privateFile },
    stderr: "piped",
  }).spawn();
  const ready = Promise.withResolvers<string>();
  let log = "";
  const output = child.stderr.pipeThrough(new TextDecoderStream()).pipeTo(
    new WritableStream({
      write(text) {
        if (log.length < 65536) log += text;
        const address = log.match(
          /Compiled-row server listening on (127\.0\.0\.1:\d+)/,
        );
        if (address) ready.resolve("http://" + address[1]);
      },
      close() {
        ready.reject(
          new Error("Native server exited before listening " + log),
        );
      },
    }),
  );
  try {
    const url = await ready.promise;
    return await run(url);
  } finally {
    stop(child);
    await Promise.all([child.status, output]);
  }
}

/** Allows each fresh profile to create its own Home in the private directory. */
export async function serveDirectory<T>(
  dir: string,
  binary: string,
  creator: string,
  limit: number,
  run: (server: { url: string; server: string }) => Promise<T>,
  profiles: readonly string[] = [],
) {
  Deno.mkdirSync(dir, { mode: 0o700 });
  const seed = crypto.getRandomValues(new Uint8Array(32));
  const server = new SigningKey(seed).did;
  const privateFile = join(dir, "server.seed");
  Deno.writeFileSync(privateFile, seed, { mode: 0o600 });
  const config = join(dir, "server.json");
  const assets = join(dir, "public");
  Deno.mkdirSync(assets);
  Deno.writeTextFileSync(
    join(dir, "creation.json"),
    JSON.stringify({
      creators: {
        ...Object.fromEntries(profiles.map((did) => [did, 1])),
        [creator]: limit,
      },
    }),
  );
  Deno.writeTextFileSync(
    config,
    JSON.stringify({
      listen: "127.0.0.1:0",
      server,
      static_dir: assets,
      data_dir: dir,
    }),
  );
  return await serveNative(
    binary,
    config,
    privateFile,
    (url) => run({ url, server }),
  );
}
