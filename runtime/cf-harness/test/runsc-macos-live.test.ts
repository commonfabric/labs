/**
 * Runs the macOS default end to end against a real cfc-vm store and its VM:
 * the selection as the process it runs in sees its host, and the direct
 * driver it selects, with nothing faked. It needs an Apple-silicon Mac with a
 * store set up at `CF_HARNESS_LIVE_MACOS_STORE`, and is ignored everywhere
 * else. It starts containers in that store's VM, and forwards a port of this
 * host's loopback into it for as long as the VM's daemon runs.
 */

import { expect } from "@std/expect";

import { HarnessControlError } from "../src/control-errors.ts";
import {
  resolveRunscSandboxConfig,
  RunscSandboxRuntime,
} from "../src/sandbox/runsc.ts";
import { resolveSandboxRuntimeSelection } from "../src/sandbox/runtime-selection.ts";
import { describe, it } from "@commonfabric/test-support/test";

const store = Deno.env.get("CF_HARNESS_LIVE_MACOS_STORE");
const ignore = store === undefined || Deno.build.os !== "darwin";

/**
 * A shell script that tries the internet, by address, with `curl`, `wget` and
 * Python, and prints how each fared: the exit status of the first two, and
 * the errno of Python's connect, or `connected`.
 */
const TRY_THE_INTERNET = [
  "curl -s -o /dev/null --max-time 20 http://1.1.1.1/; echo curl=$?",
  "wget -q -O /dev/null -T 20 http://1.1.1.1/; echo wget=$?",
  "python3 -c '" + [
    "import socket",
    "try:",
    '    socket.create_connection(("1.1.1.1", 80), timeout=20).close()',
    '    print("python=connected")',
    "except OSError as e:",
    '    print("python=%d" % e.errno)',
  ].join("\n") + "'",
].join("\n");

/**
 * What {@link TRY_THE_INTERNET} prints where the network has no route to the
 * internet, so that every program is refused at its connect: curl's 7, its
 * failure to connect, any failure of wget's, and Python's ENETUNREACH (101).
 */
const REFUSED_THE_INTERNET = /^curl=7\nwget=[1-9]\d*\npython=101\n$/;

/** A server on the host's loopback that answers `port-<its port>`. */
const serve = () => {
  const server = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen: () => {} },
    (request) => new Response(`port-${new URL(request.url).port}`),
  );
  return { server, port: (server.addr as Deno.NetAddr).port };
};

/** The macOS default's selection under `env`, beside the store. */
const select = (env: Record<string, string>) =>
  resolveSandboxRuntimeSelection(
    { HOME: Deno.env.get("HOME"), CFC_VM_HOME: store, ...env },
    {},
    { platform: "darwin", flags: false },
  );

/**
 * Builds a runtime as the macOS default selects it under `env`, runs `check`
 * with it, and takes it down. The macOS `runsc` reads `CFC_VM_HOME` and
 * `CFC_VM_FORWARD_PORTS` from its own environment, which is this process's,
 * so both are set here for as long as `check` runs.
 */
const withDefault = async (
  env: Record<string, string>,
  check: (runtime: RunscSandboxRuntime) => Promise<void>,
) => {
  const selection = await select(env);
  const workspace = await Deno.makeTempDir({ prefix: "runsc-live-" });
  const runtime = new RunscSandboxRuntime(resolveRunscSandboxConfig({
    workspaceHostPath: workspace,
    rootfs: selection.sandboxRootfs,
    runscBinary: selection.sandboxRunscBinary,
    cfcPolicyPath: selection.sandboxCfcPolicy,
    networkMode: selection.sandboxRunscNetworkMode,
    internet: selection.sandboxRunscInternet === true,
    platform: "darwin",
    cfcVmHome: store,
  }));
  const given = {
    CFC_VM_HOME: store!,
    CFC_VM_FORWARD_PORTS: env.CFC_VM_FORWARD_PORTS ?? "",
  };
  const kept = Object.fromEntries(
    Object.keys(given).map((name) => [name, Deno.env.get(name)]),
  );
  for (const [name, value] of Object.entries(given)) Deno.env.set(name, value);
  try {
    await check(runtime);
  } finally {
    for (const [name, value] of Object.entries(kept)) {
      if (value === undefined) Deno.env.delete(name);
      else Deno.env.set(name, value);
    }
    await runtime.close();
    await Deno.remove(workspace, { recursive: true });
  }
};

describe("runsc-macos-live", () => {
  it({
    name:
      "reaches nothing outside the sandbox, by any program, where the run forwards no port and names no network",
    ignore,
    fn: async () => {
      const host = serve();
      try {
        await withDefault({}, async (runtime) => {
          expect(runtime.describe().cfc?.networkMode).toBe("none");
          const tried = await runtime.runShell({ command: TRY_THE_INTERNET });
          expect(tried.stdout).toMatch(REFUSED_THE_INTERNET);

          // The host's loopback is not the sandbox's, by address or by name.
          for (const target of ["127.0.0.1", "host.docker.internal"]) {
            const reached = await runtime.runShell({
              command: `curl -s --max-time 20 http://${target}:${host.port}/`,
            });
            expect([reached.exitCode !== 0, reached.stdout]).toEqual([
              true,
              "",
            ]);
          }
        });
      } finally {
        await host.server.shutdown();
      }
    },
  });

  it({
    name:
      "refuses a run that forwards a host port without `bridge`, since the VM's network that reaches it reaches the internet too",
    ignore,
    fn: async () => {
      const refusal = await select({ CFC_VM_FORWARD_PORTS: "8000" }).then(
        () => undefined,
        (error: unknown) => error,
      );

      expect(refusal).toBeInstanceOf(HarnessControlError);
    },
  });

  it({
    name:
      "reaches the forwarded host port and the internet, by address and by name, under `bridge`",
    ignore,
    fn: async () => {
      const forwarded = serve();
      try {
        await withDefault(
          {
            CF_HARNESS_DOCKER_NETWORK_MODE: "bridge",
            CFC_VM_FORWARD_PORTS: String(forwarded.port),
          },
          async (runtime) => {
            const reached = await runtime.runShell({
              command:
                `curl -s --max-time 20 http://host.docker.internal:${forwarded.port}/`,
            });
            expect([reached.exitCode, reached.stdout]).toEqual([
              0,
              `port-${forwarded.port}`,
            ]);

            const tried = await runtime.runShell({ command: TRY_THE_INTERNET });
            expect(tried.stdout).toBe(
              "curl=0\nwget=0\npython=connected\n",
            );
            const byName = await runtime.runShell({
              command:
                "curl -s -o /dev/null -w '%{http_code}' --max-time 20 https://github.com/",
            });
            expect([byName.exitCode, byName.stderr]).toEqual([0, ""]);
            expect(byName.stdout).toMatch(/^[23]\d\d$/);
          },
        );
      } finally {
        await forwarded.server.shutdown();
      }
    },
  });
});
