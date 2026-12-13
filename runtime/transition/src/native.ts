/** Local native Topics deployment with field projections for parity checks. */

import { fromFileUrl, join } from "@std/path";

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
  const compiled = await new Deno.Command(
    join(target, profile, "commonfabric-compiler"),
    {
      cwd: dir,
      args: [
        "--compile",
        join(root, "patterns-row/apps/topics/ui.tsx"),
        "--out-dir",
        "app",
        "--init-lock",
        "app.lock",
      ],
    },
  ).output();
  if (!compiled.success) {
    throw new Error(new TextDecoder().decode(compiled.stderr));
  }
  const lock = JSON.parse(Deno.readTextFileSync(join(dir, "app.lock")));
  const inputs: number[][] = [];
  for (const scope of ["PerSpace", "PerUser", "PerSession"]) {
    const relation = lock.relations.active["entry#Topics/" + scope];
    const fields: Record<string, number> = lock.fields[relation].active;
    for (const [name, field] of Object.entries(fields)) {
      for (const prefix of ["state", "input"]) {
        const id = lock.exports.active[prefix + ":entry#Topics." + name];
        if (id !== undefined) inputs.push([id, relation, field]);
      }
    }
  }
  return {
    binary: join(target, profile, "commonfabric-row-server"),
    plan: join(dir, "app/root.plan"),
    inputs,
  };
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
    env: { CF_ROW_SIGNING_SEED_FILE: privateFile },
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
        ready.reject(new Error("Native server exited before listening"));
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
