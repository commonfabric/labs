import {
  assert,
  assertEquals,
  assertMatch,
  assertRejects,
  assertThrows,
} from "@std/assert";
import { expect } from "@std/expect";
import { join } from "@std/path";
import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";

import {
  assertRunscCfcPolicyForMode,
  canonicalHostPath,
  darwinCfcVmRootfs,
  defaultDarwinCfcVmStore,
  executableOnPath,
  hiddenPathMasksForTestingOnly,
  PASTA_HOSTS_FILE,
  PASTA_ROOT_ARGS,
  pastaArgs,
  resolveRunscSandboxConfig,
  RUNSC_MAX_SESSIONS,
  RunscSandboxRuntime,
  SETPRIV_ARGS,
  UNSHARE_ARGS,
  verifyPrivateScratchParent,
} from "../src/sandbox/runsc.ts";
import { SandboxPathEscapeError } from "../src/sandbox/errors.ts";
import {
  sandboxPathsUnderMounts,
  sealedSkillScriptRunscConfig,
} from "../src/skills/sealed-script-sandbox.ts";
import { ProcessTimeoutError } from "../src/sandbox/process-runner.ts";
import { writesDespiteMode } from "./support/runsc-privilege.ts";
import { SandboxSessionUnavailableError } from "../src/sandbox/types.ts";
import { createHarnessCfcInvocationContext } from "../src/contracts/cfc-invocation-context.ts";
import { createToolOutputId } from "../src/contracts/tool-result.ts";
import type {
  ProcessHandle,
  ProcessRunner,
  ProcessRunRequest,
  ProcessRunResult,
  ProcessSpawnRequest,
} from "../src/sandbox/process-runner.ts";
import { describe, it, test } from "@commonfabric/test-support/test";

/**
 * A runner that answers `runsc` the way runsc answers, without a sandbox:
 * `run` under the sh wrapper writes the result file named in its argv when
 * a result fd was requested, `state` reports running, everything else
 * succeeds. Every request is recorded for the assertions.
 */
class FakeRunscRunner implements ProcessRunner {
  requests: ProcessRunRequest[] = [];
  spawns: ProcessSpawnRequest[] = [];
  killed: string[] = [];
  execIds: string[] = [];
  execContexts: string[] = [];
  runResult: Partial<ProcessRunResult> = {};
  resultTaint: unknown = { string: "{conf: ⊤, integ: ∅}", xattrJSON: {} };
  /** Containers runsc no longer knows: `state` fails for them, as runsc's does. */
  deleted = new Set<string>();
  /** Ends a session's `runsc run` child, as the container exiting would. */
  exits = new Map<string, (code: number) => void>();
  /** When set, an exec throws this instead of returning. */
  execError: Error | undefined;
  /** When false, an exec writes no result file. */
  execWritesResult = true;

  async run(request: ProcessRunRequest): Promise<ProcessRunResult> {
    this.requests.push(request);
    const argv = request.command === "/bin/sh"
      ? request.args.slice(5)
      : request.args;
    const sub = argv.find((a) =>
      ["run", "exec", "state", "delete", "kill"].includes(a)
    );
    if (request.command === "/bin/sh" && sub === "run") {
      const resultPath = request.args[4];
      const cid = argv[argv.length - 1];
      if (resultPath !== "/dev/null") {
        await Deno.writeTextFile(
          resultPath,
          JSON.stringify({
            version: 1,
            containerId: cid,
            sandboxId: cid,
            waitStatus: 0,
            cfcTaint: this.resultTaint,
          }),
        );
      }
      return { stdout: "hello\n", stderr: "", exitCode: 0, ...this.runResult };
    }
    if (request.command === "/bin/sh" && sub === "exec") {
      // The session call: flags, then the container id, then the command.
      const flagsWithValue = new Set([
        "--cwd",
        "--env",
        "--user",
        "--cfc-invocation-context-fd",
        "--cfc-result-fd",
      ]);
      let i = argv.indexOf("exec") + 1;
      while (i < argv.length && argv[i].startsWith("--")) {
        i += flagsWithValue.has(argv[i]) ? 2 : 1;
      }
      const cid = argv[i];
      this.execIds.push(cid);
      const contextPath = request.args[3];
      if (contextPath !== "/dev/null") {
        this.execContexts.push(await Deno.readTextFile(contextPath));
      }
      if (this.execError !== undefined) throw this.execError;
      const resultPath = request.args[4];
      if (resultPath !== "/dev/null" && this.execWritesResult) {
        await Deno.writeTextFile(
          resultPath,
          JSON.stringify({
            version: 1,
            containerId: cid,
            sandboxId: cid,
            waitStatus: 0,
            cfcTaint: this.resultTaint,
          }),
        );
      }
      return {
        stdout: "from-session\n",
        stderr: "",
        exitCode: 0,
        ...this.runResult,
      };
    }
    if (sub === "delete") {
      this.deleted.add(argv[argv.length - 1]);
      return { stdout: "", stderr: "", exitCode: 0 };
    }
    if (sub === "state") {
      const id = argv[argv.length - 1];
      if (this.deleted.has(id)) {
        return { stdout: "", stderr: "does not exist", exitCode: 128 };
      }
      return {
        stdout: `{"id": "${id}", "status": "running"}\n`,
        stderr: "",
        exitCode: 0,
      };
    }
    if (sub === "exec") {
      return {
        stdout: "from-session\n",
        stderr: "",
        exitCode: 0,
        ...this.runResult,
      };
    }
    return { stdout: "", stderr: "", exitCode: 0 };
  }

  spawn(request: ProcessSpawnRequest): ProcessHandle {
    this.spawns.push(request);
    const cid = request.args[request.args.length - 1];
    let resolve!: (v: { exitCode: number }) => void;
    const exited = new Promise<{ exitCode: number }>((r) => (resolve = r));
    this.exits.set(cid, (code) => resolve({ exitCode: code }));
    return {
      pid: 4242,
      exited,
      kill: (signal) => {
        this.killed.push(`${cid}:${signal ?? "SIGTERM"}`);
        resolve({ exitCode: 137 });
      },
    };
  }
}

const scratch = () => Deno.makeTempDirSync({ prefix: "runsc-sandbox-test-" });

/**
 * The runsc binary these configurations name. Nothing is there: a binary
 * that does not exist is resolved under its nearest existing ancestor, and
 * no runner here executes one.
 */
const RUNSC = "/opt/runsc/bin/runsc";

const config = (
  overrides: Partial<Parameters<typeof resolveRunscSandboxConfig>[0]> = {},
) =>
  resolveRunscSandboxConfig({
    workspaceHostPath: "/tmp/workspace",
    runscBinary: RUNSC,
    rootfs: "/images/kitchensink",
    scratchDir: scratch(),
    runId: "run-abc",
    cfcPolicyPath: "/policy.json",
    platform: "linux",
    ...overrides,
  });

const context = (
  cfcEnforcementMode: "observe" | "enforce-explicit" | "enforce-strict" =
    "observe",
) =>
  createHarnessCfcInvocationContext({
    sequence: 1,
    runId: "run-abc",
    createdAt: "2026-09-22T00:00:00.000Z",
    toolId: "bash",
    toolOutputId: createToolOutputId("run-abc", "bash", 1),
    operation: "shell",
    cfcEnforcementMode,
    cwd: "/workspace",
    runManifest: { present: false },
    command: "echo hi",
  });

test("resolveRunscSandboxConfig defaults to the cfc-vm image on macOS", async () => {
  // The default binary is a name to find on `PATH`, so the case gives `PATH`
  // one directory holding it.
  const bin = await Deno.realPath(
    await Deno.makeTempDir({ prefix: "runsc-default-binary-" }),
  );
  await Deno.writeTextFile(join(bin, "runsc"), "#!/bin/sh\n");
  await Deno.chmod(join(bin, "runsc"), 0o755);
  const path = Deno.env.get("PATH");
  let c: ReturnType<typeof resolveRunscSandboxConfig>;
  try {
    Deno.env.set("PATH", bin);
    c = resolveRunscSandboxConfig({
      workspaceHostPath: "/tmp/ws",
      platform: "darwin",
      homeDir: "/Users/someone",
      scratchDir: "/tmp/scratch",
    });
  } finally {
    if (path === undefined) Deno.env.delete("PATH");
    else Deno.env.set("PATH", path);
    await Deno.remove(bin, { recursive: true });
  }
  assertEquals(
    c.rootfs,
    darwinCfcVmRootfs(defaultDarwinCfcVmStore("/Users/someone")),
  );
  // A configuration that names no network reaches nothing outside the
  // sandbox.
  assertEquals(c.networkMode, "none");
  assertEquals(c.runscBinary, join(bin, "runsc"));
  assertEquals(c.cfcPolicyPath, undefined);
});

test("resolveRunscSandboxConfig keeps the macOS store out of every writable mount", async () => {
  // The macOS `runsc` runs from the store whatever binary, rootfs and policy
  // are named: its config, VM image and daemon socket are there. So the store
  // is refused inside a writable mount, and a writable mount inside the
  // store, even with all three named elsewhere.
  const base = await Deno.realPath(
    await Deno.makeTempDir({ prefix: "runsc-store-reach-" }),
  );
  const outside = {
    runscBinary: RUNSC,
    rootfs: "/images/kitchensink",
    cfcPolicyPath: "/policy.json",
  };
  const darwin = (
    workspaceHostPath: string,
    cfcVmHome: string,
    additionalMounts: Parameters<
      typeof resolveRunscSandboxConfig
    >[0]["additionalMounts"] = [],
  ) =>
    resolveRunscSandboxConfig({
      ...outside,
      workspaceHostPath,
      additionalMounts,
      platform: "darwin",
      homeDir: "/Users/someone",
      cfcVmHome,
      scratchDir: join(base, "scratch"),
    });
  try {
    const workspace = join(base, "ws");
    const store = join(base, "ws", "cfc-vm");
    await Deno.mkdir(store, { recursive: true });
    assertThrows(
      () => darwin(workspace, store),
      Error,
      `cfc-vm store ${store} lies inside the writable mount ${workspace}`,
    );

    const elsewhere = join(base, "cfc-vm");
    await Deno.mkdir(join(elsewhere, "ext4"), { recursive: true });
    assertThrows(
      () =>
        darwin(join(base, "other"), elsewhere, [{
          kind: "host-bind",
          name: "images",
          hostPath: join(elsewhere, "ext4"),
          sandboxPath: "/images",
          readOnly: false,
        }]),
      Error,
      `writable mount ${
        join(elsewhere, "ext4")
      } lies inside the cfc-vm store ${elsewhere}`,
    );

    // Read only, the sandbox cannot rewrite it either way.
    darwin(join(base, "other"), elsewhere, [{
      kind: "host-bind",
      name: "store",
      hostPath: elsewhere,
      sandboxPath: "/store",
      readOnly: true,
    }]);
  } finally {
    await Deno.remove(base, { recursive: true });
  }
});

test("resolveRunscSandboxConfig refuses a macOS store that is not an absolute path", () => {
  // The macOS `runsc` resolves `CFC_VM_HOME` against its own working
  // directory, so a relative store names one place here and another there.
  for (const cfcVmHome of ["cfc-vm", "~/cfc-vm", "./cfc-vm"]) {
    for (const rootfs of [undefined, "/images/kitchensink"]) {
      assertThrows(
        () =>
          resolveRunscSandboxConfig({
            workspaceHostPath: "/tmp/ws",
            runscBinary: RUNSC,
            platform: "darwin",
            homeDir: "/Users/someone",
            cfcVmHome,
            rootfs,
            scratchDir: "/tmp/scratch",
          }),
        Error,
        `\`${cfcVmHome}\` is not an absolute path`,
      );
    }
  }
});

test("resolveRunscSandboxConfig on Linux given a home keeps the runsc-cfc store under it out of every writable mount, and every writable mount out of it", async () => {
  const home = await Deno.realPath(
    await Deno.makeTempDir({ prefix: "runsc-linux-home-" }),
  );
  try {
    const store = join(home, ".local", "share", "runsc-cfc");
    const sibling = join(store, "images", "other");
    await Deno.mkdir(sibling, { recursive: true });
    const elsewhere = await Deno.realPath(
      await Deno.makeTempDir({ prefix: "runsc-rootfs-" }),
    );
    try {
      // An image this run does not use, in the store a later run defaults
      // from.
      const mounting = (hostPath: string, readOnly: boolean) =>
        config({
          rootfs: elsewhere,
          homeDir: home,
          additionalMounts: [{
            kind: "host-bind",
            name: "store-part",
            hostPath,
            sandboxPath: "/store-part",
            readOnly,
          }],
        });

      assertThrows(
        () => mounting(sibling, false),
        Error,
        `the writable mount ${sibling} lies inside the runsc-cfc store ${store}: the sandbox could rewrite what Linux's runsc default runs from`,
      );
      assertThrows(
        () => mounting(home, false),
        Error,
        `runsc-cfc store ${store} lies inside the writable mount ${home}`,
      );
      assertEquals(mounting(sibling, true).rootfs, elsewhere);
    } finally {
      await Deno.remove(elsewhere, { recursive: true });
    }
  } finally {
    await Deno.remove(home, { recursive: true });
  }
});

test("resolveRunscSandboxConfig refuses a writable mount inside the rootfs, and takes a read-only one", async () => {
  const rootfs = await Deno.realPath(
    await Deno.makeTempDir({ prefix: "runsc-rootfs-" }),
  );
  try {
    await Deno.mkdir(join(rootfs, "etc"));
    const mount = (readOnly: boolean) =>
      config({
        rootfs,
        additionalMounts: [{
          kind: "host-bind",
          name: "image-etc",
          hostPath: join(rootfs, "etc"),
          sandboxPath: "/image-etc",
          readOnly,
        }],
      });

    assertThrows(
      () => mount(false),
      Error,
      `the writable mount ${
        join(rootfs, "etc")
      } lies inside the sandbox rootfs ${rootfs}: the sandbox could rewrite the image later containers start from`,
    );
    assertEquals(mount(true).rootfs, rootfs);
  } finally {
    await Deno.remove(rootfs, { recursive: true });
  }
});

test("resolveRunscSandboxConfig refuses an empty runsc binary, which names none", () => {
  assertThrows(
    () => config({ runscBinary: "" }),
    Error,
    "runsc binary must not be empty: give an absolute path",
  );
});

test("resolveRunscSandboxConfig refuses a Linux config with no rootfs", () => {
  assertThrows(
    () =>
      resolveRunscSandboxConfig({
        workspaceHostPath: "/tmp/ws",
        runscBinary: RUNSC,
        platform: "linux",
      }),
    Error,
    "needs a rootfs",
  );
});

test("RunscSandboxRuntime runs a call as one container with the CFC transport on fds 3 and 4", async () => {
  const runner = new FakeRunscRunner();
  const c = config();
  const runtime = new RunscSandboxRuntime(c, runner);
  const result = await runtime.runShell({
    command: "echo hi",
    cfcInvocationContext: await context(),
  });
  assertEquals(result.stdout, "hello\n");
  assertEquals(result.exitCode, 0);

  const run = runner.requests[0];
  assertEquals(run.command, "/bin/sh");
  assertEquals(run.args[1], 'exec 3<"$1" 4>"$2"; shift 2; exec "$@"');
  assertMatch(run.args[3], /cfc-invocation-context\.json$/);
  assertMatch(run.args[4], /cfc-result\.json$/);
  assertEquals(run.args[5], RUNSC);
  const argv = run.args.slice(6);
  const runAt = argv.indexOf("run");
  assert(runAt > 0);
  const globals = argv.slice(0, runAt);
  assert(globals.includes("--cfc"), "policy configured, so --cfc is passed");
  assertEquals(globals[globals.indexOf("--cfc-policy") + 1], "/policy.json");
  assert(globals.includes("--network=none"), "the default network mode");
  assert(globals.includes("--overlay2=root:memory"));
  const sub = argv.slice(runAt + 1);
  assertEquals(sub[sub.indexOf("--cfc-invocation-context-fd") + 1], "3");
  assertEquals(sub[sub.indexOf("--cfc-result-fd") + 1], "4");
  const cid = sub[sub.length - 1];
  // run tag (12 chars of the run id + a per-runtime nonce), then the call.
  assertMatch(cid, /^c-run-abc-[0-9a-f]{8}-[0-9a-f]{8}$/);

  // The result on fd 4 became the call's CFC result, keyed by the container id.
  assert(result.cfcResult !== undefined);
  assertEquals(result.cfcResult.stdout.policy, "observed");
  assertEquals(result.cfcResult.diagnostics?.[0]?.details?.containerId, cid);

  // The container is deleted afterwards even on success, and the bundle removed.
  const del = runner.requests[1];
  assertEquals(del.args.slice(-3), ["delete", "--force", cid]);
  await assertRejects(() => Deno.stat(join(c.scratchDir, "bundles", cid)));
});

test("RunscSandboxRuntime writes a bundle whose spec names the rootfs and every mount", async () => {
  const runner = new FakeRunscRunner();
  let captured: Record<string, unknown> | undefined;
  runner.run = async function (this: FakeRunscRunner, request) {
    if (request.command === "/bin/sh" && captured === undefined) {
      const bundle = request.args[request.args.indexOf("--bundle") + 1];
      captured = JSON.parse(
        await Deno.readTextFile(join(bundle, "config.json")),
      );
    }
    return FakeRunscRunner.prototype.run.call(this, request);
  };
  const c = config({
    additionalMounts: [
      {
        kind: "host-bind",
        name: "cabinet",
        hostPath: "/home/u/cabinet",
        sandboxPath: "/file-cabinet",
        readOnly: true,
      },
      { kind: "fabric-fuse", hostPath: "/mnt/fabric" },
    ],
  });
  const runtime = new RunscSandboxRuntime(c, runner);
  await runtime.run({
    argv: ["/bin/true"],
    cwd: "/workspace/sub",
    env: { FOO: "bar" },
  });
  assert(captured !== undefined);
  const spec = captured as {
    root: { path: string };
    process: { args: string[]; cwd: string; env: string[] };
    mounts: Array<{ destination: string; source: string; options: string[] }>;
  };
  assertEquals(spec.root.path, "/images/kitchensink");
  assertEquals(spec.process.args, ["/bin/true"]);
  assertEquals(spec.process.cwd, "/workspace/sub");
  assert(spec.process.env.includes("FOO=bar"));
  const binds = Object.fromEntries(
    spec.mounts.filter((m) => m.source.startsWith("/")).map((
      m,
    ) => [m.destination, m]),
  );
  assertEquals(binds["/workspace"].source, "/tmp/workspace");
  assert(binds["/workspace"].options.includes("rw"));
  assertEquals(binds["/file-cabinet"].source, "/home/u/cabinet");
  assert(binds["/file-cabinet"].options.includes("ro"));
  assertEquals(binds["/fabric"].source, "/mnt/fabric");
});

test("RunscSandboxRuntime runs a sealed skill-script config with no network and nothing writable", async () => {
  const runner = new FakeRunscRunner();
  let captured: Record<string, unknown> | undefined;
  runner.run = async function (this: FakeRunscRunner, request) {
    if (request.command === "/bin/sh" && captured === undefined) {
      const bundle = request.args[request.args.indexOf("--bundle") + 1];
      captured = JSON.parse(
        await Deno.readTextFile(join(bundle, "config.json")),
      );
    }
    return FakeRunscRunner.prototype.run.call(this, request);
  };
  const run = config({
    additionalMounts: [
      {
        kind: "host-bind",
        name: "notes",
        hostPath: "/home/u/notes",
        sandboxPath: "/notes",
        readOnly: false,
      },
      { kind: "fabric-fuse", hostPath: "/mnt/fabric" },
    ],
  });
  const sealed = sealedSkillScriptRunscConfig(run, "call-1", [
    "/workspace/.cf-harness-artifacts",
  ]);
  assertEquals(sealed.scratchDir, `${run.scratchDir}-sealed-call-1`);
  const runtime = new RunscSandboxRuntime(sealed, runner);
  assertEquals(runtime.describe().cfc?.networkMode, "none");
  assertEquals(
    runtime.describe().cfc?.mounts?.map((m) => [m.sandboxPath, m.readOnly]),
    [["/workspace", true], ["/notes", true]],
  );

  await runtime.run({
    argv: ["/bin/true"],
    cwd: runtime.defaultWorkingDirectory(),
  });
  await runtime.close();
  const argv = runner.requests[0].args.slice(6);
  const globals = argv.slice(0, argv.indexOf("run"));
  assert(globals.includes("--network=none"));
  assert(captured !== undefined);
  const spec = captured as {
    process: { cwd: string };
    mounts: Array<{ destination: string; source: string; options: string[] }>;
  };
  assertEquals(spec.process.cwd, "/workspace");
  const binds = Object.fromEntries(
    spec.mounts.filter((m) => m.source.startsWith("/")).map((
      m,
    ) => [m.destination, m]),
  );
  assert(binds["/workspace"].options.includes("ro"));
  assert(binds["/notes"].options.includes("ro"));
  assertEquals(binds["/fabric"], undefined);
  const masks = spec.mounts.filter((m) =>
    m.destination.startsWith("/workspace/")
  );
  assertEquals(masks.map((m) => [m.destination, m.source]), [[
    "/workspace/.cf-harness-artifacts",
    "tmpfs",
  ]]);
  assert(masks[0].options.includes("ro"));
  // Listed after the workspace bind, so it covers what the bind shows there.
  assert(
    spec.mounts.indexOf(masks[0]) >
      spec.mounts.findIndex((m) => m.destination === "/workspace"),
  );
});

test("sandboxPathsUnderMounts maps a path under each mount that shows it, and none outside", () => {
  assertEquals(
    sandboxPathsUnderMounts(
      [
        { hostPath: "/host/ws", sandboxPath: "/workspace" },
        { hostPath: "/host", sandboxPath: "/everything" },
      ],
      ["/host/ws/..artifacts", "/elsewhere/artifacts", "/host/ws-other"],
    ),
    [
      "/workspace/..artifacts",
      "/everything/ws/..artifacts",
      "/everything/ws-other",
    ],
  );
});

test("RunscSandboxRuntime omits the CFC flags and reports no result without a policy", async () => {
  const runner = new FakeRunscRunner();
  const runtime = new RunscSandboxRuntime(
    config({ cfcPolicyPath: undefined }),
    runner,
  );
  // With a context in hand, as an observing run has: without a policy runsc
  // runs with no `--cfc`, and a runsc that is not tracking refuses the CFC
  // descriptors outright rather than take a context it would drop.
  const result = await runtime.run({
    argv: ["/bin/true"],
    cfcInvocationContext: await context("observe"),
  });
  const argv = runner.requests[0].args;
  assert(!argv.includes("--cfc"));
  assert(!argv.includes("--cfc-result-fd"));
  assert(!argv.includes("--cfc-invocation-context-fd"));
  assertEquals(argv[3], "/dev/null");
  assertEquals(argv[4], "/dev/null");
  assertEquals(result.cfcResult, undefined);
});

test("RunscSandboxRuntime denies the call's CFC result when runsc delivered none on fd 4", async () => {
  const runner = new FakeRunscRunner();
  runner.run = function (this: FakeRunscRunner, request) {
    this.requests.push(request);
    // Never writes the result file.
    return Promise.resolve({ stdout: "", stderr: "", exitCode: 0 });
  };
  const runtime = new RunscSandboxRuntime(config(), runner);
  const result = await runtime.run({ argv: ["/bin/true"] });
  assertEquals(result.cfcResult?.stdout.policy, "denied");
  assertEquals(
    result.cfcResult?.diagnostics?.[0]?.code,
    "runsc_cfc_result_fd_unreadable",
  );
});

test("RunscSandboxRuntime keeps one container per session and execs into it", async () => {
  const runner = new FakeRunscRunner();
  const runtime = new RunscSandboxRuntime(config(), runner);
  const first = await runtime.runShell({
    command: "echo one",
    session: "build",
  });
  const second = await runtime.runShell({
    command: "echo two",
    session: "build",
    cwd: "/workspace/x",
  });
  assertEquals(first.stdout, "from-session\n");
  assertEquals(second.stdout, "from-session\n");

  // One long-lived container for the session, started as an attached run.
  assertEquals(runner.spawns.length, 1);
  const spawn = runner.spawns[0];
  assertEquals(spawn.command, RUNSC);
  assert(spawn.args.includes("run"));
  assert(!spawn.args.includes("--detach"));
  const cid = spawn.args[spawn.args.length - 1];
  // Minted, fixed in width, and without the name: see the prefix test.
  assertMatch(cid, /^s-run-abc-[0-9a-f]{8}-0001$/);
  assertEquals(runtime.sessionContainerIds(), [cid]);
  // The init waits on a stdin pipe the harness holds, so the container ends
  // when the harness does.
  assertEquals(spawn.stdin, "held");

  // Both calls were execs into that container, with cwd honoured, through
  // the same fd wrapper a fresh call uses: the policy is set, so each exec
  // asked for its result on fd 4 and got one keyed to the container.
  const execs = runner.requests.filter((r) =>
    r.command === "/bin/sh" && r.args.includes("exec")
  );
  assertEquals(execs.length, 2);
  assertEquals(runner.execIds, [cid, cid]);
  assertEquals(
    execs[1].args[execs[1].args.indexOf("--cwd") + 1],
    "/workspace/x",
  );
  assertEquals(
    execs[0].args[execs[0].args.indexOf("--cfc-result-fd") + 1],
    "4",
  );
  assert(!execs[0].args.includes("--cfc-invocation-context-fd"));
  assertEquals(first.cfcResult?.stdout.policy, "observed");
  // No fresh containers were run for session calls.
  assertEquals(
    runner.requests.filter((r) =>
      r.command === "/bin/sh" && r.args.slice(5).includes("run")
    ).length,
    0,
  );

  // Closing kills the child, deletes the container and confirms it is gone.
  await runtime.close();
  assertEquals(runner.killed, [`${cid}:SIGKILL`]);
  const control = runner.requests.filter((r) => r.command === RUNSC).map((
    r,
  ) => r.args.slice(-3));
  assert(
    control.some((a) => a.join(" ") === `delete --force ${cid}`),
    "the container is deleted",
  );
  assertEquals(control[control.length - 1].slice(-2), ["state", cid]);
  assert(runner.deleted.has(cid));
  assertEquals(runtime.sessionContainerIds(), []);
  // Every control command is bounded.
  for (const r of runner.requests.filter((r) => r.command === RUNSC)) {
    assert(r.timeoutMs !== undefined, `no timeout on: ${r.args.join(" ")}`);
  }
});

test("RunscSandboxRuntime gives different sessions and different runs different containers", async () => {
  const runner = new FakeRunscRunner();
  const a = new RunscSandboxRuntime(config({ runId: "run-a" }), runner);
  const b = new RunscSandboxRuntime(config({ runId: "run-b" }), runner);
  await a.run({ argv: ["/bin/true"], session: "x" });
  await a.run({ argv: ["/bin/true"], session: "y" });
  await b.run({ argv: ["/bin/true"], session: "x" });
  const ids = runner.spawns.map((s) => s.args[s.args.length - 1]);
  assertEquals(new Set(ids).size, 3);
  assertMatch(ids[0], /^s-run-a-[0-9a-f]{8}-0001$/);
  assertMatch(ids[1], /^s-run-a-[0-9a-f]{8}-0002$/);
  assertMatch(ids[2], /^s-run-b-[0-9a-f]{8}-0001$/);
  await a.close();
  await b.close();
});

test("RunscSandboxRuntime rejects a session name that is not an identifier", async () => {
  const runner = new FakeRunscRunner();
  const runtime = new RunscSandboxRuntime(config(), runner);
  // Each fixture breaks the pattern in one way only: first character, body,
  // end anchor, length, emptiness.
  for (
    const name of [
      "../escape",
      "-lead",
      "a/b",
      "a b",
      "a\nb",
      "ok\n",
      "",
      "x".repeat(33),
    ]
  ) {
    await assertRejects(
      () => runtime.run({ argv: ["/bin/true"], session: name }),
      // Recoverable: a model that mistypes a name must not end the run.
      SandboxSessionUnavailableError,
      "invalid sandbox session name",
    );
  }
  assertEquals(runner.spawns.length, 0);
  assertEquals(runner.requests.length, 0);
  await runtime.run({ argv: ["/bin/true"], session: "x".repeat(32) });
  assertEquals(runner.spawns.length, 1);
  await runtime.close();
});

test("a session is refused in an enforcing mode, before anything runs", async () => {
  // A session's CFC result is a snapshot at the exec's exit, while output
  // keeps draining and the session's other processes keep running, and
  // calls in one container can read each other's data through metadata:
  // labelled data came back `observed` (review, verified live). Enforcement
  // cannot rest on that result, so an enforcing run gets no session.
  for (const mode of ["enforce-explicit", "enforce-strict"] as const) {
    const runner = new FakeRunscRunner();
    const runtime = new RunscSandboxRuntime(config(), runner);
    await assertRejects(
      async () =>
        await runtime.runShell({
          command: "cat secret",
          session: "build",
          cfcInvocationContext: await context(mode),
        }),
      SandboxSessionUnavailableError,
      `not available under cfc enforcement mode '${mode}'`,
    );
    assertEquals(runner.spawns.length, 0);
    assertEquals(runner.requests.length, 0);
    // The same call without a session runs, in a container of its own.
    const fresh = await runtime.runShell({
      command: "cat secret",
      cfcInvocationContext: await context(mode),
    });
    assertEquals(fresh.cfcResult?.stdout.policy, "observed");
    await runtime.close();
  }
});

test("an observing session call carries its own CFC context in and result out", async () => {
  const runner = new FakeRunscRunner();
  const alice = { type: CFC_ATOM_TYPE.User, subject: "did:key:alice" };
  runner.resultTaint = {
    string: "{conf: User(did:key:alice), integ: ∅}",
    xattrJSON: { confidentiality: [alice] },
  };
  const runtime = new RunscSandboxRuntime(config(), runner);
  const result = await runtime.runShell({
    command: "cat secret",
    session: "build",
    cfcInvocationContext: await context("observe"),
  });
  const exec = runner.requests.find((r) =>
    r.command === "/bin/sh" && r.args.includes("exec")
  );
  assert(exec !== undefined);
  assertEquals(
    exec.args[exec.args.indexOf("--cfc-invocation-context-fd") + 1],
    "3",
  );
  assertEquals(exec.args[exec.args.indexOf("--cfc-result-fd") + 1], "4");
  // The context reached the exec as a file on fd 3, verbatim.
  assertEquals(runner.execContexts.length, 1);
  assertEquals(
    JSON.parse(runner.execContexts[0]).cfcEnforcementMode,
    "observe",
  );
  // And the exec's own result carries the label the output is reported under.
  assertEquals(result.cfcResult?.stdout.policy, "observed");
  assertEquals(result.cfcResult?.stdout.label, { confidentiality: [alice] });
  // The session container itself was started with no context: nothing seeds
  // the container's own labels, each call brings its own.
  assert(!runner.spawns[0].args.includes("--cfc-invocation-context-fd"));
  await runtime.close();
  // The per-call files went with the call.
  let calls: string[] = [];
  try {
    for await (
      const e of Deno.readDir(join(runtime.config.scratchDir, "calls"))
    ) calls.push(e.name);
  } catch {
    calls = [];
  }
  assertEquals(calls, []);
});

test("resolveRunscSandboxConfig refuses relative paths, empty bind names and overlapping roots", () => {
  assertThrows(
    () =>
      resolveRunscSandboxConfig({
        workspaceHostPath: "relative/ws",
        runscBinary: RUNSC,
        rootfs: "/r",
        platform: "linux",
      }),
    Error,
    "workspace host path must be an absolute host path",
  );
  assertThrows(
    () =>
      resolveRunscSandboxConfig({
        workspaceHostPath: "/ws",
        runscBinary: RUNSC,
        rootfs: "/r",
        workspaceMountPath: "workspace",
        platform: "linux",
      }),
    Error,
    "workspace mount path must be an absolute sandbox path",
  );
  assertThrows(
    () =>
      resolveRunscSandboxConfig({
        workspaceHostPath: "/ws",
        runscBinary: RUNSC,
        rootfs: "/r",
        platform: "linux",
        additionalMounts: [{
          kind: "host-bind",
          name: " ",
          hostPath: "/h",
          sandboxPath: "/x",
        }],
      }),
    Error,
    "host bind mount name must be non-empty",
  );
  assertThrows(
    () =>
      resolveRunscSandboxConfig({
        workspaceHostPath: "/ws",
        runscBinary: RUNSC,
        rootfs: "/r",
        platform: "linux",
        additionalMounts: [{
          kind: "host-bind",
          name: "inner",
          hostPath: "/h",
          sandboxPath: "/workspace/inner",
        }],
      }),
    Error,
    "sandbox roots overlap",
  );
  const c = resolveRunscSandboxConfig({
    workspaceHostPath: "/ws",
    runscBinary: RUNSC,
    rootfs: "/r",
    platform: "linux",
    containerUser: "1000:1000",
    sessionStartTimeoutMs: 5,
  });
  assertEquals(c.containerUser, "1000:1000");
  assertEquals(c.sessionStartTimeoutMs, 5);
});

test("RunscSandboxRuntime describes itself with its mounts and session support", () => {
  const runtime = new RunscSandboxRuntime(
    config({
      additionalMounts: [
        {
          kind: "host-bind",
          name: "cabinet",
          hostPath: "/home/u/cabinet",
          sandboxPath: "/file-cabinet",
          readOnly: false,
        },
        { kind: "fabric-fuse", hostPath: "/mnt/fabric" },
      ],
    }),
    new FakeRunscRunner(),
  );
  const d = runtime.describe();
  assertEquals(d.kind, "runsc-cfc");
  assertEquals(d.sessions, true);
  assertEquals(d.defaultWorkingDirectory, "/workspace");
  assertEquals(d.cfc?.runtimeRequested, true);
  assertEquals(d.cfc?.invocationContextTransport, "fd");
  // The audit record names the network mode, as the Docker record does.
  assertEquals(d.cfc?.networkMode, "none");
  const mounts = d.cfc?.mounts ?? [];
  assertEquals(mounts.map((m) => m.sandboxPath), [
    "/workspace",
    "/file-cabinet",
    "/fabric",
  ]);
  assertEquals(mounts[1].mode, "writable");
  assertEquals(mounts[1].name, "cabinet");
  assertEquals(mounts[2].kind, "fabric-fuse");
});

/**
 * A runner that records the spec of the first container it is asked to run,
 * answering as {@link FakeRunscRunner} does.
 */
const specCapturingRunner = () => {
  const runner = new FakeRunscRunner();
  const captured: {
    spec?: {
      mounts: Array<
        { destination: string; type: string; source: string; options: string[] }
      >;
    };
  } = {};
  runner.run = async function (this: FakeRunscRunner, request) {
    if (request.command === "/bin/sh" && captured.spec === undefined) {
      const bundle = request.args[request.args.indexOf("--bundle") + 1];
      captured.spec = JSON.parse(
        await Deno.readTextFile(join(bundle, "config.json")),
      );
    }
    return FakeRunscRunner.prototype.run.call(this, request);
  };
  return { runner, captured };
};

/** A writable host bind of `hostPath` at `sandboxPath` that hides `.git`. */
const hidingGit = (name: string, hostPath: string, sandboxPath: string) => ({
  kind: "host-bind" as const,
  name,
  hostPath,
  sandboxPath,
  readOnly: false,
  hidden: [".git"],
});

/**
 * The mask destinations a hidden `.git` under `root` needs on this host's
 * volume: its eight ASCII spellings where the volume ignores case, as macOS
 * volumes do by default, and `.git` alone where it does not. Read off the
 * volume by naming `.GIT`, apart from the code under test.
 */
const gitSpellingsOn = async (
  root: string,
  sandboxRoot: string,
): Promise<string[]> => {
  const git = await Deno.lstat(join(root, ".git"));
  const upper = await Deno.lstat(join(root, ".GIT")).catch(() => undefined);
  const ignoresCase = upper !== undefined && upper.ino === git.ino;
  const spellings = ignoresCase
    ? [".git", ".giT", ".gIt", ".gIT", ".Git", ".GiT", ".GIt", ".GIT"]
    : [".git"];
  return spellings.map((spelling) => `${sandboxRoot}/${spelling}`);
};

describe("a host bind's hidden names", () => {
  it("covers one that is a directory on the host with an empty read-only tmpfs after the bind, and adds nothing for one that is absent", async () => {
    const cabinet = await Deno.makeTempDir();
    const bare = await Deno.makeTempDir();
    try {
      await Deno.mkdir(join(cabinet, ".git"));
      await Deno.writeTextFile(join(cabinet, ".git", "config"), "[core]\n");
      const { runner, captured } = specCapturingRunner();
      const runtime = new RunscSandboxRuntime(
        config({
          additionalMounts: [
            hidingGit("cabinet", cabinet, "/file-cabinet"),
            hidingGit("bare", bare, "/bare"),
          ],
        }),
        runner,
      );
      await runtime.run({ argv: ["/bin/true"] });
      await runtime.close();
      const mounts = captured.spec!.mounts;
      const masked = mounts.filter((m) =>
        m.destination === "/file-cabinet/.git"
      );
      assertEquals(masked.map((m) => [m.type, m.source]), [["tmpfs", "tmpfs"]]);
      assertEquals(
        mounts.filter((m) => m.destination.startsWith("/file-cabinet/")).map((
          m,
        ) => m.destination),
        await gitSpellingsOn(cabinet, "/file-cabinet"),
      );
      assert(masked[0].options.includes("ro"));
      assert(
        mounts.indexOf(masked[0]) >
          mounts.findIndex((m) => m.destination === "/file-cabinet"),
      );
      // runsc makes a mount point only where a mount names one, and there
      // it would make it inside the writable bind, on the host.
      assertEquals(
        mounts.filter((m) => m.destination.startsWith("/bare/")),
        [],
      );
      await assertRejects(
        () => Deno.lstat(join(bare, ".git")),
        Deno.errors.NotFound,
      );
    } finally {
      await Deno.remove(cabinet, { recursive: true });
      await Deno.remove(bare, { recursive: true });
    }
  });

  it("keeps them in a sealed call's configuration, which binds every mount read-only", async () => {
    const cabinet = await Deno.makeTempDir();
    try {
      await Deno.mkdir(join(cabinet, ".git"));
      const { runner, captured } = specCapturingRunner();
      const runtime = new RunscSandboxRuntime(
        sealedSkillScriptRunscConfig(
          config({
            additionalMounts: [hidingGit("cabinet", cabinet, "/file-cabinet")],
          }),
          "call-1",
        ),
        runner,
      );
      await runtime.run({ argv: ["/bin/true"] });
      await runtime.close();
      assertEquals(
        captured.spec!.mounts.filter((m) => m.type === "tmpfs").map((m) =>
          m.destination
        ).filter((d) => d.startsWith("/file-cabinet")),
        await gitSpellingsOn(cabinet, "/file-cabinet"),
      );
    } finally {
      await Deno.remove(cabinet, { recursive: true });
    }
  });

  for (
    const [what, make, message] of [
      [
        "a file",
        (path: string) => Deno.writeTextFile(path, "gitdir: elsewhere\n"),
        "the host has something other than a directory",
      ],
      [
        "a link to a directory",
        async (path: string) => {
          await Deno.mkdir(`${path}-target`);
          await Deno.symlink(`${path}-target`, path);
        },
        "the host has a symbolic link",
      ],
    ] as const
  ) {
    it(`refuses to start a container where one is ${what} on the host`, async () => {
      const cabinet = await Deno.makeTempDir();
      try {
        await make(join(cabinet, ".git"));
        const runner = new FakeRunscRunner();
        const runtime = new RunscSandboxRuntime(
          config({
            additionalMounts: [hidingGit("cabinet", cabinet, "/file-cabinet")],
          }),
          runner,
        );
        await assertRejects(
          () => runtime.run({ argv: ["/bin/true"] }),
          Error,
          message,
        );
        await assertRejects(
          () => runtime.run({ argv: ["/bin/true"], session: "s" }),
          Error,
          message,
        );
        await runtime.close();
        assertEquals(runner.requests.filter((r) => r.args.includes("run")), []);
        assertEquals(runner.spawns, []);
      } finally {
        await Deno.remove(cabinet, { recursive: true });
      }
    });
  }

  it("refuses a path inside one, and nothing beside it", () => {
    const runtime = new RunscSandboxRuntime(
      config({
        additionalMounts: [hidingGit("cabinet", "/h", "/file-cabinet")],
      }),
      new FakeRunscRunner(),
    );
    for (
      const [path, cwd] of [
        ["/file-cabinet/.git", undefined],
        ["/file-cabinet/.git/config", undefined],
        [".git/hooks/pre-commit", "/file-cabinet"],
        ["config", "/file-cabinet/.git"],
        ["/file-cabinet/notes/../.git/config", undefined],
        // Each spelling some volume reads as `.git`.
        ["/file-cabinet/.GIT/config", undefined],
        ["/file-cabinet/.Git/hooks/pre-commit", undefined],
        ["/file-cabinet/.g\u0131t/config", undefined],
        ["/file-cabinet/.gI\u0307t/config", undefined],
        ["/file-cabinet/.g\u200cit/config", undefined],
      ] as const
    ) {
      assertThrows(
        () => runtime.resolvePath(path, cwd),
        SandboxPathEscapeError,
        "path is hidden from the sandbox",
      );
    }
    assert(!runtime.isPathWithinAllowedRoots("/file-cabinet/.git/config"));
    for (
      const path of [
        "/file-cabinet",
        "/file-cabinet/.gitignore",
        "/file-cabinet/.git-old/config",
        "/file-cabinet/.GITIGNORE",
        "/file-cabinet/notes/.git/config",
      ]
    ) {
      assertEquals(runtime.resolvePath(path), path);
    }
  });

  it("refuses a call whose working directory is inside one", async () => {
    const runner = new FakeRunscRunner();
    const runtime = new RunscSandboxRuntime(
      config({
        additionalMounts: [hidingGit("cabinet", "/h", "/file-cabinet")],
      }),
      runner,
    );
    await assertRejects(
      () => runtime.run({ argv: ["/bin/true"], cwd: "/file-cabinet/.git" }),
      SandboxPathEscapeError,
    );
    await runtime.close();
    assertEquals(runner.requests.filter((r) => r.args.includes("run")), []);
  });

  describe("on a volume that reads names in more than one spelling", () => {
    /** A host whose one directory, `.git` under `/h`, `reads` takes `name` to. */
    const volume = (reads: (name: string) => boolean) => {
      const looked: string[] = [];
      const lstat = (path: string) => {
        looked.push(path);
        const name = path.slice("/h/".length);
        if (path.startsWith("/h/") && reads(name)) {
          return { isSymlink: false, isDirectory: true, dev: 1, ino: 7 };
        }
        throw new Deno.errors.NotFound(path);
      };
      return { lstat, looked };
    };
    const masksOn = (reads: (name: string) => boolean) =>
      hiddenPathMasksForTestingOnly(volume(reads).lstat, [
        hidingGit("cabinet", "/h", "/file-cabinet"),
      ]).map((m) => m.destination);

    it("masks every spelling a volume that ignores case reads as the name, and only those", () => {
      assertEquals(
        masksOn((name) => name.toLowerCase() === ".git"),
        [".git", ".giT", ".gIt", ".gIT", ".Git", ".GiT", ".GIt", ".GIT"].map((
          spelling,
        ) => `/file-cabinet/${spelling}`),
      );
    });

    it("masks the dotless and dotted i where a volume upper-cases names", () => {
      const masks = masksOn((name) => name.toUpperCase() === ".GIT");
      assert(masks.includes("/file-cabinet/.g\u0131t"));
      assert(masks.includes("/file-cabinet/.G\u0131T"));
      assertEquals(masks.length, 12);
    });

    it("masks only the name where another spelling is another directory", () => {
      const { lstat } = volume((name) => name === ".git");
      const other = (path: string) =>
        path === "/h/.GIT"
          ? { isSymlink: false, isDirectory: true, dev: 1, ino: 8 }
          : lstat(path);
      assertEquals(
        hiddenPathMasksForTestingOnly(other, [
          hidingGit("cabinet", "/h", "/file-cabinet"),
        ]).map((m) => m.destination),
        ["/file-cabinet/.git"],
      );
    });

    it("refuses a volume that ignores characters in names: HFS+, exFAT and FAT", () => {
      for (
        const ignored of [
          /\u200c/g, // HFS+, anywhere in a name
          /^\uFEFF/, // exFAT on macOS, before a name
          /\.+$/, // FAT on Linux, after a name
          / +$/, // Windows over SMB, after a name
        ]
      ) {
        assertThrows(
          () =>
            masksOn((name) =>
              name.replace(ignored, "").toLowerCase() === ".git"
            ),
          Error,
          "ignores some characters in names",
          String(ignored),
        );
      }
    });

    it("refuses where a spelling cannot be read, or the host gives no inode", () => {
      assertThrows(
        () =>
          hiddenPathMasksForTestingOnly((path) => {
            if (path === "/h/.git") {
              return { isSymlink: false, isDirectory: true, dev: 1, ino: 7 };
            }
            throw new Deno.errors.PermissionDenied(path);
          }, [hidingGit("cabinet", "/h", "/file-cabinet")]),
        Error,
        "cannot tell whether /file-cabinet/.git, which a mount hides, exists at /h/",
      );
      assertThrows(
        () =>
          hiddenPathMasksForTestingOnly(
            () => ({ isSymlink: false, isDirectory: true, dev: 1, ino: null }),
            [hidingGit("cabinet", "/h", "/file-cabinet")],
          ),
        Error,
        "the host reports no inode for /h/.git",
      );
    });

    it("looks up nothing but the name where it is absent", () => {
      const { lstat, looked } = volume(() => false);
      assertEquals(
        hiddenPathMasksForTestingOnly(lstat, [
          hidingGit("cabinet", "/h", "/file-cabinet"),
        ]),
        [],
      );
      assertEquals(looked, ["/h/.git"]);
    });
  });

  it("are refused where another mount would show them or let the sandbox write them", async () => {
    const parent = await Deno.realPath(await Deno.makeTempDir());
    try {
      const cabinet = join(parent, "cabinet");
      await Deno.mkdir(join(cabinet, ".git", "hooks"), { recursive: true });
      // Another spelling of `.git`, a directory of its own where the volume
      // does not fold the dotless i, as APFS and ext4 do not.
      await Deno.mkdir(join(cabinet, ".g\u0131t", "sub"), { recursive: true });
      const hiding = hidingGit("cabinet", cabinet, "/file-cabinet");
      const bind = (
        name: string,
        hostPath: string,
        readOnly: boolean,
        hidden?: string[],
      ) => ({
        kind: "host-bind" as const,
        name,
        hostPath,
        sandboxPath: `/${name}`,
        readOnly,
        ...(hidden !== undefined ? { hidden } : {}),
      });
      for (
        const [other, message] of [
          [
            bind("hooks", join(cabinet, ".git", "hooks"), true),
            "which host bind cabinet hides: the sandbox would see it there",
          ],
          [
            bind("git", join(cabinet, ".git"), true),
            "which host bind cabinet hides: the sandbox would see it there",
          ],
          [
            bind("spelt", join(cabinet, ".g\u0131t", "sub"), true),
            "which host bind cabinet hides: the sandbox would see it there",
          ],
          [
            bind("parent", parent, false),
            "lies inside the writable mount",
          ],
          [
            bind("again", cabinet, false),
            "lies inside the writable mount",
          ],
        ] as const
      ) {
        assertThrows(
          () => config({ additionalMounts: [hiding, other] }),
          Error,
          message,
        );
      }
      // A read-only mount of the folder that holds it shows it read-only;
      // a second writable mount that hides it too shows nothing.
      config({ additionalMounts: [hiding, bind("parent", parent, true)] });
      config({
        additionalMounts: [hiding, bind("again", cabinet, false, [".git"])],
      });
    } finally {
      await Deno.remove(parent, { recursive: true });
    }
  });

  it("cannot be changed once the configuration has checked them", () => {
    const [mount] = config({
      additionalMounts: [hidingGit("cabinet", "/h", "/file-cabinet")],
    }).additionalMounts;
    assert(mount.kind === "host-bind" && Object.isFrozen(mount.hidden));
  });

  it("are described on their mount, and a mount with none describes none", () => {
    const runtime = new RunscSandboxRuntime(
      config({
        additionalMounts: [
          hidingGit("cabinet", "/h", "/file-cabinet"),
          {
            kind: "host-bind",
            name: "notes",
            hostPath: "/n",
            sandboxPath: "/notes",
            hidden: [],
          },
        ],
      }),
      new FakeRunscRunner(),
    );
    const mounts = runtime.describe().cfc?.mounts ?? [];
    assertEquals(
      mounts.map((m) => [m.sandboxPath, m.hidden]),
      [["/workspace", undefined], ["/file-cabinet", [".git"]], [
        "/notes",
        undefined,
      ]],
    );
  });

  it("are refused unless each is one name in the mount's root, given once", () => {
    for (
      const [hidden, message] of [
        [["a/b"], "may hide only a name in its root, not `a/b`"],
        [["/.git"], "may hide only a name in its root"],
        [[".."], "may hide only a name in its root, not `..`"],
        [["."], "may hide only a name in its root, not `.`"],
        [[""], "may hide only a name in its root"],
        [[".git", ".git"], "host bind cabinet hides `.git` twice"],
      ] as const
    ) {
      assertThrows(
        () =>
          config({
            additionalMounts: [{
              ...hidingGit("cabinet", "/h", "/file-cabinet"),
              hidden,
            }],
          }),
        Error,
        message,
      );
    }
  });
});

test("RunscSandboxRuntime resolves paths inside its roots and refuses escapes", () => {
  const runtime = new RunscSandboxRuntime(
    config({
      additionalMounts: [{
        kind: "host-bind",
        name: "cabinet",
        hostPath: "/h",
        sandboxPath: "/file-cabinet",
      }],
    }),
    new FakeRunscRunner(),
  );
  assertEquals(runtime.resolvePath("notes.md"), "/workspace/notes.md");
  assertEquals(runtime.resolvePath("../b", "/workspace/a"), "/workspace/b");
  assertEquals(runtime.resolvePath("/file-cabinet/x"), "/file-cabinet/x");
  assert(runtime.isPathWithinWorkspace("/workspace/x"));
  assert(!runtime.isPathWithinWorkspace("/file-cabinet/x"));
  assert(runtime.isPathWithinAllowedRoots("/file-cabinet/x"));
  assertThrows(
    () => runtime.resolvePath("/etc/passwd"),
    Error,
    "escapes allowed sandbox roots",
  );
  assertThrows(
    () => runtime.resolvePath("../../etc", "/workspace"),
    Error,
    "escapes",
  );
});

test("RunscSandboxRuntime passes env and user to a session exec and to the spec", async () => {
  const runner = new FakeRunscRunner();
  let spec: { process: { user: { uid: number; gid: number } } } | undefined;
  runner.spawn = function (this: FakeRunscRunner, request) {
    const bundle = request.args[request.args.indexOf("--bundle") + 1];
    spec = JSON.parse(Deno.readTextFileSync(join(bundle, "config.json")));
    return FakeRunscRunner.prototype.spawn.call(this, request);
  };
  const runtime = new RunscSandboxRuntime(
    config({ containerUser: "1000:2000" }),
    runner,
  );
  await runtime.run({
    argv: ["/bin/true"],
    session: "s",
    env: { B: "2", A: "1" },
  });
  const exec = runner.requests.find((r) => r.args.includes("exec"))!;
  const i = exec.args.indexOf("--env");
  assertEquals(exec.args.slice(i, i + 4), ["--env", "A=1", "--env", "B=2"]);
  assertEquals(exec.args[exec.args.indexOf("--user") + 1], "1000:2000");
  assertEquals(spec?.process.user, { uid: 1000, gid: 2000 });
  await runtime.close();
});

test("RunscSandboxRuntime gives up on a session whose container never reports running", async () => {
  const runner = new FakeRunscRunner();
  const base = FakeRunscRunner.prototype.run;
  runner.run = function (this: FakeRunscRunner, request) {
    if (request.args.includes("state")) {
      this.requests.push(request);
      return Promise.resolve({
        stdout: '{"status": "created"}',
        stderr: "",
        exitCode: 0,
      });
    }
    return base.call(this, request);
  };
  const runtime = new RunscSandboxRuntime(
    config({ sessionStartTimeoutMs: 60 }),
    runner,
  );
  await assertRejects(
    () => runtime.run({ argv: ["/bin/true"], session: "slow" }),
    SandboxSessionUnavailableError,
    "did not start within 60ms",
  );
  assertEquals(runner.killed.length, 1);
  assertMatch(runner.killed[0], /^s-run-abc-[0-9a-f]{8}-0001:SIGKILL$/);
  // What the attempt created is gone, and the failure is not cached: the
  // next call tries again, in a container of its own.
  assertEquals(runtime.sessionContainerIds(), []);
  assert(
    runner.requests.some((r) =>
      r.args.slice(-3).join(" ").startsWith("delete --force s-run-abc-")
    ),
  );
  await assertRejects(
    () => runtime.run({ argv: ["/bin/true"], session: "slow" }),
    SandboxSessionUnavailableError,
    "did not start within 60ms",
  );
  assertEquals(runner.spawns.length, 2);
  assertMatch(
    runner.spawns[1].args[runner.spawns[1].args.length - 1],
    /-0002$/,
  );
  await runtime.close();
});

test("RunscSandboxRuntime needs a runner that can spawn for sessions, and refuses new sessions once closed", async () => {
  const noSpawn: ProcessRunner = { run: (r) => new FakeRunscRunner().run(r) };
  const runtime = new RunscSandboxRuntime(config(), noSpawn);
  await assertRejects(
    () => runtime.run({ argv: ["/bin/true"], session: "s" }),
    Error,
    "cannot keep a session alive",
  );
  await runtime.close();
  await assertRejects(
    () => runtime.run({ argv: ["/bin/true"], session: "t" }),
    Error,
    "sandbox runtime is closed",
  );
  const runner = new FakeRunscRunner();
  const open = new RunscSandboxRuntime(
    config({ cfcPolicyPath: undefined }),
    runner,
  );
  await open.close();
  // Closed means closed for fresh calls too: an engine that ended its run
  // must not be able to start more work through a runtime it released.
  await assertRejects(
    () => open.run({ argv: ["/bin/true"] }),
    Error,
    "sandbox runtime is closed",
  );
});

class ThrowingRunscRunner extends FakeRunscRunner {
  override run(request: ProcessRunRequest): Promise<ProcessRunResult> {
    const sub = request.command === "/bin/sh"
      ? request.args.slice(5).find((a) =>
        ["run", "exec", "state", "delete", "kill"].includes(a)
      )
      : undefined;
    if (request.command === "/bin/sh") {
      this.requests.push(request);
      return Promise.reject(new Error(`runsc ${sub ?? "run"} exploded`));
    }
    return super.run(request);
  }
}

test("RunscSandboxRuntime removes the bundle when the run itself throws", async () => {
  const cfg = config();
  const runtime = new RunscSandboxRuntime(cfg, new ThrowingRunscRunner());
  await assertRejects(
    async () =>
      await runtime.run({
        argv: ["true"],
        cfcInvocationContext: await context(),
      }),
    Error,
    "exploded",
  );
  const bundles = join(cfg.scratchDir, "bundles");
  const left: string[] = [];
  try {
    for await (const entry of Deno.readDir(bundles)) left.push(entry.name);
  } catch {
    // no bundles directory at all is the cleanest outcome
  }
  assertEquals(left, []);
});

test("an enforcing mode requires the runsc runtime to run with a CFC policy", () => {
  assertThrows(
    () =>
      assertRunscCfcPolicyForMode("enforce-explicit", {
        cfcPolicyPath: undefined,
      }),
    Error,
    "requires the runsc sandbox to run with a CFC policy",
  );
  assertRunscCfcPolicyForMode("observe", { cfcPolicyPath: undefined });
  assertRunscCfcPolicyForMode("enforce-explicit", {
    cfcPolicyPath: "/policy.json",
  });
});

test("a resolved runsc configuration is frozen, mounts included", () => {
  const cfg = config();
  assertThrows(() => {
    (cfg.additionalMounts as unknown as unknown[]).push({});
  }, TypeError);
  assertThrows(() => {
    (cfg as unknown as { rootfs: string }).rootfs = "/elsewhere";
  }, TypeError);
});

test("the scratch directory defaults outside every sandbox mount and refuses to sit inside one", () => {
  // The result and context files live in scratch; a sandbox that can reach
  // them can forge its own CFC result (review, verified live).
  const cfg = resolveRunscSandboxConfig({
    workspaceHostPath: "/tmp/workspace",
    runscBinary: RUNSC,
    rootfs: "/images/kitchensink",
    runId: "run-abc",
    platform: "linux",
    additionalMounts: [{
      kind: "host-bind",
      name: "cabinet",
      hostPath: "/tmp/cabinet",
      sandboxPath: "/file-cabinet",
      readOnly: false,
    }],
  });
  for (const root of ["/tmp/workspace", "/tmp/cabinet"]) {
    assert(
      cfg.scratchDir !== root && !cfg.scratchDir.startsWith(root + "/"),
      `scratch ${cfg.scratchDir} inside ${root}`,
    );
  }
  assertThrows(
    () => config({ scratchDir: "/tmp/workspace/.cf-harness-runsc" }),
    Error,
    "inside",
  );
  assertThrows(
    () =>
      config({
        scratchDir: "/tmp/cabinet/scratch",
        additionalMounts: [{
          kind: "host-bind",
          name: "cabinet",
          hostPath: "/tmp/cabinet",
          sandboxPath: "/file-cabinet",
          readOnly: true,
        }],
      }),
    Error,
    "inside",
  );
});

test("two runs with a shared id prefix never share a session container", async () => {
  const a = new FakeRunscRunner();
  const b = new FakeRunscRunner();
  const first = new RunscSandboxRuntime(
    config({ runId: "same-prefix-AAAA-first", scratchDir: scratch() }),
    a,
  );
  const second = new RunscSandboxRuntime(
    config({ runId: "same-prefix-BBBB-second", scratchDir: scratch() }),
    b,
  );
  await first.run({ argv: ["true"], session: "same" });
  await second.run({ argv: ["true"], session: "same" });
  const idOf = (r: FakeRunscRunner) => {
    const spawn = r.spawns[0];
    return spawn.args[spawn.args.length - 1];
  };
  assert(
    idOf(a) !== idOf(b),
    `both runs resolved session "same" to ${idOf(a)}`,
  );
  await first.close();
  await second.close();
});

test("a closed runtime refuses fresh calls as well as sessions", async () => {
  const runtime = new RunscSandboxRuntime(config(), new FakeRunscRunner());
  await runtime.close();
  await assertRejects(
    () => runtime.run({ argv: ["true"] }),
    Error,
    "sandbox runtime is closed",
  );
});

test("sibling subagent runs never share a scratch directory", () => {
  // `<uuid>.subagent.1` and `<uuid>.subagent.2` agree on their first 40
  // characters, which is all the sanitizer keeps.
  const parent = "0f9b1c2d-3e4f-4a5b-8c6d-7e8f9a0b1c2d";
  const one = resolveRunscSandboxConfig({
    workspaceHostPath: "/tmp/workspace",
    runscBinary: RUNSC,
    rootfs: "/images/kitchensink",
    runId: `${parent}.subagent.1`,
    platform: "linux",
  });
  const two = resolveRunscSandboxConfig({
    workspaceHostPath: "/tmp/workspace",
    runscBinary: RUNSC,
    rootfs: "/images/kitchensink",
    runId: `${parent}.subagent.2`,
    platform: "linux",
  });
  assert(one.scratchDir !== two.scratchDir, one.scratchDir);
});

test("the scratch containment check sees through symlinks", async () => {
  const base = await Deno.makeTempDir();
  try {
    await Deno.mkdir(join(base, "workspace"));
    await Deno.symlink(join(base, "workspace"), join(base, "alias"));
    // Spelled outside the workspace, really inside it.
    assertThrows(
      () =>
        resolveRunscSandboxConfig({
          workspaceHostPath: join(base, "workspace"),
          runscBinary: RUNSC,
          rootfs: "/images/kitchensink",
          runId: "run-link",
          platform: "linux",
          scratchDir: join(base, "alias", "scratch"),
        }),
      Error,
      "inside",
    );
    // And the reverse: the mount spelled through the alias.
    assertThrows(
      () =>
        resolveRunscSandboxConfig({
          workspaceHostPath: join(base, "alias"),
          runscBinary: RUNSC,
          rootfs: "/images/kitchensink",
          runId: "run-link",
          platform: "linux",
          scratchDir: join(base, "workspace", "scratch"),
        }),
      Error,
      "inside",
    );
    assertEquals(
      canonicalHostPath("path", join(base, "alias", "not", "yet")),
      join(await Deno.realPath(join(base, "workspace")), "not", "yet"),
    );
  } finally {
    await Deno.remove(base, { recursive: true });
  }
});

// ---------------------------------------------------------------------------
// Adversarial review, 2026-09-28. Each test names the defect it was found by.
// ---------------------------------------------------------------------------

test("no session container id is a prefix of another, whatever the names", async () => {
  // runsc resolves abbreviated ids. With the name in the id, a first call
  // to `build` ran inside `build2`'s container and read its files, and `a`
  // became ambiguous for the rest of the run once `ab` existed.
  const runner = new FakeRunscRunner();
  const runtime = new RunscSandboxRuntime(config(), runner);
  for (const name of ["build2", "build", "a", "ab", "A"]) {
    await runtime.run({ argv: ["/bin/true"], session: name });
  }
  const ids = runtime.sessionContainerIds();
  assertEquals(new Set(ids).size, 5);
  for (const a of ids) {
    for (const b of ids) {
      assert(a === b || !b.startsWith(a), `${a} is a prefix of ${b}`);
    }
    // No name in the id, so names differing only in case cannot meet in one
    // bundle directory on a case-insensitive volume either.
    assertMatch(a, /^s-run-abc-[0-9a-f]{8}-\d{4}$/);
  }
  // Each call went to its own session's container.
  assertEquals(runner.execIds, ids);
  await runtime.close();
});

test("a run holds a bounded number of sessions", async () => {
  // Every session is a long-lived container in memory the whole machine
  // shares. The refusal is one the model can act on.
  const runner = new FakeRunscRunner();
  const runtime = new RunscSandboxRuntime(config(), runner);
  for (let i = 0; i < RUNSC_MAX_SESSIONS; i += 1) {
    await runtime.run({ argv: ["/bin/true"], session: `s${i}` });
  }
  await assertRejects(
    () => runtime.run({ argv: ["/bin/true"], session: "one-too-many" }),
    SandboxSessionUnavailableError,
    `already holds ${RUNSC_MAX_SESSIONS} sandbox sessions`,
  );
  assertEquals(runner.spawns.length, RUNSC_MAX_SESSIONS);
  // An existing session is still usable at the bound.
  await runtime.run({ argv: ["/bin/true"], session: "s0" });
  await runtime.close();
});

test("a session whose container died is reported lost once, then starts empty", async () => {
  // `kill -9 1` inside a session used to leave the name unusable for the
  // rest of the run, each call failing as if the command had.
  const runner = new FakeRunscRunner();
  const runtime = new RunscSandboxRuntime(config(), runner);
  await runtime.run({ argv: ["/bin/true"], session: "build" });
  const [first] = runtime.sessionContainerIds();
  runner.exits.get(first)!(137);
  await new Promise((r) => setTimeout(r, 0));
  const execsBefore = runner.execIds.length;
  await assertRejects(
    () => runtime.run({ argv: ["/bin/true"], session: "build" }),
    SandboxSessionUnavailableError,
    'session "build" ended',
  );
  // Nothing was executed in the dead container, and it was cleaned up.
  assertEquals(runner.execIds.length, execsBefore);
  assert(runner.deleted.has(first));
  assertEquals(runtime.sessionContainerIds(), []);
  // Named again, it is a new, empty session under a new id.
  await runtime.run({ argv: ["/bin/true"], session: "build" });
  const [second] = runtime.sessionContainerIds();
  assert(second !== first);
  assertEquals(runner.execIds[runner.execIds.length - 1], second);
  await runtime.close();
});

test("a session start that fails at once does not wait out the start timeout", async () => {
  // With a bad rootfs a fresh call failed in 73 ms while a session waited
  // its whole 30 s budget.
  const runner = new FakeRunscRunner();
  const base = FakeRunscRunner.prototype.spawn;
  runner.spawn = function (this: FakeRunscRunner, request) {
    const handle = base.call(this, request);
    this.exits.get(request.args[request.args.length - 1])!(128);
    return handle;
  };
  const baseRun = FakeRunscRunner.prototype.run;
  runner.run = function (this: FakeRunscRunner, request) {
    if (request.args.includes("state")) {
      this.requests.push(request);
      return Promise.resolve({ stdout: "", stderr: "gone", exitCode: 128 });
    }
    return baseRun.call(this, request);
  };
  const runtime = new RunscSandboxRuntime(
    config({ sessionStartTimeoutMs: 20_000 }),
    runner,
  );
  const started = Date.now();
  await assertRejects(
    () => runtime.run({ argv: ["/bin/true"], session: "bad" }),
    SandboxSessionUnavailableError,
    "exited with code 128 before it was running",
  );
  assert(Date.now() - started < 5_000, "waited for the timeout");
  await runtime.close();
});

test("a session call that times out takes the session down with it", async () => {
  // The timeout stopped the host side of the exec only: `ps` in the next
  // call showed the command still running, with the workspace and network.
  const runner = new FakeRunscRunner();
  const runtime = new RunscSandboxRuntime(config(), runner);
  await runtime.run({ argv: ["/bin/true"], session: "build" });
  const [cid] = runtime.sessionContainerIds();
  runner.execError = new ProcessTimeoutError("runsc exec", 1500);
  await assertRejects(
    () =>
      runtime.run({ argv: ["sleep", "99"], session: "build", timeoutMs: 1500 }),
    ProcessTimeoutError,
  );
  assert(runner.killed.includes(`${cid}:SIGKILL`));
  assert(runner.deleted.has(cid));
  assertEquals(runtime.sessionContainerIds(), []);
  // The model is told, once, that what it left in the session is gone.
  runner.execError = undefined;
  await assertRejects(
    () => runtime.run({ argv: ["/bin/true"], session: "build" }),
    SandboxSessionUnavailableError,
    "a command in it timed out",
  );
  await runtime.run({ argv: ["/bin/true"], session: "build" });
  assert(runtime.sessionContainerIds()[0] !== cid);
  await runtime.close();
});

test("a session call's missing CFC result is denied, as a fresh call's is", async () => {
  const runner = new FakeRunscRunner();
  runner.execWritesResult = false;
  const runtime = new RunscSandboxRuntime(config(), runner);
  const result = await runtime.run({ argv: ["/bin/true"], session: "s" });
  assertEquals(result.cfcResult?.stdout.policy, "denied");
  assertEquals(
    result.cfcResult?.diagnostics?.[0]?.code,
    "runsc_cfc_result_fd_unreadable",
  );
  await runtime.close();
});

test("a session call without a policy asks for no result and reports none", async () => {
  const runner = new FakeRunscRunner();
  const runtime = new RunscSandboxRuntime(
    config({ cfcPolicyPath: undefined }),
    runner,
  );
  const result = await runtime.run({
    argv: ["/bin/true"],
    session: "s",
    cfcInvocationContext: await context("observe"),
  });
  const exec = runner.requests.find((r) =>
    r.command === "/bin/sh" && r.args.includes("exec")
  )!;
  assert(!exec.args.includes("--cfc-result-fd"));
  assert(!exec.args.includes("--cfc-invocation-context-fd"));
  assertEquals(exec.args[3], "/dev/null");
  assertEquals(exec.args[4], "/dev/null");
  assertEquals(result.cfcResult, undefined);
  await runtime.close();
});

test("a fresh call hands runsc its context as a file and no context flag without one", async () => {
  const runner = new FakeRunscRunner();
  const seen: string[] = [];
  const base = FakeRunscRunner.prototype.run;
  runner.run = async function (this: FakeRunscRunner, request) {
    if (request.command === "/bin/sh" && request.args[3] !== "/dev/null") {
      seen.push(await Deno.readTextFile(request.args[3]));
    }
    return await base.call(this, request);
  };
  const runtime = new RunscSandboxRuntime(config(), runner);
  await runtime.run({
    argv: ["/bin/true"],
    cfcInvocationContext: await context("enforce-strict"),
  });
  assertEquals(seen.length, 1);
  assertEquals(JSON.parse(seen[0]).cfcEnforcementMode, "enforce-strict");
  await runtime.run({ argv: ["/bin/true"] });
  const bare = runner.requests.filter((r) => r.command === "/bin/sh")[1];
  assert(!bare.args.includes("--cfc-invocation-context-fd"));
  assertEquals(bare.args[3], "/dev/null");
});

test("an enforcing call is refused by a runtime that has no policy, engine or no engine", async () => {
  // The engine refuses such a run at its start, but a runtime constructed
  // or injected directly ran an enforce-strict call with its labels dropped
  // and no result; the docker runtime refuses per call.
  const runner = new FakeRunscRunner();
  const runtime = new RunscSandboxRuntime(
    config({ cfcPolicyPath: undefined }),
    runner,
  );
  for (const session of [undefined, "build"]) {
    const result = await runtime.run({
      argv: ["/bin/true"],
      cfcInvocationContext: await context("enforce-strict"),
      ...(session !== undefined ? { session } : {}),
    });
    assertEquals(result.exitCode, 125);
    assertMatch(result.stderr, /has no CFC policy/);
    assertEquals(result.cfcResult, undefined);
  }
  assertEquals(runner.requests.length, 0);
  assertEquals(runner.spawns.length, 0);
  // Observing calls are untouched.
  const observed = await runtime.run({
    argv: ["/bin/true"],
    cfcInvocationContext: await context("observe"),
  });
  assertEquals(observed.exitCode, 0);
});

test("the floor holds for every enforcing mode", () => {
  for (const mode of ["enforce-explicit", "enforce-strict"] as const) {
    assertThrows(
      () => assertRunscCfcPolicyForMode(mode, { cfcPolicyPath: undefined }),
      Error,
      "requires the runsc sandbox to run with a CFC policy",
    );
  }
});

test("what decides the sandbox's labels and contents is refused inside a writable mount", async () => {
  // A policy in the workspace was rewritten from inside one container, and
  // the next container read a labelled file as public.
  // By its real path, which is how an accepted path is returned.
  const root = await Deno.realPath(
    await Deno.makeTempDir({ prefix: "runsc-trusted-" }),
  );
  try {
    const workspace = join(root, "ws");
    const readonlyDir = join(root, "ro");
    const writableDir = join(root, "rw");
    for (const d of [workspace, readonlyDir, writableDir]) await Deno.mkdir(d);
    const base = {
      workspaceHostPath: workspace,
      runscBinary: RUNSC,
      rootfs: "/images/kitchensink",
      scratchDir: scratch(),
      platform: "linux" as const,
      additionalMounts: [
        {
          kind: "host-bind" as const,
          name: "ro",
          hostPath: readonlyDir,
          sandboxPath: "/ro",
          readOnly: true,
        },
        {
          kind: "host-bind" as const,
          name: "rw",
          hostPath: writableDir,
          sandboxPath: "/rw",
          readOnly: false,
        },
      ],
    };
    for (const dir of [workspace, writableDir]) {
      assertThrows(
        () =>
          resolveRunscSandboxConfig({
            ...base,
            cfcPolicyPath: join(dir, "policy.json"),
          }),
        Error,
        "CFC policy",
      );
      assertThrows(
        () => resolveRunscSandboxConfig({ ...base, rootfs: join(dir, "img") }),
        Error,
        "sandbox rootfs",
      );
      assertThrows(
        () =>
          resolveRunscSandboxConfig({
            ...base,
            runscBinary: join(dir, "runsc"),
          }),
        Error,
        "runsc binary",
      );
    }
    // Through a symlink as well: compared by real path.
    await Deno.symlink(workspace, join(root, "link"));
    assertThrows(
      () =>
        resolveRunscSandboxConfig({
          ...base,
          cfcPolicyPath: join(root, "link", "policy.json"),
        }),
      Error,
      "lies inside the writable mount",
    );
    // A read-only mount cannot rewrite it.
    const ok = resolveRunscSandboxConfig({
      ...base,
      cfcPolicyPath: join(readonlyDir, "policy.json"),
    });
    assertEquals(ok.cfcPolicyPath, join(readonlyDir, "policy.json"));
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

test("the scratch check covers the mount root itself and, on macOS, its other spellings", async () => {
  const root = await Deno.makeTempDir({ prefix: "runsc-scratch-case-" });
  try {
    // Neither directory exists yet, so nothing on disk resolves their case.
    const workspace = join(root, "Work", "Sub");
    const base = {
      workspaceHostPath: workspace,
      runscBinary: RUNSC,
      rootfs: "/images/k",
    };
    assertThrows(
      () =>
        resolveRunscSandboxConfig({
          ...base,
          platform: "linux",
          scratchDir: workspace,
        }),
      Error,
      "lies inside the mount",
    );
    // On a case-insensitive volume this is the workspace's child once both
    // are created.
    const other = join(root, "Work", "SUB", "scratch");
    assertThrows(
      () =>
        resolveRunscSandboxConfig({
          ...base,
          platform: "darwin",
          scratchDir: other,
        }),
      Error,
      "lies inside the mount",
    );
    // On Linux those are different directories.
    resolveRunscSandboxConfig({
      ...base,
      platform: "linux",
      scratchDir: other,
    });
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

test("mount, root and user validation matches what the docker runtime refuses", () => {
  const bind = (sandboxPath: string, name = "b") => ({
    kind: "host-bind" as const,
    name,
    hostPath: "/host/" + name,
    sandboxPath,
  });
  // Two mounts at the very same path: the later shadows the earlier.
  assertThrows(
    () => config({ additionalMounts: [bind("/workspace")] }),
    Error,
    "sandbox roots overlap",
  );
  assertThrows(
    () => config({ additionalMounts: [bind("/x", "a"), bind("/x", "b")] }),
    Error,
    "sandbox roots overlap",
  );
  // A root at `/` contains every path.
  assertThrows(
    () => config({ workspaceMountPath: "/" }),
    Error,
    "must not be the sandbox root",
  );
  assertThrows(
    () => config({ additionalMounts: [bind("/")] }),
    Error,
    "must not be the sandbox root",
  );
  // A user name would reach the spec as NaN and run as root.
  for (const user of ["nobody", "nobody:nogroup", "", "1e3:0x10", "1000:"]) {
    assertThrows(
      () => config({ containerUser: user }),
      Error,
      "container user must be numeric",
    );
  }
  assertEquals(config({ containerUser: "1000:100" }).containerUser, "1000:100");
  // Defaults: a host bind is read-only unless it says otherwise; the fabric
  // mount defaults as it does under docker.
  const c = config({
    additionalMounts: [
      bind("/data"),
      { kind: "fabric-fuse", hostPath: "/host/fabric" },
    ],
  });
  assertEquals(c.additionalMounts.map((m) => m.readOnly), [true, false]);
  // Frozen down to each mount.
  assertThrows(() => {
    (c.additionalMounts[0] as { hostPath: string }).hostPath = "/elsewhere";
  }, TypeError);
});

test("the spec isolates every namespace and bounds the tmpfs it gives the call", async () => {
  const runner = new FakeRunscRunner();
  let specText = "";
  const base = FakeRunscRunner.prototype.run;
  runner.run = async function (this: FakeRunscRunner, request) {
    if (request.command === "/bin/sh" && request.args.includes("run")) {
      const bundle = request.args[request.args.indexOf("--bundle") + 1];
      specText = await Deno.readTextFile(join(bundle, "config.json"));
    }
    return await base.call(this, request);
  };
  const runtime = new RunscSandboxRuntime(config(), runner);
  await runtime.run({ argv: ["/bin/true"] });
  const spec = JSON.parse(specText);
  assertEquals(
    spec.linux.namespaces.map((n: { type: string }) => n.type).sort(),
    ["ipc", "mount", "network", "pid", "uts"],
  );
  const tmp = spec.mounts.find((m: { destination: string }) =>
    m.destination === "/tmp"
  );
  assert(tmp.options.some((o: string) => /^size=\d+[km]$/.test(o)));
});

test("the spec gives a container on the host's network no network namespace of its own", async () => {
  // With one, runsc makes it empty and the container has its loopback alone,
  // whatever `--network=host` asked for.
  const specs: string[] = [];
  const runner = new FakeRunscRunner();
  const base = FakeRunscRunner.prototype.run;
  runner.run = async function (this: FakeRunscRunner, request) {
    if (request.command === "/bin/sh" && request.args.includes("run")) {
      const bundle = request.args[request.args.indexOf("--bundle") + 1];
      specs.push(await Deno.readTextFile(join(bundle, "config.json")));
    }
    return await base.call(this, request);
  };
  for (const networkMode of ["host", "none", "sandbox"] as const) {
    await new RunscSandboxRuntime(config({ networkMode }), runner).run({
      argv: ["/bin/true"],
    });
  }
  assertEquals(
    specs.map((text) =>
      JSON.parse(text).linux.namespaces.map((n: { type: string }) => n.type)
        .includes("network")
    ),
    [false, true, true],
  );
});

test("a rootless runtime runs every runsc command, control commands included, with `--rootless`", async () => {
  for (const rootless of [true, false]) {
    const runner = new FakeRunscRunner();
    const runtime = new RunscSandboxRuntime(config({ rootless }), runner);
    await runtime.runShell({ command: "echo hi" });

    // The call itself, run through the shell that opens its descriptors, and
    // the control commands that take its container down after it.
    const runscArgs = runner.requests.map((request) =>
      request.command === "/bin/sh" ? request.args.slice(6) : request.args
    );
    assert(runscArgs.length > 1, "the call and the control commands after it");
    assertEquals(
      runscArgs.map((args) => args.includes("--rootless")),
      runscArgs.map(() => rootless),
    );
  }
});

/** The `pasta` the pasta cases configure. Nothing is there, as for RUNSC. */
const PASTA = "/opt/passt/bin/pasta";

/** The `unshare` root's pasta runs under in those cases; nothing is there. */
const UNSHARE = "/opt/util-linux/bin/unshare";

/** The `setpriv` that ties what pasta runs to pasta; nothing is there. */
const SETPRIV = "/opt/util-linux/bin/setpriv";

/**
 * A configuration with pasta's network, as the Linux default's is for a run
 * that forwards host ports or is granted the internet.
 */
const pastaConfig = (
  overrides: Partial<Parameters<typeof resolveRunscSandboxConfig>[0]> = {},
) =>
  config({
    networkMode: "sandbox",
    networkHelper: PASTA,
    setpriv: SETPRIV,
    ...overrides,
  });

/**
 * A runner that hands the fake what a command run under pasta runs, and
 * keeps every command it was given as it was given, with the spec of each
 * container started and the request that started it. Pasta is to be given
 * `pastaOwnArgs` first, what a run that forwards no port and is not granted
 * the internet gives it unless the case says otherwise.
 */
class UnderPasta implements ProcessRunner {
  readonly fake = new FakeRunscRunner();
  readonly given: { command: string; args: string[] }[] = [];
  readonly specs: string[] = [];
  readonly started: ProcessRunRequest[] = [];

  readonly #pastaOwnArgs: readonly string[];

  /**
   * Constructs an instance that expects pasta to be given `pastaOwnArgs`
   * first.
   */
  constructor(pastaOwnArgs: readonly string[] = pastaArgs([], false)) {
    this.#pastaOwnArgs = pastaOwnArgs;
  }

  async #unwrap<T extends { command: string; args: string[] }>(
    request: T,
  ): Promise<T> {
    this.given.push({ command: request.command, args: [...request.args] });
    if (request.command !== PASTA && request.command !== UNSHARE) {
      return request;
    }
    const [command, ...args] = this.#underPasta(request.command, request.args);
    const bundle = args[args.indexOf("--bundle") + 1];
    this.specs.push(await Deno.readTextFile(join(bundle, "config.json")));
    return { ...request, command, args };
  }

  async run(request: ProcessRunRequest): Promise<ProcessRunResult> {
    this.started.push(request);
    return await this.fake.run(await this.#unwrap(request));
  }

  spawn(request: ProcessSpawnRequest): ProcessHandle {
    this.given.push({ command: request.command, args: [...request.args] });
    const [command, ...args] = this.#underPasta(request.command, request.args);
    return this.fake.spawn({ ...request, command, args });
  }

  /**
   * Checks what pasta is given, run as `command`, which is pasta itself or
   * the `unshare` root's pasta runs under, and that pasta runs its command
   * under `setpriv`, and returns the command `setpriv` runs.
   */
  #underPasta(command: string, given: readonly string[]): string[] {
    const throughUnshare = command === UNSHARE;
    this.unshared.push(throughUnshare);
    if (throughUnshare) {
      assertEquals(given.slice(0, UNSHARE_ARGS.length + 2), [
        ...UNSHARE_ARGS,
        "--",
        PASTA,
      ]);
    } else {
      assertEquals(command, PASTA);
    }
    const args = throughUnshare ? given.slice(UNSHARE_ARGS.length + 2) : given;
    const end = args.indexOf("--");
    const own = args.slice(0, end);
    assertEquals(own.slice(0, this.#pastaOwnArgs.length), [
      ...this.#pastaOwnArgs,
    ]);
    const rest = own.slice(this.#pastaOwnArgs.length);
    const log = rest.indexOf("--log-file");
    assertMatch(rest[log + 1], /\/pasta\.log$/);
    this.pastaFlags.push(rest.filter((_, i) => i !== log && i !== log + 1));
    const run = args.slice(end + 1);
    assertEquals(run.slice(0, SETPRIV_ARGS.length + 2), [
      SETPRIV,
      ...SETPRIV_ARGS,
      "--",
    ]);
    return run.slice(SETPRIV_ARGS.length + 2);
  }

  /** What pasta was given beyond its own arguments and its log file. */
  readonly pastaFlags: string[][] = [];

  /** Whether each command pasta ran ran under `unshare`. */
  readonly unshared: boolean[] = [];
}

/** The runsc `--root` a command the fake ran was given. */
const rootOf = (args: readonly string[]): string =>
  args[args.indexOf("--root") + 1];

test("under pasta, a call starts its container in pasta's namespace, on that namespace as runsc's host network, with a hosts file naming the container's loopback as the host", async () => {
  const runner = new UnderPasta();
  const c = pastaConfig({ unshare: UNSHARE });
  const runtime = new RunscSandboxRuntime(c, runner);

  const result = await runtime.runShell({ command: "echo hi" });

  assertEquals(result.exitCode, 0);
  const [call, ...control] = runner.given;
  assertEquals(call.command, UNSHARE);
  assert(call.args.includes("--network=host"));
  assert(!call.args.includes("--network=sandbox"));
  // No control command follows it from out here: the container's state
  // records pids of pasta's PID namespace, which out here are others'.
  assertEquals(control, []);
  const spec = JSON.parse(runner.specs[0]);
  assertEquals(
    spec.linux.namespaces.map((n: { type: string }) => n.type).sort(),
    ["ipc", "mount", "pid", "uts"],
  );
  const hosts = spec.mounts.find((m: { destination: string }) =>
    m.destination === "/etc/hosts"
  );
  assertEquals(hosts, {
    destination: "/etc/hosts",
    type: "bind",
    source: join(c.scratchDir, "hosts"),
    options: ["rbind", "ro"],
  });
  assertEquals(await Deno.readTextFile(hosts.source), PASTA_HOSTS_FILE);
  // Pasta listens there on each forwarded port, and the gateway does not
  // lead to the host.
  assertMatch(PASTA_HOSTS_FILE, /^127\.0\.0\.1\thost\.docker\.internal$/m);
  assert(!PASTA_HOSTS_FILE.includes("10.0.2.2"));
  // The gateway is the container's resolver, whatever the rootfs holds.
  const resolv = spec.mounts.find((m: { destination: string }) =>
    m.destination === "/etc/resolv.conf"
  );
  assertEquals(resolv, {
    destination: "/etc/resolv.conf",
    type: "bind",
    source: join(c.scratchDir, "resolv.conf"),
    options: ["rbind", "ro"],
  });
  assertEquals(await Deno.readTextFile(resolv.source), "nameserver 10.0.2.2\n");
});

test("under pasta, a call's stderr is given from after the line its shell writes before runsc starts", async () => {
  const pastaSays = "Couldn't get any nameserver address\n";
  /**
   * A runner under pasta whose pasta writes a warning, then whose shell
   * writes its start mark (its `$0`), then whose command writes `own`.
   */
  class NoisyPasta extends UnderPasta {
    constructor(readonly own: string, readonly marks = true) {
      super();
    }
    override async run(request: ProcessRunRequest): Promise<ProcessRunResult> {
      const result = await super.run(request);
      const shell = this.fake.requests.at(-1)!;
      const mark = this.marks ? `${shell.args[2]}\n` : "";
      return { ...result, stderr: pastaSays + mark + this.own };
    }
  }

  const quiet = new NoisyPasta("");
  const result = await new RunscSandboxRuntime(pastaConfig(), quiet)
    .runShell({ command: "echo hi" });
  assertEquals([result.exitCode, result.stderr], [0, ""]);
  const shell = quiet.fake.requests.at(-1)!;
  assertMatch(shell.args[1], /^printf '%s\\n' "\$0" >&2; exec 3</);
  assertMatch(shell.args[2], /^cf-harness-call:/);

  // What the command writes stays, pasta's own words included.
  const own = await new RunscSandboxRuntime(
    pastaConfig(),
    new NoisyPasta(pastaSays),
  ).runShell({ command: "echo hi" });
  assertEquals(own.stderr, pastaSays);

  // A pasta that stopped before its command wrote no mark: all it said stays.
  const stopped = await new RunscSandboxRuntime(
    pastaConfig(),
    new NoisyPasta("", false),
  ).runShell({ command: "echo hi" });
  assertEquals(stopped.stderr, pastaSays);

  // Not under pasta, the shell writes no mark and nothing is taken.
  const plain = new FakeRunscRunner();
  plain.runResult = { stderr: pastaSays };
  const direct = await new RunscSandboxRuntime(config({}), plain)
    .runShell({ command: "echo hi" });
  assertEquals(direct.stderr, pastaSays);
  const directShell = plain.requests.find((r) => r.command === "/bin/sh")!;
  assertEquals(directShell.args.slice(1, 3), [
    'exec 3<"$1" 4>"$2"; shift 2; exec "$@"',
    "sh",
  ]);
});

test("under pasta, a call that is not granted the internet gives pasta the forwarded host ports alone and no outward interface", async () => {
  const forwarding = [
    "--quiet",
    "-4",
    "-t",
    "none",
    "-u",
    "none",
    "-T",
    "8000,9000",
    "-U",
    "none",
    "--no-dhcp",
    "--no-ndp",
    "--no-dhcpv6",
    "--no-ra",
  ];
  assertEquals(pastaArgs([8000, 9000], false), forwarding);
  // Listed twice, forwarded once.
  const c = pastaConfig({ forwardedHostPorts: [8000, 9000, 8000] });
  assertEquals(c.forwardedHostPorts, [8000, 9000]);
  const runner = new UnderPasta(forwarding);

  const result = await new RunscSandboxRuntime(c, runner).runShell({
    command: "echo hi",
  });

  assertEquals(result.exitCode, 0);
  assertEquals(runner.given[0].command, PASTA);
  assertEquals(runner.pastaFlags, [[]]);
});

test("under pasta, a call granted the internet gives pasta an outward interface whose gateway answers DNS and does not lead to the host", async () => {
  const granted = [
    "--quiet",
    "-4",
    "-t",
    "none",
    "-u",
    "none",
    "-T",
    "8000",
    "-U",
    "none",
    "--config-net",
    "-a",
    "10.0.2.15",
    "-n",
    "24",
    "-g",
    "10.0.2.2",
    "--no-map-gw",
    "--dns-forward",
    "10.0.2.2",
  ];
  assertEquals(pastaArgs([8000], true), granted);
  const c = pastaConfig({ forwardedHostPorts: [8000], internet: true });
  assertEquals(c.internet, true);
  const runner = new UnderPasta(granted);

  const result = await new RunscSandboxRuntime(c, runner).runShell({
    command: "echo hi",
  });

  assertEquals(result.exitCode, 0);
  assertEquals(runner.pastaFlags, [[]]);
});

test("under pasta, a call that forwards an empty list of host ports reaches no port of the host's loopback, with or without the internet", () => {
  for (const internet of [false, true]) {
    const args = pastaArgs([], internet);

    assertEquals(args[args.indexOf("-T") + 1], "none");
    assertEquals(args.includes("--config-net"), internet);
  }
});

test("a configuration refuses an internet grant its network cannot honor, and a `sandbox` network on macOS without one", () => {
  // Linux's own `sandbox` network, without pasta, is loopback alone.
  for (const networkMode of ["none", "host", "sandbox"] as const) {
    assertThrows(
      () => config({ networkMode, internet: true }),
      Error,
      "an internet grant is honored by pasta's network and the macOS VM's " +
        `alone, and this configuration names neither: the \`${networkMode}\` ` +
        "network, with no pasta",
    );
  }
  assertEquals(config({ networkMode: "sandbox" }).internet, undefined);
  // The macOS VM's network reaches the internet, so it has to be granted.
  assertThrows(
    () => config({ networkMode: "sandbox", platform: "darwin" }),
    Error,
    "on macOS the `sandbox` network is the VM's, which reaches the " +
      "internet, and this configuration does not grant the internet",
  );
  assertEquals(
    config({ networkMode: "sandbox", platform: "darwin", internet: true })
      .internet,
    true,
  );
});

test("a configuration refuses forwarded host ports where no pasta would forward them, and a port that is not a port number", () => {
  for (
    const overrides of [
      { forwardedHostPorts: [8000] },
      {
        networkHelper: PASTA,
        setpriv: SETPRIV,
        networkMode: "none" as const,
        forwardedHostPorts: [8000],
      },
    ]
  ) {
    assertThrows(
      () => config(overrides),
      Error,
      "forwarded host ports are forwarded by pasta, which this " +
        "configuration does not run",
    );
  }
  for (const port of [0, 65536, 1.5, -80]) {
    assertThrows(
      () => pastaConfig({ forwardedHostPorts: [port] }),
      Error,
      `forwarded host port must be a port number from 1 to 65535: \`${port}\``,
    );
  }
});

test("under pasta, root keeps root in a network namespace alone and a mount namespace of unshare's, and a user that is not root gets pasta's user namespace", async () => {
  for (
    const [unshare, rootless] of [
      [UNSHARE, false],
      [undefined, true],
      // A `runsc` named for a user that is not root runs as it is.
      [undefined, false],
    ] as const
  ) {
    const runner = new UnderPasta();
    await new RunscSandboxRuntime(
      pastaConfig({ ...(unshare !== undefined ? { unshare } : {}), rootless }),
      runner,
    ).runShell({ command: "echo hi" });

    assertEquals(runner.pastaFlags, [
      unshare !== undefined ? [...PASTA_ROOT_ARGS] : [],
    ]);
    assertEquals(runner.unshared, [unshare !== undefined]);
  }
});

test("under pasta, a call is refused, starting nothing, where no setpriv was given", async () => {
  const runner = new UnderPasta();
  const runtime = new RunscSandboxRuntime(
    config({ networkMode: "sandbox", networkHelper: PASTA, unshare: UNSHARE }),
    runner,
  );

  await assertRejects(
    () => runtime.runShell({ command: "echo hi" }),
    Error,
    "since no `setpriv` was given to tie it to pasta",
  );
  assertEquals(runner.given, []);
});

test("under pasta, each call keeps its container's state in a root of its own, which goes when the call does, however it ends", async () => {
  for (const ending of ["exits", "times out"] as const) {
    const runner = new UnderPasta();
    const c = pastaConfig({ rootless: true });
    const runtime = new RunscSandboxRuntime(c, runner);
    const base = runner.fake.run.bind(runner.fake);
    // As a `runsc run` killed with its namespace does, the fake leaves its
    // container's state behind.
    runner.fake.run = async (request) => {
      const root = rootOf(request.args);
      await Deno.mkdir(root, { recursive: true });
      await Deno.writeTextFile(join(root, "container.state"), "{}");
      if (ending === "times out") {
        throw new ProcessTimeoutError("pasta", 1000);
      }
      return await base(request);
    };

    const calls = await Promise.allSettled([
      runtime.runShell({ command: "echo one" }),
      runtime.runShell({ command: "echo two" }),
    ]);
    for (const call of calls) {
      if (ending === "times out") {
        assert(
          call.status === "rejected" &&
            call.reason instanceof ProcessTimeoutError,
        );
      } else {
        assert(call.status === "fulfilled" && call.value.exitCode === 0);
      }
    }

    const roots = runner.started.map((request) => rootOf(request.args));
    assertEquals(new Set(roots).size, 2);
    for (const root of roots) {
      assertEquals(join(root, ".."), join(c.scratchDir, "state"));
      await assertRejects(() => Deno.stat(root), Deno.errors.NotFound);
    }
    await runtime.close();
    await assertRejects(() => Deno.stat(c.scratchDir), Deno.errors.NotFound);
  }
});

test("under pasta, closing the runtime stops a call in flight through pasta, and waits for it to end before taking its scratch directory down", async () => {
  const runner = new UnderPasta();
  const c = pastaConfig({ rootless: true });
  const runtime = new RunscSandboxRuntime(c, runner);
  let running!: () => void;
  const inFlight = new Promise<void>((resolve) => (running = resolve));
  // Pasta ending is slow next to all a close does: many reads of the file
  // system go by before the state its `runsc run` left is there.
  const ending = async (root: string): Promise<void> => {
    for (let read = 0; read < 50; read += 1) await Deno.stat(".");
    await Deno.mkdir(root, { recursive: true });
    await Deno.writeTextFile(join(root, "container.state"), "{}");
  };
  // The fake pasta runs until it is stopped, as a call that never ends would,
  // and ends as a SIGTERM ends pasta, with what its `runsc run` left in the
  // call's root, which `close()` must wait to see taken down; the run then
  // throws why it was stopped, as the process runner's does.
  runner.fake.run = (request) => {
    running();
    return new Promise<ProcessRunResult>((_, reject) => {
      request.signal?.addEventListener("abort", () => {
        ending(rootOf(request.args))
          .then(() => request.signal?.throwIfAborted())
          .catch(reject);
      });
    });
  };

  // What the call ended with, kept as it ends, since it ends inside close().
  let ended: unknown = undefined;
  runtime.runShell({ command: "sleep 600" }).then(
    (result) => (ended = result),
    (error: unknown) => (ended = error),
  );
  await inFlight;
  await runtime.close();

  assert(ended instanceof Error, "the call ended before close() returned");
  assertEquals(
    ended.message,
    "the sandbox runtime closed while the call was running",
  );
  assertEquals(runner.started.map((request) => request.signal?.aborted), [
    true,
  ]);
  await assertRejects(() => Deno.stat(c.scratchDir), Deno.errors.NotFound);
});

test("under pasta, closing the runtime takes its scratch directory down, hosts file and pasta's log included", async () => {
  const runner = new UnderPasta();
  const c = pastaConfig({ rootless: true });
  const runtime = new RunscSandboxRuntime(c, runner);
  await runtime.runShell({ command: "echo hi" });
  // pasta writes its log beside the hosts file; the fake runs no pasta.
  await Deno.writeTextFile(join(c.scratchDir, "pasta.log"), "");

  await runtime.close();

  await assertRejects(() => Deno.stat(c.scratchDir), Deno.errors.NotFound);
});

test("under pasta, no session is offered, and one asked for is refused, starting nothing", async () => {
  const runner = new UnderPasta();
  const runtime = new RunscSandboxRuntime(
    pastaConfig({ rootless: true }),
    runner,
  );

  assertEquals(runtime.describe().sessions, false);
  const refusal = await assertRejects(
    () => runtime.run({ argv: ["/bin/true"], session: "build" }),
    SandboxSessionUnavailableError,
    "not offered under pasta's network",
  );
  assertEquals(refusal.reason, "start-failed");
  assertEquals(runner.given, []);
  // Every other network mode keeps them.
  assertEquals(
    new RunscSandboxRuntime(
      pastaConfig({ networkMode: "none" }),
      runner,
    ).describe().sessions,
    true,
  );
});

test("a network other than runsc's own takes no pasta, whatever is configured", async () => {
  for (const networkMode of ["none", "host"] as const) {
    const runner = new UnderPasta();
    await new RunscSandboxRuntime(
      pastaConfig({ networkMode }),
      runner,
    ).runShell({ command: "echo hi" });

    assertEquals(runner.given[0].command, "/bin/sh");
    assert(runner.given[0].args.includes(`--network=${networkMode}`));
    assertEquals(rootOf(runner.given[0].args).endsWith("/state"), true);
  }
});

test("under pasta, a mount that covers the hosts file or the resolver configuration, or sits in either, is refused", () => {
  for (const sandboxPath of ["/etc/hosts", "/etc/resolv.conf", "/etc"]) {
    assertThrows(
      () =>
        pastaConfig({
          additionalMounts: [{
            kind: "host-bind",
            name: "etc",
            hostPath: "/tmp/elsewhere",
            sandboxPath,
            readOnly: true,
          }],
        }),
      Error,
      "where pasta's network binds the hosts file naming " +
        "`host.docker.internal` and the resolver configuration",
    );
  }
  // Without pasta's network the hosts file is the image's, and `/etc/hosts`
  // is a mount like any other.
  pastaConfig({
    networkMode: "none",
    additionalMounts: [{
      kind: "host-bind",
      name: "etc",
      hostPath: "/tmp/elsewhere",
      sandboxPath: "/etc/hosts",
      readOnly: true,
    }],
  });
});

test("executableOnPath finds an executable file in the first entry holding one, and nothing elsewhere", async () => {
  const dir = await Deno.realPath(
    await Deno.makeTempDir({ prefix: "runsc-path-" }),
  );
  try {
    for (const entry of ["a", "b", "c"]) await Deno.mkdir(join(dir, entry));
    // Not executable in the first entry, so passed over, as running it would.
    await Deno.writeTextFile(join(dir, "a", "pasta"), "");
    await Deno.writeTextFile(join(dir, "b", "pasta"), "#!/bin/sh\n", {
      mode: 0o755,
    });
    await Deno.writeTextFile(join(dir, "c", "pasta"), "#!/bin/sh\n", {
      mode: 0o755,
    });
    const path = ["a", "b", "c"].map((entry) => join(dir, entry)).join(":");

    assertEquals(executableOnPath("pasta", path), join(dir, "b", "pasta"));
    assertEquals(executableOnPath("slirp4netns", path), undefined);
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
});

test("a working directory outside the mounts is refused for fresh and session calls", async () => {
  const runner = new FakeRunscRunner();
  const runtime = new RunscSandboxRuntime(config(), runner);
  for (const session of [undefined, "build"]) {
    await assertRejects(
      () =>
        runtime.run({
          argv: ["/bin/true"],
          cwd: "/etc",
          ...(session !== undefined ? { session } : {}),
        }),
      SandboxPathEscapeError,
    );
  }
  assertEquals(runner.requests.length, 0);
  assertEquals(runner.spawns.length, 0);
  await runtime.close();
});

test("a run that throws still has its container deleted", async () => {
  const cfg = config();
  const runner = new ThrowingRunscRunner();
  const runtime = new RunscSandboxRuntime(cfg, runner);
  await assertRejects(() => runtime.run({ argv: ["true"] }), Error, "exploded");
  assert(
    runner.requests.some((r) =>
      r.args.slice(-3).join(" ").startsWith("delete --force c-run-abc-")
    ),
    "no delete --force after the throw",
  );
});

test("a call that close() catches writing its bundle starts no container, with pasta's network or without", async () => {
  for (const c of [config(), pastaConfig({ rootless: true })]) {
    const runner = new UnderPasta();
    const runtime = new RunscSandboxRuntime(c, runner);

    // Nothing of the call is started before its bundle is written, which
    // takes the file system, so close() begins while it is written.
    const call = runtime.runShell({ command: "echo hi" });
    const closing = runtime.close();

    await assertRejects(
      () => call,
      Error,
      "sandbox runtime closed before the call started",
    );
    await closing;
    assertEquals(
      runner.given.filter((request) => request.args.includes("run")),
      [],
    );
  }
});

test("close takes down a fresh call that is still in flight", async () => {
  // A call racing the close, or one whose run was interrupted, kept running
  // and writing to the workspace after close() had returned.
  const runner = new FakeRunscRunner();
  let release!: () => void;
  const blocked = new Promise<void>((r) => (release = r));
  let started!: () => void;
  const running = new Promise<void>((r) => (started = r));
  const base = FakeRunscRunner.prototype.run;
  runner.run = async function (this: FakeRunscRunner, request) {
    if (request.command === "/bin/sh" && request.args.includes("run")) {
      this.requests.push(request);
      started();
      await blocked;
      return { stdout: "", stderr: "", exitCode: 137 };
    }
    return await base.call(this, request);
  };
  const cfg = config();
  const runtime = new RunscSandboxRuntime(cfg, runner);
  const call = runtime.run({ argv: ["sleep", "99"] });
  await running;
  const cid = runner.requests[0].args[runner.requests[0].args.length - 1];
  await runtime.close();
  assert(runner.deleted.has(cid), "the in-flight container was not deleted");
  await assertRejects(() => Deno.stat(join(cfg.scratchDir, "bundles", cid)));
  release();
  await call;
});

test("the default scratch parent must be this user's private directory", async () => {
  // With TMPDIR unset the parent is a fixed name under /tmp: whoever owns it
  // can swap a bundle or a result under the run.
  const root = await Deno.makeTempDir({ prefix: "runsc-parent-" });
  try {
    const fresh = join(root, "fresh", "cf-harness-runsc");
    await verifyPrivateScratchParent(fresh);
    assertEquals((await Deno.lstat(fresh)).mode! & 0o777, 0o700);
    // Verified again, it is accepted as it is.
    await verifyPrivateScratchParent(fresh);

    const open = join(root, "open");
    await Deno.mkdir(open, { mode: 0o755 });
    await Deno.chmod(open, 0o755);
    await assertRejects(
      () => verifyPrivateScratchParent(open),
      Error,
      "not a private directory of this user",
    );

    const target = join(root, "target");
    await Deno.mkdir(target, { mode: 0o700 });
    const link = join(root, "link");
    await Deno.symlink(target, link);
    await assertRejects(
      () => verifyPrivateScratchParent(link),
      Error,
      "not a private directory of this user",
    );

    const file = join(root, "file");
    await Deno.writeTextFile(file, "");
    await assertRejects(() => verifyPrivateScratchParent(file));

    // Private in its mode, and someone else's: the mode says who may enter,
    // not whose it is, and its owner can open it to anyone afterwards.
    const mine = (await Deno.lstat(fresh)).uid!;
    await verifyPrivateScratchParent(fresh, () => Promise.resolve(mine));
    await assertRejects(
      () =>
        verifyPrivateScratchParent(
          fresh,
          (path) => Promise.resolve(path === fresh ? mine + 1 : mine),
        ),
      Error,
      "not a private directory of this user",
    );
    // Whose it is cannot be told: that is not a reason to take it.
    await assertRejects(
      () =>
        verifyPrivateScratchParent(
          fresh,
          () => Promise.reject(new Error("cannot tell whose this is")),
        ),
      Error,
      "cannot tell whose this is",
    );
  } finally {
    await Deno.remove(root, { recursive: true });
  }
  // Only the default is verified: an explicit scratch is the caller's.
  assertEquals(config().scratchParentToVerify, undefined);
  const byDefault = resolveRunscSandboxConfig({
    workspaceHostPath: "/tmp/workspace",
    runscBinary: RUNSC,
    rootfs: "/images/kitchensink",
    platform: "linux",
  });
  assertMatch(byDefault.scratchParentToVerify!, /\/cf-harness-runsc$/);
  assert(byDefault.scratchDir.startsWith(byDefault.scratchParentToVerify!));
});

test("a call that finds its session's container gone says so, rather than failing as a command", async () => {
  // Seen live: after `kill -9 1` in a session, the next call reached runsc
  // before the session's child had been reaped, and came back as exit 128
  // with runsc's own error, as if the model's command had failed.
  const runner = new FakeRunscRunner();
  const runtime = new RunscSandboxRuntime(config(), runner);
  await runtime.run({ argv: ["/bin/true"], session: "k" });
  const [cid] = runtime.sessionContainerIds();
  // The container is gone but its child has not been reaped yet.
  runner.deleted.add(cid);
  runner.runResult = {
    stdout: "",
    stderr: "loading container: file does not exist",
    exitCode: 128,
  };
  await assertRejects(
    () => runtime.run({ argv: ["/bin/true"], session: "k" }),
    SandboxSessionUnavailableError,
    'session "k" ended',
  );
  assertEquals(runtime.sessionContainerIds(), []);
  // Told once: the next call starts an empty session.
  runner.runResult = {};
  await runtime.run({ argv: ["/bin/true"], session: "k" });
  assert(runtime.sessionContainerIds()[0] !== cid);

  // A command that took the container down itself keeps its own result,
  // and the loss is reported on the next call.
  const [second] = runtime.sessionContainerIds();
  runner.deleted.add(second);
  runner.runResult = { stdout: "", stderr: "", exitCode: 137 };
  const killed = await runtime.run({ argv: ["kill", "-9", "1"], session: "k" });
  assertEquals(killed.exitCode, 137);
  runner.runResult = {};
  await assertRejects(
    () => runtime.run({ argv: ["/bin/true"], session: "k" }),
    SandboxSessionUnavailableError,
    "its container exited",
  );
  // An ordinary failing command leaves a live session alone.
  await runtime.run({ argv: ["/bin/true"], session: "k" });
  const [third] = runtime.sessionContainerIds();
  runner.runResult = { stdout: "", stderr: "nope", exitCode: 1 };
  assertEquals(
    (await runtime.run({ argv: ["false"], session: "k" })).exitCode,
    1,
  );
  assertEquals(runtime.sessionContainerIds(), [third]);
  await runtime.close();
});

describe("runsc", () => {
  describe("RunscSandboxRuntime", () => {
    it("refuses a session call whose session finished starting after the runtime closed, running nothing in it", async () => {
      const runner = new FakeRunscRunner();
      const runtime = new RunscSandboxRuntime(config(), runner);
      const call = runtime.run({ argv: ["/bin/true"], session: "late" });
      const closing = runtime.close();
      await expect(call).rejects.toThrow("sandbox runtime is closed");
      await closing;
      // The session's container started, and the close took it down.
      expect(runner.spawns.length).toBe(1);
      expect(runner.killed).toEqual([
        expect.stringMatching(/^s-run-abc-[0-9a-f]{8}-0001:SIGKILL$/),
      ]);
      expect(runner.execIds).toEqual([]);
    });

    it("keeps the result of a session call that failed as its container exited, asking runsc nothing, and reports the session lost on the next call", async () => {
      const runner = new FakeRunscRunner();
      const runtime = new RunscSandboxRuntime(config(), runner);
      await runtime.run({ argv: ["/bin/true"], session: "k" });
      const [cid] = runtime.sessionContainerIds();
      const base = runner.run.bind(runner);
      runner.run = async (request) => {
        const result = await base(request);
        // The command takes the container down with it before it returns.
        if (request.args.includes("exec")) runner.exits.get(cid!)!(137);
        return result;
      };
      runner.runResult = { stdout: "partial\n", stderr: "", exitCode: 1 };
      const before = runner.requests.length;

      const result = await runtime.run({ argv: ["false"], session: "k" });

      expect(result.exitCode).toBe(1);
      expect(result.stdout).toBe("partial\n");
      // The call, then straight to taking the container down: no `state`
      // asked of runsc whether the container still runs.
      const subcommands = runner.requests.slice(before).map((r) =>
        r.args.find((a) => ["exec", "state", "delete", "kill"].includes(a))
      );
      expect(subcommands.slice(0, 2)).toEqual(["exec", "delete"]);
      expect(runtime.sessionContainerIds()).toEqual([]);
      runner.runResult = {};
      await expect(runtime.run({ argv: ["/bin/true"], session: "k" })).rejects
        .toThrow('sandbox session "k" ended (its container exited)');
      await runtime.close();
    });

    it({
      name:
        "under pasta, fails a call with the error itself where its container's state cannot be removed",
      ignore: writesDespiteMode(),
      fn: async () => {
        const runner = new UnderPasta();
        const c = pastaConfig({ rootless: true });
        const runtime = new RunscSandboxRuntime(c, runner);
        const base = runner.fake.run.bind(runner.fake);
        runner.fake.run = async (request) => {
          const root = rootOf(request.args);
          await Deno.mkdir(root, { recursive: true });
          await Deno.writeTextFile(join(root, "container.state"), "{}");
          // Nothing may now be taken out of the directory the root is in.
          await Deno.chmod(join(root, ".."), 0o500);
          return await base(request);
        };
        try {
          await expect(runtime.runShell({ command: "echo one" })).rejects
            .toThrow(Deno.errors.PermissionDenied);
        } finally {
          await Deno.chmod(join(c.scratchDir, "state"), 0o700);
          await runtime.close();
        }
      },
    });
  });
});
