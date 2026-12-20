/** Runs the standalone test server across a process boundary. */

import { fromFileUrl } from "@std/path/from-file-url";

import type { MemoryAclMode } from "@commonfabric/memory/v2/server";
import { StandaloneMemoryServer } from "@commonfabric/memory/v2/standalone";
import { PatternsRoute } from "@commonfabric/runner/patterns-route.deno";

type Options = {
  store: string;
  aclMode?: MemoryAclMode;
  namesInstances: boolean;
};

const PREFIX = "parked-memory ";

/** Starts a child with a fresh server and a storage idle barrier over stdio. */
export async function startParkedMemoryProcess(options: Options) {
  const child = new Deno.Command(Deno.execPath(), {
    args: [
      "run",
      "-A",
      fromFileUrl(import.meta.url),
      JSON.stringify(options),
    ],
    stdin: "piped",
    stdout: "piped",
    stderr: "inherit",
  }).spawn();
  const input = child.stdin.getWriter();
  const output = child.stdout.pipeThrough(new TextDecoderStream()).getReader();
  let buffered = "";
  const readMessage = async () => {
    for (;;) {
      const newline = buffered.indexOf("\n");
      if (newline >= 0) {
        const line = buffered.slice(0, newline);
        buffered = buffered.slice(newline + 1);
        if (line.startsWith(PREFIX)) return line.slice(PREFIX.length);
        continue;
      }
      const { value, done } = await output.read();
      if (done) throw new Error("Parked memory process closed its output");
      buffered += value;
    }
  };
  let pending = Promise.resolve();
  let closed: Promise<void> | undefined;
  const close = () =>
    closed ??= (async () => {
      await pending.catch(() => {});
      // EOF tells the child to close its server, including if the parent exits.
      await input.close().catch(() => {});
      while (!(await output.read()).done) {
        // Drain output through shutdown so logging cannot block the child.
      }
      const status = await child.status;
      if (!status.success) {
        throw new Error(`Parked memory process failed (${status.code})`);
      }
    })();
  try {
    const url = new URL(await readMessage());
    return {
      url,
      pid: child.pid,
      close,
      idle: () =>
        pending = pending.then(async () => {
          await input.write(Uint8Array.of(1));
          if (await readMessage() !== "idle") {
            throw new Error("Parked memory process did not acknowledge idle");
          }
        }),
    };
  } catch (error) {
    await close().catch(() => {});
    throw error;
  }
}

if (import.meta.main) {
  const options: Options = JSON.parse(Deno.args[0]);
  const patterns = new PatternsRoute(
    fromFileUrl(new URL("..", import.meta.url)),
  );
  const server = StandaloneMemoryServer.start({
    store: new URL(options.store),
    ...(options.aclMode === undefined
      ? {}
      : { acl: { mode: options.aclMode } }),
    namesInstances: () => options.namesInstances,
    serve: (request) => patterns.serve(request),
  });
  try {
    console.log(PREFIX + server.url.href);
    // Each byte requests one barrier. A pipe read can combine several writes.
    for await (const chunk of Deno.stdin.readable) {
      for (const _ of chunk) {
        await server.idle();
        console.log(PREFIX + "idle");
      }
    }
  } finally {
    await server.close();
  }
}
