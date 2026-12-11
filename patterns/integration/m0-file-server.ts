/** A separate file-backed server process for compiled-row controls. */

import { Identity } from "@commonfabric/identity";
import { PATTERNS_ROOT } from "@commonfabric/integration/pattern-coverage";
import { StandaloneMemoryServer } from "@commonfabric/memory/v2/standalone";
import type { ExperimentalOptions } from "@commonfabric/runner";
import { ServingWorkerPool } from "@commonfabric/runner/executor/serving-worker-host";
import { PatternsRoute } from "@commonfabric/runner/patterns-route.deno";
import { namesInstancesByDefault } from "@commonfabric/runner/storage/cache.deno";
import { withStuckNet } from "@commonfabric/test-support/stuck-net";

type FileServerOptions = {
  store: string;
  serverExecution: boolean;
  experimental?: ExperimentalOptions;
};

type FileServerReady = {
  url: string;
  openSpaces: string[];
};

const FILE_SERVER_READY = "M0_FILE_SERVER_READY ";

/** Run the file server in its own process until the harness closes stdin. */
async function runFileServer(options: FileServerOptions): Promise<void> {
  const identity = options.serverExecution
    ? await Identity.generate()
    : undefined;
  const patterns = new PatternsRoute(PATTERNS_ROOT);
  const server = StandaloneMemoryServer.start({
    store: new URL(options.store),
    serve: (request) => patterns.serve(request),
    acl: { mode: "enforce", delegatingDids: identity && [identity.did()] },
    namesInstances: () => namesInstancesByDefault(options.experimental),
  });
  let host: ServingWorkerPool | undefined;
  try {
    if (identity) {
      host = new ServingWorkerPool({
        server: server.server,
        identity,
        apiUrl: server.url,
        experimental: options.experimental,
      });
      await host.ready;
    }
    const ready: FileServerReady = {
      url: server.url.href,
      openSpaces: Object.keys(
        server.server.documentCachesDiagnostics().spaces,
      ),
    };
    console.log(FILE_SERVER_READY + JSON.stringify(ready));
    await Deno.stdin.read(new Uint8Array(1));
  } finally {
    try {
      await host?.close();
    } finally {
      await server.close();
    }
  }
}

/** Start a test server and read its open-engine ledger before any client joins. */
export async function spawnFileServer(options: FileServerOptions) {
  const child = new Deno.Command(Deno.execPath(), {
    args: [
      "run",
      "-A",
      "--frozen",
      "--cached-only",
      import.meta.url,
      JSON.stringify(options),
    ],
    stdin: "piped",
    stdout: "piped",
    stderr: "inherit",
  }).spawn();
  const ready = Promise.withResolvers<FileServerReady>();
  const output = (async () => {
    try {
      let pending = "";
      let received = false;
      for await (
        const chunk of child.stdout.pipeThrough(new TextDecoderStream())
      ) {
        if (received) continue;
        const lines = (pending + chunk).split("\n");
        pending = lines.pop()!;
        for (const line of lines) {
          if (line.startsWith(FILE_SERVER_READY)) {
            ready.resolve(JSON.parse(line.slice(FILE_SERVER_READY.length)));
            received = true;
            break;
          }
        }
      }
      ready.reject(new Error("File server exited before announcing readiness"));
    } catch (error) {
      ready.reject(error);
      return { error };
    }
  })();
  let closing: Promise<void> | undefined;
  const close = () =>
    closing ??= (async () => {
      await child.stdin.close().catch(() => {
        // The process can exit before it opens the database or reads stdin.
      });
      const status = await withStuckNet(child.status, "M0 file server shutdown")
        .catch(async (error) => {
          // A wedged server may be unable to close after EOF. Reap it before
          // releasing the store, and preserve the original shutdown error.
          try {
            child.kill("SIGKILL");
          } catch {
            // The child can exit between the timeout and the signal.
          }
          await child.status;
          await output;
          throw error;
        });
      const failure = await output;
      if (failure) throw failure.error;
      if (!status.success) {
        throw new Error(`File server exited with code ${status.code}`);
      }
    })();
  try {
    const report = await withStuckNet(
      ready.promise,
      "M0 file server readiness",
    );
    return {
      url: new URL(report.url),
      openSpaces: report.openSpaces,
      pid: child.pid,
      close,
    };
  } catch (error) {
    await close().catch(() => {});
    throw error;
  }
}

/** Read the child's open SQLite handles on hosts with descriptor inspection. */
export async function openDatabaseFiles(pid: number, databasePath: string) {
  const database = await Deno.realPath(databasePath);
  const files = [
    database,
    ...["-wal", "-shm", "-journal"].map((suffix) => database + suffix),
  ];
  if (Deno.build.os === "linux") {
    const found = new Set<string>();
    const descriptors = `/proc/${pid}/fd`;
    for await (const entry of Deno.readDir(descriptors)) {
      try {
        const path = await Deno.readLink(`${descriptors}/${entry.name}`);
        const name = path.replace(/ \(deleted\)$/, "");
        if (files.includes(name)) found.add(name);
      } catch (error) {
        if (!(error instanceof Deno.errors.NotFound)) throw error;
      }
    }
    return [...found];
  }
  if (Deno.build.os === "darwin") {
    const result = await new Deno.Command("/usr/sbin/lsof", {
      args: ["-n", "-P", "-Fn", "-p", String(pid)],
    }).output();
    if (!result.success) {
      throw new Error(new TextDecoder().decode(result.stderr));
    }
    const open = new Set(
      new TextDecoder().decode(result.stdout).split("\n").filter((line) =>
        line.startsWith("n")
      ).map((line) => line.slice(1)),
    );
    return files.filter((file) => open.has(file));
  }
  throw new Error(
    `SQLite descriptor inspection is unavailable on ${Deno.build.os}`,
  );
}

if (import.meta.main) {
  await runFileServer(JSON.parse(Deno.args[0]));
}
