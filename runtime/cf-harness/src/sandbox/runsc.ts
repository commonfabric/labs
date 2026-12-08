import { isPrefixPath, pathsOverlap } from "@commonfabric/memory/v2/path";
import { PreviewService, publicServiceObservation } from "./preview-service.ts";
import {
  isAbsolute as isAbsoluteHostPath,
  join as joinHostPath,
  normalize as normalizeHostPath,
} from "@std/path";
import {
  isAbsolute as isAbsoluteSandboxPath,
  join as joinSandboxPath,
  normalize,
} from "@std/path/posix";

import { describeFailure } from "@commonfabric/js-values/describe-failure";
import type {
  CfcEnforcementMode,
  CfcSandboxResult,
} from "@commonfabric/runner/cfc";
import {
  CFC_ENFORCING_STRICTNESS,
  cfcEnforcementStrictness,
} from "@commonfabric/runner/cfc";

import { SandboxPathEscapeError } from "./errors.ts";
import {
  DenoProcessRunner,
  type ProcessHandle,
  type ProcessRunner,
  type ProcessRunRequest,
  type ProcessRunResult,
} from "./process-runner.ts";
import {
  cfcResultFromRunscSidecar,
  deniedCfcResult,
  type RunscCfcResultSidecar,
} from "./runsc-cfc-result.ts";
import {
  hiddenNameIgnoringProbes,
  hiddenNameSpellings,
  requireHiddenMountNames,
  spellsHiddenName,
} from "./hidden-names.ts";
import {
  type RunscNetworkMode,
  SANDBOX_SESSION_NAME_PATTERN,
  type SandboxAdditionalMount,
  type SandboxAdditionalMountConfig,
  type SandboxCommandRequest,
  type SandboxCommandResult,
  type SandboxPlatform,
  type SandboxRuntime,
  type SandboxRuntimeDescription,
  type SandboxRuntimeMountDescription,
  sandboxSessionsAllowedUnder,
  SandboxSessionUnavailableError,
  type SandboxShellRequest,
} from "./types.ts";

/**
 * The direct runsc sandbox: cf-harness writes an OCI bundle and runs `runsc`
 * itself, with no Docker between them. The same driver runs on Linux against
 * the linux runsc and on macOS against the darwin runsc, which forwards the
 * identical command line into its VM.
 *
 * Two shapes of call:
 *
 * - No session: one container per call. `runsc run` with the command as the
 *   container's init process; the CFC invocation context goes in on an
 *   inherited descriptor and the trusted result comes out on another, so no
 *   directory is registered anywhere and nothing is keyed by container id.
 *   About a hundred milliseconds of sandbox boot per call.
 * - A session: one long-lived container per (run, session name), started on
 *   first use as an attached `runsc run` child of this process and driven
 *   with `runsc exec` per call at about ten milliseconds. Its init reads a
 *   stdin pipe this process holds open, so the container ends when the
 *   harness does, a SIGKILL included. Sessions never share a sandbox: each
 *   gets a container id minted here, fixed in width, so no id is a prefix
 *   of another (runsc resolves abbreviated ids).
 *
 * No session is offered under pasta's network (see {@link pastaArgs}):
 * pasta starts what it runs in a PID namespace of its own, so a session's
 * container started under it records pids that `exec` and the control
 * commands, run outside pasta, cannot find.
 *
 * Sessions and CFC. A session call carries its own invocation context in on
 * fd 3 and gets a result out on fd 4, but that result is NOT a sound basis
 * for enforcement, and sessions are refused in enforcing modes:
 *
 * - the result is a snapshot taken when the exec'd process exits, while the
 *   call's output keeps draining and the session's background processes
 *   keep running, so labelled data can reach the output after a public
 *   result was computed (review, verified live);
 * - processes in one container share its PID namespace and tmpfs, and
 *   taint does not travel through metadata such as `/proc/<pid>/environ`
 *   or directory names, so one call can read what another call learned;
 * - once a tainted write reaches a sink in the container, every later
 *   result in that session carries the taint.
 *
 * In observe mode the result is reported for what it is, an observation.
 */

export const DEFAULT_RUNSC_BINARY = "runsc";
export const DEFAULT_RUNSC_WORKSPACE_MOUNT_PATH = "/workspace";
export const DEFAULT_RUNSC_SHELL = "/bin/sh";
/**
 * The network a configuration that names none has: a loopback of the
 * sandbox's own, and nothing outside the sandbox.
 */
export const DEFAULT_RUNSC_NETWORK_MODE: RunscNetworkMode = "none";
export const DEFAULT_RUNSC_FABRIC_MOUNT_PATH = "/fabric";
/**
 * Sessions live in memory: the rootfs overlay and `/tmp` of every session
 * come out of the one VM (or host) every run on the machine shares. Both
 * are bounded; a call past the session bound is refused recoverably.
 */
export const RUNSC_MAX_SESSIONS = 8;
export const RUNSC_TMPFS_SIZE = "512m";
/** How long a runsc control command (state, kill, delete) may take. */
export const RUNSC_CONTROL_TIMEOUT_MS = 15_000;
export const RUNSC_ROOTFS_ENV = "CF_HARNESS_SANDBOX_ROOTFS";
export const RUNSC_CFC_POLICY_ENV = "CF_HARNESS_RUNSC_CFC_POLICY";
export const RUNSC_BINARY_ENV = "CF_HARNESS_RUNSC_BINARY";

/**
 * The store the macOS runsc keeps its VM, images and daemon in when
 * `CFC_VM_HOME` does not name another.
 */
export const defaultDarwinCfcVmStore = (home: string): string =>
  joinHostPath(home, "Library", "Application Support", "cfc-vm");

/**
 * The store the macOS runsc uses, named the way it names one: `cfcVmHome`,
 * the value of `CFC_VM_HOME`, where that is set and not empty, and otherwise
 * the default store under `home`. `undefined` where neither names one.
 */
export const darwinCfcVmStore = (
  cfcVmHome: string | undefined,
  home: string | undefined,
): string | undefined =>
  cfcVmHome !== undefined && cfcVmHome !== ""
    ? cfcVmHome
    : home !== undefined && home !== ""
    ? defaultDarwinCfcVmStore(home)
    : undefined;

/** The image a macOS runsc store unpacks when it is installed, by its key. */
export const DARWIN_CFC_VM_IMAGE_KEY = "kitchensink";

/**
 * Where the macOS runsc `store` keeps the marker a bundle names as rootfs to
 * run from the block image `imageKey`.
 */
export const darwinCfcVmRootfs = (
  store: string,
  imageKey = DARWIN_CFC_VM_IMAGE_KEY,
): string => joinHostPath(store, "images", imageKey);

/**
 * The store gVisor's Linux installer writes under `home`: the `runsc` binary
 * in `bin/`, the CFC policy as `cfc-policy.json`, and each image unpacked to
 * a rootfs directory in `images/`.
 */
export const linuxRunscStore = (home: string): string =>
  joinHostPath(home, ".local", "share", "runsc-cfc");

/** The image a Linux runsc store unpacks when it is installed, by its key. */
export const LINUX_RUNSC_IMAGE_KEY = "kitchensink";

/** Where the Linux runsc `store` keeps the rootfs directory of `imageKey`. */
export const linuxRunscRootfs = (
  store: string,
  imageKey = LINUX_RUNSC_IMAGE_KEY,
): string => joinHostPath(store, "images", imageKey);

export type { RunscNetworkMode };

/**
 * What pasta is given beside {@link pastaArgs} for root: no user namespace
 * of its own, and root kept rather than dropped to `nobody`, since runsc then
 * runs as root inside it. Without a user namespace pasta mounts its own
 * `/proc` in the mount namespace it runs in, which would hide every process
 * of the host's from the host, so for root it runs in a mount namespace of
 * its own, which {@link UNSHARE_ARGS} makes. A process that is not root has
 * pasta make a user namespace, in which runsc's `--rootless` makes its own.
 */
export const PASTA_ROOT_ARGS: readonly string[] = [
  "--netns-only",
  "--runas",
  "0",
];

/** How `unshare` (util-linux) gives root's pasta a mount namespace of its own. */
export const UNSHARE_ARGS: readonly string[] = [
  "--mount",
  "--propagation",
  "private",
];

/**
 * How `setpriv` (util-linux) ties what pasta runs to pasta: SIGKILL when pasta
 * goes. Pasta starts its command as the first process of a PID namespace of
 * its own, and clears the parent-death signal it gave it before the command
 * starts, so a `runsc run` whose pasta is stopped (a timeout, a close) would
 * otherwise keep its container running. A SIGKILL to that first process ends
 * every process of the namespace, the container's included.
 */
export const SETPRIV_ARGS: readonly string[] = ["--pdeathsig", "KILL"];

/**
 * The gateway of a container under pasta that reaches the internet, where
 * DNS is answered. It does not lead to the host (`--no-map-gw`).
 */
export const PASTA_HOST_ADDRESS = "10.0.2.2";

/**
 * The line the driver's shell writes to a call's stderr under pasta before it
 * starts runsc, for the call `callId`. Pasta shares its stderr with the
 * command it runs, and writes to it before that command starts whatever its
 * flags say: root's two warnings about user mappings, and, under
 * `--no-map-gw` on a host whose nameservers are all on its loopback, that it
 * finds no nameserver address to hand the container, although the gateway
 * still answers DNS ({@link pastaArgs}). None of that is the call's output,
 * and what comes before this line is all of it.
 */
export const pastaStartMark = (callId: string): string =>
  `cf-harness-call:${callId}`;

/**
 * `stderr` from after the {@link pastaStartMark} line `mark`, and all of it
 * where there is none: pasta stopped before it started the command, and what
 * it wrote says why.
 */
export const afterPastaStart = (stderr: string, mark: string): string => {
  const at = stderr.indexOf(`${mark}\n`);
  return at === -1 ? stderr : stderr.slice(at + mark.length + 1);
};

/** Where a container under pasta gets its hosts file. */
export const PASTA_HOSTS_PATH = "/etc/hosts";

/** Where a container under pasta gets its resolver configuration. */
export const PASTA_RESOLV_PATH = "/etc/resolv.conf";

/**
 * The resolver configuration a container under pasta gets: the gateway,
 * where pasta answers DNS with the host's resolver for a container that
 * reaches the internet. A rootfs need not hold one, and one that does may
 * name a resolver the container cannot reach.
 */
export const PASTA_RESOLV_FILE = `nameserver ${PASTA_HOST_ADDRESS}\n`;

/**
 * The hosts file a container under pasta gets: `host.docker.internal` is the
 * container's own loopback, where pasta takes each forwarded port to the
 * host's. Where the run forwards none, nothing listens there, so the name
 * reaches no port of the host.
 */
export const PASTA_HOSTS_FILE = "127.0.0.1\tlocalhost\n" +
  "::1\tlocalhost ip6-localhost ip6-loopback\n" +
  "127.0.0.1\thost.docker.internal\n";

/**
 * What pasta is given for a container on Linux's `sandbox` network: a network
 * namespace of its own, whose loopback reaches `ports` of the host's loopback
 * and no other port of the host. Pasta forwards each port from the
 * container's loopback to the host's (`-T`), listening on it there, so that a
 * command in the container cannot listen on a forwarded port itself.
 *
 * The namespace has one other interface, which pasta translates to the
 * host's sockets. It is configured only where `internet` is true, which gives
 * the container a route to the internet and a resolver at the gateway. The
 * addresses are fixed, slirp's, IPv4 alone. The gateway does not lead to the
 * host (`--no-map-gw`), but the host's addresses on its other interfaces are
 * reached as any other destination is. Where `internet` is false the
 * interface stays down, pasta answers no DHCP, NDP or router advertisement on
 * it, and the namespace has no route but its loopback, so the kernel refuses
 * a connection to any other address, whatever program makes it. Nothing in
 * the sandbox can configure it: gVisor's host network neither brings an
 * interface up nor adds a route.
 *
 * Pasta's own messages go to a log file the runtime names, not into a call's
 * output, but for the few it writes to its stderr before the call's command
 * starts, which the call shares, and which the driver drops
 * ({@link afterPastaStart}).
 */
export const pastaArgs = (
  ports: readonly number[],
  internet: boolean,
): readonly string[] => [
  "--quiet",
  "-4",
  "-t",
  "none",
  "-u",
  "none",
  "-T",
  ports.length > 0 ? ports.join(",") : "none",
  "-U",
  "none",
  ...(internet
    ? [
      "--config-net",
      "-a",
      "10.0.2.15",
      "-n",
      "24",
      "-g",
      PASTA_HOST_ADDRESS,
      "--no-map-gw",
      // No `--dns` beside it: with one, pasta (passt 2024-02, Ubuntu
      // 24.04's) forwards queries to the address `--dns` names rather than
      // to the host's resolver, and none would be answered. Without it pasta
      // warns that it finds no nameserver to hand the container
      // (pastaStartMark).
      "--dns-forward",
      PASTA_HOST_ADDRESS,
    ]
    // Nothing on that interface is answered either, so nothing in the
    // container can learn an address or a route from pasta.
    : ["--no-dhcp", "--no-ndp", "--no-dhcpv6", "--no-ra"]),
];

export interface RunscSandboxConfig {
  /**
   * The runsc binary every command of the runtime executes, as the canonical
   * absolute path {@link canonicalHostPath} returns.
   */
  runscBinary: string;

  /**
   * The rootfs the bundle names, as a canonical absolute path. On Linux a
   * directory; on macOS the `<store>/images/<key>` marker the darwin runsc
   * maps to a block image.
   */
  rootfs: string;

  workspaceHostPath: string;
  workspaceMountPath: string;

  /** Whether the workspace is bound read-only; writable unless set. */
  workspaceReadOnly?: boolean;

  /**
   * Sandbox paths each covered by an empty read-only tmpfs, mounted over the
   * binds so that what a bind would show there is hidden.
   */
  maskedPaths?: readonly string[];

  shellPath: string;
  networkMode: RunscNetworkMode;
  additionalMounts: readonly SandboxAdditionalMount[];
  /** Global runsc flags placed before the subcommand, verbatim. */
  extraRunscArgs: readonly string[];
  /**
   * Whether every runsc command runs with `--rootless`: in a user namespace
   * of its own, mapping this process's user to root there. Linux's runsc
   * needs it where this process is not root.
   */
  rootless: boolean;
  /**
   * The `pasta` binary that gives a container the `sandbox` network on
   * Linux, as {@link pastaArgs} describes; absent where runsc's own
   * `sandbox` network is used as it is (the macOS `runsc` gives it the VM's
   * network), and read only under that network mode.
   */
  networkHelper?: string;
  /**
   * The `unshare` that gives pasta a mount namespace of its own where this
   * process is root, and that this process is root: given, pasta runs as
   * {@link PASTA_ROOT_ARGS} says, in that namespace; absent, pasta makes a
   * user namespace of its own. Read only where `networkHelper` is.
   */
  unshare?: string;
  /**
   * The `setpriv` that ties what pasta runs to pasta, as
   * {@link SETPRIV_ARGS} says; read only where `networkHelper` is, and
   * required there.
   */
  setpriv?: string;
  /**
   * The ports of the host's loopback a container under pasta reaches, and
   * the only ones, as {@link pastaArgs} says; none where absent. Given only
   * with `networkHelper` under the `sandbox` network mode.
   */
  forwardedHostPorts?: readonly number[];

  /**
   * Whether a container on the `sandbox` network reaches the internet: under
   * pasta, whether pasta gives it a route outward. Without pasta it is what
   * the `sandbox` network is, which is the VM's network on macOS and has to
   * be granted, and runsc's own loopback alone on Linux.
   */
  internet?: boolean;
  /**
   * CFC policy file, as a canonical absolute path; `--cfc` is passed exactly
   * when this is set.
   */
  cfcPolicyPath?: string;
  /** Host directory for bundles, contexts and results; private to the run. */
  scratchDir: string;
  /**
   * Set when `scratchDir` is the default: its parent, which the runtime
   * creates 0700 when absent and verifies is this user's and private before
   * first use.
   */
  scratchParentToVerify?: string;
  /** Distinguishes this run's sessions from every other run's. */
  runId: string;
  containerUser?: string;
  /** How long a session's container may take to report running. */
  sessionStartTimeoutMs: number;
}

export interface ResolveRunscSandboxConfigOptions {
  /**
   * The runsc binary: an absolute path, a path relative to the working
   * directory of this process, or a bare name to find on `PATH`. Default
   * {@link DEFAULT_RUNSC_BINARY}.
   */
  runscBinary?: string;

  rootfs?: string;
  workspaceHostPath: string;
  workspaceMountPath?: string;
  shellPath?: string;
  networkMode?: RunscNetworkMode;
  additionalMounts?: readonly SandboxAdditionalMountConfig[];
  extraRunscArgs?: readonly string[];
  /** Whether runsc runs with `--rootless`; see {@link RunscSandboxConfig}. */
  rootless?: boolean;
  /** The `pasta` binary; see {@link RunscSandboxConfig}. */
  networkHelper?: string;
  /** The `unshare` binary; see {@link RunscSandboxConfig}. */
  unshare?: string;
  /** The `setpriv` binary; see {@link RunscSandboxConfig}. */
  setpriv?: string;

  /** The host ports a container reaches; see {@link RunscSandboxConfig}. */
  forwardedHostPorts?: readonly number[];

  /** Whether a container reaches the internet; see {@link RunscSandboxConfig}. */
  internet?: boolean;

  cfcPolicyPath?: string;
  scratchDir?: string;
  runId?: string;
  containerUser?: string;

  /**
   * The home, and the value of `CFC_VM_HOME`, that the macOS `runsc` this
   * runs finds its store by. On macOS an unnamed rootfs is the kitchen-sink
   * image of that store, as `darwinCfcVmStore()` names it from these two, so
   * that it is in the store the shim runs from. On Linux an unnamed rootfs is
   * the kitchen-sink rootfs of the store under the home, as
   * `linuxRunscStore()` names it.
   */
  homeDir?: string;
  cfcVmHome?: string;

  platform?: SandboxPlatform;
  sessionStartTimeoutMs?: number;

  /**
   * A sentence added to the refusal of a binary, rootfs or policy that a
   * writable mount holds. An entrypoint that selected this runtime for a
   * caller who named none says so here, and how another is selected.
   */
  unnamedRuntimeNote?: string;
}

const normalizeSandboxRoot = (path: string): string => {
  const normalized = normalize(path);
  return normalized !== "/" && normalized.endsWith("/")
    ? normalized.slice(0, -1)
    : normalized;
};

const isWithinRoot = (root: string, path: string): boolean => {
  const normalizedRoot = normalizeSandboxRoot(root);
  const normalizedPath = normalizeSandboxRoot(path);
  return normalizedRoot === "/" || normalizedPath === normalizedRoot ||
    normalizedPath.startsWith(`${normalizedRoot}/`);
};

const requireAbsoluteHostPath = (label: string, path: string): string => {
  if (!isAbsoluteHostPath(path)) {
    throw new Error(`${label} must be an absolute host path: ${path}`);
  }
  return path;
};

const requireAbsoluteSandboxPath = (label: string, path: string): string => {
  if (!isAbsoluteSandboxPath(path)) {
    throw new Error(`${label} must be an absolute sandbox path: ${path}`);
  }
  const normalized = normalizeSandboxRoot(path);
  if (normalized === "/") {
    // A root at `/` contains every path, so every containment check the
    // tools make against the mounts would pass.
    throw new Error(`${label} must not be the sandbox root: ${path}`);
  }
  return normalized;
};

const resolveAdditionalMounts = (
  configs: readonly SandboxAdditionalMountConfig[],
): SandboxAdditionalMount[] =>
  configs.map((mount) => {
    if (mount.kind === "fabric-fuse") {
      return {
        kind: "fabric-fuse",
        hostPath: requireAbsoluteHostPath(
          "fabric mount host path",
          mount.hostPath,
        ),
        sandboxPath: requireAbsoluteSandboxPath(
          "fabric mount sandbox path",
          mount.sandboxPath ?? DEFAULT_RUNSC_FABRIC_MOUNT_PATH,
        ),
        readOnly: mount.readOnly ?? false,
      };
    }
    if (mount.name.trim() === "") {
      throw new Error("host bind mount name must be non-empty");
    }
    const hidden = requireHiddenMountNames(
      `host bind ${mount.name}`,
      mount.hidden ?? [],
    );
    return {
      kind: "host-bind",
      name: mount.name,
      hostPath: requireAbsoluteHostPath(
        `host bind ${mount.name} host path`,
        mount.hostPath,
      ),
      sandboxPath: requireAbsoluteSandboxPath(
        `host bind ${mount.name} sandbox path`,
        mount.sandboxPath,
      ),
      readOnly: mount.readOnly ?? true,
      // Frozen with the rest of the configuration: a name added once the
      // names are checked would be masked unchecked, `..` included.
      ...(hidden.length > 0 ? { hidden: Object.freeze([...hidden]) } : {}),
    };
  });

/**
 * How many symbolic links one path may lead through. A path that leads
 * through more is taken to loop, as the kernel takes it.
 */
const MAX_SYMBOLIC_LINKS = 40;

/** One name of a path being walked. */
interface PathPart {
  name: string;

  /** Whether the name was read out of a symbolic link's target. */
  fromLink: boolean;
}

/** Helper for `canonicalHostPath()`, which splits `path` into its names. */
const pathParts = (path: string, fromLink: boolean): PathPart[] =>
  path.split("/").filter((name) => name !== "").map((name) => ({
    name,
    fromLink,
  }));

/** The calls through which `canonicalHostPath()` reads the host's filesystem. */
export interface HostPathReader {
  /** What `path` itself is, as `Deno.lstatSync()` reports it. */
  lstat(path: string): Pick<Deno.FileInfo, "isSymlink" | "isDirectory">;

  /** The target of the symbolic link `path`, as `Deno.readLinkSync()` reads it. */
  readLink(path: string): string;

  /** The canonical path of `path`, as `Deno.realPathSync()` returns it. */
  realPath(path: string): string;
}

/** The {@link HostPathReader} that reads this host's filesystem. */
const hostPathReader: HostPathReader = {
  lstat: (path) => Deno.lstatSync(path),
  readLink: (path) => Deno.readLinkSync(path),
  realPath: (path) => Deno.realPathSync(path),
};

/**
 * Returns the path the filesystem takes the absolute host path `path` to: a
 * path with no symbolic link, no `.` and no `..` in it. `label` names the
 * path in a refusal.
 *
 * The result is read off the filesystem one name at a time, in the order the
 * kernel resolves them: a symbolic link is followed where it stands, and a
 * `..` leaves the directory the names before it led to, which is not the
 * directory their spelling suggests once one of them is a link. A path that
 * does not exist yet is the real path of its nearest existing ancestor with
 * the remaining names appended.
 *
 * The result describes the filesystem at the time of the call. Whoever can
 * write a directory the result names can make the same path lead elsewhere
 * afterwards, so the result is worth exactly as much as those directories
 * are out of an adversary's reach.
 *
 * @throws When where the path leads cannot be told: a name on the way is a
 * symbolic link whose target does not exist, a name cannot be examined for
 * any reason but not existing, the path leads through more than
 * {@link MAX_SYMBOLIC_LINKS} links, or a `.` or `..` follows a name that does
 * not exist.
 */
export const canonicalHostPath = (label: string, path: string): string =>
  canonicalHostPathThrough(hostPathReader, label, path);

/**
 * {@link canonicalHostPath}, reading the filesystem through `reader` instead
 * of from this host. Kept out of the exported form so that no caller can hand
 * the resolution a filesystem other than the one the sandbox will see.
 */
const canonicalHostPathThrough = (
  reader: HostPathReader,
  label: string,
  path: string,
): string => {
  requireAbsoluteHostPath(label, path);
  const refuse = (why: string): never => {
    throw new Error(`${label} ${path} ${why}`);
  };
  /** Refuses the path for passing through `link`, which leads nowhere. */
  const leadsNowhere = (link: string): never =>
    refuse(
      `leads through a symbolic link whose target does not exist (${link})`,
    );
  // `reached` holds no link and no dot name, so handing it to Deno, which
  // folds `..` out of a spelling before the kernel sees it, changes nothing.
  let reached = "/";
  let reachedDirectory = true;
  let links = 0;
  let pending = pathParts(path, false);
  let rest: string[] = [];
  while (pending.length > 0) {
    const part = pending.shift()!;
    if (part.name === "." || part.name === "..") {
      if (!reachedDirectory) {
        refuse(`cannot be resolved: ${reached} is not a directory`);
      }
      if (part.name === "..") reached = dirnameHost(reached);
      continue;
    }
    const next = joinHostPath(reached, part.name);
    let info: Pick<Deno.FileInfo, "isSymlink" | "isDirectory">;
    try {
      info = reader.lstat(next);
    } catch (error) {
      if (!(error instanceof Deno.errors.NotFound)) {
        refuse(
          `cannot be resolved: ${next} could not be examined (${
            describeFailure(error)
          })`,
        );
      }
      if (part.fromLink) leadsNowhere(next);
      rest = [part, ...pending].map((p) => p.name);
      if (rest.some((name) => name === "." || name === "..")) {
        refuse(
          `cannot be resolved: ${next} does not exist, and a \`.\` or \`..\` follows it`,
        );
      }
      break;
    }
    if (!info.isSymlink) {
      reached = next;
      reachedDirectory = info.isDirectory;
      continue;
    }
    links += 1;
    if (links > MAX_SYMBOLIC_LINKS) {
      refuse(
        `cannot be resolved: it leads through more than ${MAX_SYMBOLIC_LINKS} symbolic links`,
      );
    }
    let target: string;
    try {
      target = reader.readLink(next);
    } catch (error) {
      target = refuse(
        `cannot be resolved: the symbolic link ${next} could not be read (${
          describeFailure(error)
        })`,
      );
    }
    // Only some systems make a link whose target is empty.
    if (target === "") leadsNowhere(next);
    if (target.startsWith("/")) reached = "/";
    pending = [...pathParts(target, true), ...pending];
  }
  let real: string;
  try {
    // For what the walk cannot see: the case a case-insensitive volume
    // stores a name in.
    real = reader.realPath(reached);
  } catch (error) {
    real = refuse(
      `cannot be resolved: ${reached} could not be examined (${
        describeFailure(error)
      })`,
    );
  }
  return rest.length === 0 ? real : joinHostPath(real, ...rest);
};

/**
 * {@link canonicalHostPath} over the filesystem `reader` describes. A test
 * reaches through it the states a real filesystem cannot be put in on demand:
 * a link that vanishes or turns unreadable between two reads, a link whose
 * target is empty, a volume that stores names in another case. The suffix is
 * there to keep it from gaining any other caller.
 */
export const canonicalHostPathForTestingOnly = (
  label: string,
  path: string,
  reader: HostPathReader,
): string => canonicalHostPathThrough(reader, label, path);

/**
 * Helper for `resolveRunscBinary()`, which finds the file a bare `name` leads
 * to on `searchPath` and returns its canonical path, or `undefined` when no
 * entry holds one. The file is the one in the first entry, in order, holding
 * an executable file of that name. An empty or relative entry is a directory
 * under `cwd()`. An entry that cannot be looked into is passed over, as it is
 * when the system runs a bare name.
 */
const findOnSearchPath = (
  name: string,
  searchPath: string,
  cwd: () => string,
): string | undefined => {
  for (const entry of searchPath.split(":")) {
    const directory = entry === ""
      ? cwd()
      : isAbsoluteHostPath(entry)
      ? entry
      : `${cwd()}/${entry}`;
    try {
      const candidate = canonicalHostPath(name, `${directory}/${name}`);
      const info = Deno.statSync(candidate);
      if (info.isFile && (info.mode === null || (info.mode & 0o111) !== 0)) {
        return candidate;
      }
    } catch {
      // Not in this entry.
    }
  }
  return undefined;
};

/**
 * Returns the canonical path of the executable file a bare `name` leads to
 * on `searchPath`, this process's `PATH` by default, or `undefined` where no
 * entry holds one.
 */
export const executableOnPath = (
  name: string,
  searchPath: string | undefined = Deno.env.get("PATH"),
): string | undefined =>
  searchPath === undefined
    ? undefined
    : findOnSearchPath(name, searchPath, () => Deno.cwd());

/**
 * Returns the canonical path of the runsc binary `given` names, resolved the
 * way running it would resolve it: a bare name through `PATH`, a relative
 * path against the working directory of this process.
 *
 * @throws When `given` opens with `~`, which nothing between here and the
 * kernel expands; when no `PATH` entry holds an executable of a bare name;
 * and when {@link canonicalHostPath} does.
 */
const resolveRunscBinary = (given: string): string => {
  const label = "runsc binary";
  if (given === "") {
    throw new Error(`${label} must not be empty: give an absolute path`);
  }
  if (given.startsWith("~")) {
    throw new Error(
      `${label} ${given} opens with \`~\`, which is not expanded here: give an absolute path`,
    );
  }
  if (isAbsoluteHostPath(given)) return canonicalHostPath(label, given);
  const cwd = (): string => {
    try {
      return Deno.cwd();
    } catch (error) {
      throw new Error(
        `${label} ${given} cannot be resolved: the working directory could not be read (${
          describeFailure(error)
        }); give an absolute path`,
      );
    }
  };
  if (given.includes("/")) {
    return canonicalHostPath(label, `${cwd()}/${given}`);
  }
  const searchPath = Deno.env.get("PATH");
  const found = searchPath === undefined
    ? undefined
    : findOnSearchPath(given, searchPath, cwd);
  if (found === undefined) {
    throw new Error(
      `${label} ${given} was not found: no directory on \`PATH\` (${
        searchPath ?? "which is not set"
      }) holds an executable file of that name; give an absolute path, or set ${RUNSC_BINARY_ENV} to one`,
    );
  }
  return found;
};

/**
 * Resolves the settings of a direct runsc sandbox, refusing those that would
 * put what the sandbox is trusted on within the sandbox's reach.
 *
 * The runsc binary, the CFC policy and the rootfs are each resolved once,
 * here, to a canonical path. That path is what is compared with the mounts,
 * what the returned configuration holds, and so what every later use names.
 * On macOS the cfc-vm store is resolved and compared the same way, since the
 * macOS runsc runs from it whatever the other three name. One of them that
 * does not exist is accepted, as the path it will have under its nearest
 * existing ancestor: no writable mount holds that ancestor, so what later
 * appears there was not put there from a sandbox.
 *
 * @throws When a setting is malformed (on macOS, a store that is not an
 * absolute path), when two sandbox roots overlap, when the scratch directory
 * lies inside a mount, when the binary, the policy, the rootfs or the native
 * store (on macOS the cfc-vm store, on Linux given a home the runsc-cfc store
 * under it) lies inside a writable mount, when a writable mount lies inside
 * that store, when a writable mount lies inside the rootfs,
 * and when {@link canonicalHostPath} cannot tell
 * where one of those paths, or a mount, leads.
 */
export const resolveRunscSandboxConfig = (
  options: ResolveRunscSandboxConfigOptions,
): RunscSandboxConfig => {
  const platform = options.platform ?? Deno.build.os;
  const store = platform === "darwin"
    ? darwinCfcVmStore(options.cfcVmHome, options.homeDir)
    : undefined;
  if (store !== undefined && !isAbsoluteHostPath(store)) {
    // The macOS `runsc` reads the same `CFC_VM_HOME` and resolves it against
    // its own working directory, which need not be this one.
    throw new Error(
      `runsc sandbox needs the cfc-vm store by its absolute path: \`${store}\` is not an absolute path (set CFC_VM_HOME to the store's absolute path)`,
    );
  }
  const linuxHome = platform === "linux" && options.homeDir !== undefined &&
      options.homeDir !== ""
    ? options.homeDir
    : undefined;
  const rootfs = options.rootfs ??
    (store !== undefined
      ? darwinCfcVmRootfs(store)
      : linuxHome !== undefined
      ? linuxRunscRootfs(linuxRunscStore(linuxHome))
      : undefined);
  if (rootfs === undefined) {
    throw new Error(
      `runsc sandbox needs a rootfs: pass --sandbox-rootfs or set ${RUNSC_ROOTFS_ENV} (the default is the kitchensink image of the store under the home: the cfc-vm store on macOS, ~/.local/share/runsc-cfc on Linux)`,
    );
  }
  const workspaceMountPath = requireAbsoluteSandboxPath(
    "workspace mount path",
    options.workspaceMountPath ?? DEFAULT_RUNSC_WORKSPACE_MOUNT_PATH,
  );
  const additionalMounts = resolveAdditionalMounts(
    options.additionalMounts ?? [],
  );
  const networkMode = options.networkMode ?? DEFAULT_RUNSC_NETWORK_MODE;
  // Under pasta's network the hosts file is bound in as well, and no mount
  // may cover it or sit in it.
  const underPasta = options.networkHelper !== undefined &&
    networkMode === "sandbox";
  // The internet is reached under pasta where it is granted, and on macOS's
  // own `sandbox` network, the VM's, which reaches it whatever the
  // configuration says, so that network has to be granted it.
  const vmNetwork = platform === "darwin" && networkMode === "sandbox" &&
    !underPasta;
  if (options.internet === true && !underPasta && !vmNetwork) {
    throw new Error(
      "an internet grant is honored by pasta's network and the macOS VM's " +
        `alone, and this configuration names neither: the \`${networkMode}\` ` +
        "network, with no pasta",
    );
  }
  if (vmNetwork && options.internet !== true) {
    throw new Error(
      "on macOS the `sandbox` network is the VM's, which reaches the " +
        "internet, and this configuration does not grant the internet: " +
        "grant it, or name the `none` network",
    );
  }
  if (options.forwardedHostPorts !== undefined) {
    // Forwarded by pasta alone: anywhere else the ports would be dropped,
    // and the container would reach what the run said it should not.
    if (!underPasta) {
      throw new Error(
        "forwarded host ports are forwarded by pasta, which this " +
          "configuration does not run: it names no `networkHelper`, or a " +
          "network mode other than `sandbox`",
      );
    }
    for (const port of options.forwardedHostPorts) {
      if (!Number.isInteger(port) || port < 1 || port > 65535) {
        throw new Error(
          `forwarded host port must be a port number from 1 to 65535: \`${port}\``,
        );
      }
    }
  }
  const roots = [
    workspaceMountPath,
    ...additionalMounts.map((m) => m.sandboxPath),
    ...(underPasta ? [PASTA_HOSTS_PATH, PASTA_RESOLV_PATH] : []),
  ];
  // By index, so two mounts at the very same path are an overlap too: the
  // later bind would shadow the earlier one while the description still
  // reported both.
  for (let i = 0; i < roots.length; i += 1) {
    for (let j = i + 1; j < roots.length; j += 1) {
      const a = roots[i]!;
      const b = roots[j]!;
      if (isWithinRoot(a, b) || isWithinRoot(b, a)) {
        throw new Error(
          `sandbox roots overlap: ${a} and ${b}${
            underPasta && j >= roots.length - 2
              ? ", where pasta's network binds the hosts file naming " +
                "`host.docker.internal` and the resolver configuration"
              : ""
          }`,
        );
      }
    }
  }
  if (
    options.containerUser !== undefined &&
    !/^\d+(:\d+)?$/.test(options.containerUser)
  ) {
    // A name would reach the spec as NaN and run the container as root.
    throw new Error(
      `container user must be numeric uid or uid:gid: ${options.containerUser}`,
    );
  }
  const runId = options.runId ?? crypto.randomUUID();
  const workspaceHostPath = requireAbsoluteHostPath(
    "workspace host path",
    options.workspaceHostPath,
  );
  // Scratch holds the bundle, the invocation context and the CFC result
  // for every call. It is host-private, OUTSIDE every sandbox mount: a
  // sandbox that could reach the result file could rewrite it before the
  // harness reads it and forge a public taint over its own output (review,
  // verified live). The default is the user's temp dir; an explicit scratch
  // is refused when it lies inside a mount.
  // The directory name carries a readable slice of the run id and a nonce:
  // the sanitizer truncates, and sibling subagent ids (`<uuid>.subagent.N`)
  // agree on their first 40 characters.
  // The default's parent is a fixed name under the temp dir. Where that is
  // shared (`/tmp` when TMPDIR is unset) another user could own the parent
  // and swap a bundle under us, so the runtime verifies it before first use:
  // see `verifyPrivateScratchParent`.
  const defaultScratchParent = joinHostPath(
    (Deno.env.get("TMPDIR") ?? "/tmp").replace(/\/+$/, "") || "/",
    "cf-harness-runsc",
  );
  const scratchDir = requireAbsoluteHostPath(
    "scratch directory",
    options.scratchDir ?? joinHostPath(
      defaultScratchParent,
      `${sanitizeIdPart(runId).slice(0, 24)}-${
        crypto.randomUUID().slice(0, 8)
      }`,
    ),
  );
  // Compared by canonical path, not spelling: a symlink under a mount that
  // points at scratch (or the reverse) would put the files inside the
  // sandbox's reach while the strings say otherwise.
  // macOS volumes are case-insensitive by default: a path that differs only
  // in case from a mount is inside it once created.
  const comparable = (canonical: string): string => {
    const trimmed = canonical.replace(/\/+$/, "");
    return platform === "darwin" ? trimmed.toLowerCase() : trimmed;
  };
  const inside = (
    canonical: string,
    canonicalRoots: readonly string[],
  ): boolean => {
    const p = comparable(canonical);
    return canonicalRoots.some((root) => {
      const r = comparable(root);
      return p === r || p.startsWith(r + "/");
    });
  };
  // A mount and the scratch directory are kept as they were given, and what
  // uses them does not agree on where a `..` after a link leads: the kernel
  // follows the link first, and Deno folds the `..` out of the spelling
  // first. Such a path is compared as both.
  const everyReading = (label: string, path: string): string[] => [
    ...new Set([
      canonicalHostPath(label, path),
      canonicalHostPath(label, normalizeHostPath(path)),
    ]),
  ];
  const hidesNothing: readonly string[] = [];
  const hostMounts = [
    {
      what: "workspace",
      hostPath: workspaceHostPath,
      readOnly: false,
      hidden: hidesNothing,
    },
    ...additionalMounts.map((m) => ({
      what: m.kind === "fabric-fuse" ? "fabric mount" : `host bind ${m.name}`,
      hostPath: m.hostPath,
      readOnly: m.readOnly,
      hidden: m.kind === "host-bind" ? m.hidden ?? hidesNothing : hidesNothing,
    })),
  ].map((mount) => ({
    ...mount,
    canonical: everyReading(`${mount.what} host path`, mount.hostPath),
  }));
  for (const scratch of everyReading("sandbox scratch directory", scratchDir)) {
    for (const mount of hostMounts) {
      if (inside(scratch, mount.canonical)) {
        throw new Error(
          `sandbox scratch directory ${scratchDir} lies inside the mount ${mount.hostPath}: the CFC result and context files there would be writable from the sandbox`,
        );
      }
    }
  }
  // The name right below `root` on the way to `path`, where `path` lies
  // below `root`.
  const nameBelow = (root: string, path: string): string | undefined => {
    const rootNames = root.split("/").filter(Boolean);
    const names = path.split("/").filter(Boolean);
    return names.length > rootNames.length &&
        isPrefixPath(rootNames.map(comparable), names.map(comparable))
      ? names[rootNames.length]
      : undefined;
  };
  // What a host bind hides must not be in reach through another mount: not
  // as the root of a mount or anything inside one, in any spelling of the
  // name, which would show what it holds, and not inside a mount the sandbox
  // may write, unless that mount hides it too. A read-only mount of a folder
  // that holds it still shows it, read-only; hiding is there to keep a job
  // from writing what the host runs, such as a `.git`.
  for (const hider of hostMounts) {
    for (const name of hider.hidden) {
      const hiddenPaths = hider.canonical.map((root) =>
        joinHostPath(root, name)
      );
      const given = joinHostPath(hider.hostPath, name);
      const reachesIt = (path: string): boolean =>
        hider.canonical.some((root) => {
          const below = nameBelow(root, path);
          return below !== undefined && spellsHiddenName(name, below);
        });
      for (const other of hostMounts) {
        if (other === hider) continue;
        if (other.canonical.some(reachesIt)) {
          throw new Error(
            `the mount ${other.hostPath} lies inside ${given}, which ${hider.what} hides: the sandbox would see it there`,
          );
        }
        const hidesItToo = other.hidden.some((otherName) =>
          other.canonical.some((root) =>
            hiddenPaths.some((hidden) =>
              comparable(joinHostPath(root, otherName)) === comparable(hidden)
            )
          )
        );
        if (
          !other.readOnly && !hidesItToo &&
          hiddenPaths.some((hidden) => inside(hidden, other.canonical))
        ) {
          throw new Error(
            `${given}, which ${hider.what} hides, lies inside the writable mount ${other.hostPath}: the sandbox could write it there`,
          );
        }
      }
    }
  }
  // What decides how the sandbox is built and labelled must be out of the
  // sandbox's reach as well: a policy inside a writable mount was rewritten
  // from inside one container and the next read a labelled file as public
  // (review, verified live). The rootfs and the runsc binary likewise.
  // Whoever ran into this on a runtime they did not name may know of no
  // store, so the entrypoint that selected it has its say after the reason.
  const unnamed = options.unnamedRuntimeNote === undefined
    ? ""
    : `. ${options.unnamedRuntimeNote}`;
  const trusted = (
    label: string,
    given: string,
    canonical: string,
  ): string => {
    for (const mount of hostMounts) {
      if (!mount.readOnly && inside(canonical, mount.canonical)) {
        throw new Error(
          `${label} ${given}${
            canonical === given ? "" : ` (which is ${canonical})`
          } lies inside the writable mount ${mount.hostPath}: the sandbox could rewrite it${unnamed}`,
        );
      }
    }
    return canonical;
  };
  const givenBinary = options.runscBinary ?? DEFAULT_RUNSC_BINARY;
  const runscBinary = trusted(
    "runsc binary",
    givenBinary,
    resolveRunscBinary(givenBinary),
  );
  const canonicalRootfs = trusted(
    "sandbox rootfs",
    rootfs,
    canonicalHostPath("sandbox rootfs", rootfs),
  );
  // The other way round as well: a writable mount inside the rootfs lets a
  // sandbox rewrite the image every later container starts from. On Linux
  // the rootfs is that image's own directory tree.
  for (const mount of hostMounts) {
    if (
      !mount.readOnly &&
      mount.canonical.some((root) => inside(root, [canonicalRootfs]))
    ) {
      throw new Error(
        `the writable mount ${mount.hostPath} lies inside the sandbox rootfs ${rootfs}: the sandbox could rewrite the image later containers start from${unnamed}`,
      );
    }
  }
  const cfcPolicyPath = options.cfcPolicyPath === undefined
    ? undefined
    : trusted(
      "CFC policy",
      options.cfcPolicyPath,
      canonicalHostPath("CFC policy", options.cfcPolicyPath),
    );
  // The macOS `runsc` runs from its store whatever binary, rootfs and policy
  // are named: the VM's config, image and daemon socket are there. Linux's
  // store under the home holds the `runsc`, the images and the policy its
  // default runs from, an image this run does not use included, which a
  // later run can. So the store is kept out of reach both ways: not inside a
  // writable mount, and no writable mount inside it.
  const nativeStore = store !== undefined
    ? { path: store, label: "cfc-vm store", runs: "the macOS runsc" }
    : linuxHome !== undefined
    ? {
      path: linuxRunscStore(linuxHome),
      label: "runsc-cfc store",
      runs: "Linux's runsc default",
    }
    : undefined;
  if (nativeStore !== undefined) {
    const canonicalStore = trusted(
      nativeStore.label,
      nativeStore.path,
      canonicalHostPath(nativeStore.label, nativeStore.path),
    );
    for (const mount of hostMounts) {
      if (
        !mount.readOnly &&
        mount.canonical.some((root) => inside(root, [canonicalStore]))
      ) {
        throw new Error(
          `the writable mount ${mount.hostPath} lies inside the ${nativeStore.label} ${nativeStore.path}: the sandbox could rewrite what ${nativeStore.runs} runs from${unnamed}`,
        );
      }
    }
  }
  // Frozen, mounts included: the engine checks containment against this
  // set and the runtime rereads it at every launch, and a caller holding
  // `ownedRunscSandboxConfig` must not be able to make those two differ.
  return Object.freeze({
    runscBinary,
    rootfs: canonicalRootfs,
    workspaceHostPath,
    workspaceMountPath,
    shellPath: options.shellPath ?? DEFAULT_RUNSC_SHELL,
    networkMode,
    additionalMounts: Object.freeze(
      additionalMounts.map((mount) => Object.freeze(mount)),
    ),
    extraRunscArgs: Object.freeze([...(options.extraRunscArgs ?? [])]),
    rootless: options.rootless ?? false,
    ...(options.networkHelper !== undefined
      ? {
        networkHelper: trusted(
          "pasta binary",
          options.networkHelper,
          canonicalHostPath("pasta binary", options.networkHelper),
        ),
      }
      : {}),
    ...(options.unshare !== undefined
      ? {
        unshare: trusted(
          "unshare binary",
          options.unshare,
          canonicalHostPath("unshare binary", options.unshare),
        ),
      }
      : {}),
    ...(options.setpriv !== undefined
      ? {
        setpriv: trusted(
          "setpriv binary",
          options.setpriv,
          canonicalHostPath("setpriv binary", options.setpriv),
        ),
      }
      : {}),
    ...(options.forwardedHostPorts !== undefined
      ? {
        forwardedHostPorts: Object.freeze([
          ...new Set(options.forwardedHostPorts),
        ]),
      }
      : {}),
    ...(options.internet === true ? { internet: true } : {}),
    ...(cfcPolicyPath !== undefined ? { cfcPolicyPath } : {}),
    scratchDir,
    ...(options.scratchDir === undefined
      ? { scratchParentToVerify: defaultScratchParent }
      : {}),
    runId,
    ...(options.containerUser !== undefined
      ? { containerUser: options.containerUser }
      : {}),
    sessionStartTimeoutMs: options.sessionStartTimeoutMs ?? 30_000,
  });
};

/**
 * The enforcing floor for this runtime: without a policy runsc runs with no
 * `--cfc` at all, so every result would arrive unmediated and an enforcing
 * mode would deny each one after the command had already run. Refuse the
 * run before anything executes instead.
 */
export const assertRunscCfcPolicyForMode = (
  mode: CfcEnforcementMode,
  config: Pick<RunscSandboxConfig, "cfcPolicyPath">,
): void => {
  if (cfcEnforcementStrictness(mode) < CFC_ENFORCING_STRICTNESS) return;
  if (config.cfcPolicyPath !== undefined) return;
  throw new Error(
    `cfc enforcement mode '${mode}' requires the runsc sandbox to run with a CFC policy (set --sandbox-cfc-policy or CF_HARNESS_RUNSC_CFC_POLICY); refusing to start a run that would silently degrade enforcement`,
  );
};

interface OciMount {
  destination: string;
  type: string;
  source: string;
  options: string[];
}

/** An empty read-only tmpfs at `destination`, covering what a bind shows there. */
const maskMount = (destination: string): OciMount => ({
  destination,
  type: "tmpfs",
  source: "tmpfs",
  options: ["ro", "nosuid", "nodev", "noexec", "mode=000", "size=4k"],
});

/** What a hidden name's mask reads of an entry on the host. */
export type HiddenEntryInfo = Pick<
  Deno.FileInfo,
  "isSymlink" | "isDirectory" | "dev" | "ino"
>;

/**
 * Reads what the host path `path` itself is, as `Deno.lstatSync()` does,
 * throwing `Deno.errors.NotFound` where there is nothing.
 */
export type HiddenEntryLstat = (path: string) => HiddenEntryInfo;

/**
 * The masks that hide what `mounts` name hidden, from the host as `lstat`
 * reads it: an empty read-only tmpfs over each spelling of a hidden name
 * that the host's volume reads as the directory there, mounted over the
 * bind as `maskedPaths` are. A job can neither write, remove nor rename a
 * mask, since it is a mount point, nor unmount it, since the container has
 * no capabilities. On a volume that ignores case `.GIT` is `.git`, and is
 * masked with it; on one that does not, `.GIT` is another directory and is
 * left alone.
 *
 * A hidden name that does not exist gets no mask. runsc would make the
 * mount point first, and inside a writable bind it would make it on the
 * host: an empty `.git` in a directory that had none. Left alone, a job
 * that may write the mount can create it, as it can create any other name
 * there. One that is anything but a directory, a link included, is
 * refused: a tmpfs covers only a directory, and runsc would follow a link
 * to mount somewhere else. So is one on a volume that ignores some
 * characters in names, as HFS+ ignores zero-width ones and FAT a trailing
 * dot: such a name has more spellings than masks can cover.
 *
 * Read when the container's spec is written, so it describes the host
 * then. A name the host makes later, while a session's container runs, is
 * not masked in it, and gVisor drops a mask when the host replaces the
 * directory under it.
 *
 * @throws When a hidden name is not a directory, sits on such a volume, or
 * cannot be examined.
 */
const hiddenPathMasksThrough = (
  lstat: HiddenEntryLstat,
  mounts: ReadonlyArray<
    { hostPath: string; sandboxPath: string; hidden?: readonly string[] }
  >,
): OciMount[] =>
  mounts.flatMap((mount) =>
    (mount.hidden ?? []).flatMap((name) => {
      const sandboxPath = joinSandboxPath(mount.sandboxPath, name);
      const hostPath = joinHostPath(mount.hostPath, name);
      const look = (spelling: string): HiddenEntryInfo | undefined => {
        const spelt = joinHostPath(mount.hostPath, spelling);
        try {
          return lstat(spelt);
        } catch (error) {
          if (error instanceof Deno.errors.NotFound) return undefined;
          throw new Error(
            `cannot tell whether ${sandboxPath}, which a mount hides, exists at ${spelt}: ${
              describeFailure(error)
            }`,
          );
        }
      };
      const entry = look(name);
      if (entry === undefined) return [];
      if (entry.isSymlink || !entry.isDirectory) {
        throw new Error(
          `refusing to start a container: a mount hides ${sandboxPath}, and at ${hostPath} the host has ${
            entry.isSymlink
              ? "a symbolic link"
              : "something other than a directory"
          }; only a directory can be hidden`,
        );
      }
      if (entry.ino === null) {
        throw new Error(
          `cannot tell which names reach ${sandboxPath}, which a mount hides: the host reports no inode for ${hostPath}`,
        );
      }
      const isEntry = (other: HiddenEntryInfo | undefined): boolean =>
        other !== undefined && other.dev === entry.dev &&
        other.ino === entry.ino;
      if (
        hiddenNameIgnoringProbes(name).some((probe) => isEntry(look(probe)))
      ) {
        throw new Error(
          `refusing to start a container: the volume under ${mount.hostPath} ignores some characters in names, as HFS+ ignores zero-width ones and FAT a trailing dot, so ${sandboxPath} has more spellings there than masks can cover; keep the mount on an APFS or a case-sensitive volume`,
        );
      }
      return hiddenNameSpellings(name)
        .filter((spelling) => isEntry(look(spelling)))
        .map((spelling) =>
          maskMount(joinSandboxPath(mount.sandboxPath, spelling))
        );
    })
  );

/**
 * {@link hiddenPathMasksThrough} over the host `lstat` describes. A test
 * reaches through it volumes this host does not have: one that ignores
 * case, one that ignores characters, one that cannot be read. The suffix
 * is there to keep it from gaining any other caller.
 */
export const hiddenPathMasksForTestingOnly = hiddenPathMasksThrough;

interface SessionState {
  name: string;
  containerId: string;
  bundleDir: string;
  handle?: ProcessHandle;
  ready: Promise<void>;
  /** Set once the container's `runsc run` child has exited. */
  ended: boolean;
}

/** Returns the owner of the entry at `path`, read without following a link. */
const ownerOfEntry = async (path: string): Promise<number | null> =>
  (await Deno.lstat(path)).uid;

/**
 * Verifies that the scratch parent is this user's alone, creating it with
 * mode 0700 when it is absent: whoever owns the parent, or may write to it,
 * can swap a bundle or a result under the run.
 *
 * This user is whoever owns what this process makes. The function makes an
 * empty entry in the parent, compares its owner with the parent's, and
 * removes it again, so the user compared is the one the run's own files will
 * belong to, whichever user started the process. The entry is made only in
 * a parent that is a directory with no access for group or others, and is
 * removed whether the parent is then accepted or not.
 *
 * `ownerOf` reads the owner of an entry, for the tests.
 *
 * @throws When the parent is a symbolic link, is not a directory, has any
 * access for group or others, belongs to another user than what this process
 * makes in it, or admits no entry made by this process.
 */
export const verifyPrivateScratchParent = async (
  parent: string,
  ownerOf: (path: string) => Promise<number | null> = ownerOfEntry,
): Promise<void> => {
  await Deno.mkdir(dirnameHost(parent), { recursive: true }).catch(() =>
    undefined
  );
  try {
    await Deno.mkdir(parent, { mode: 0o700 });
  } catch (error) {
    if (!(error instanceof Deno.errors.AlreadyExists)) throw error;
  }
  const info = await Deno.lstat(parent);
  const mode = info.mode === null ? "unknown" : (info.mode & 0o777).toString(8);
  const refusal = (found: string): Error =>
    new Error(
      `sandbox scratch parent ${parent} is not a private directory of this user (${found}); remove it or set TMPDIR to a private directory`,
    );
  if (
    !info.isDirectory || info.isSymlink ||
    (info.mode !== null && (info.mode & 0o077) !== 0)
  ) {
    const kind = info.isSymlink
      ? "a symbolic link, "
      : info.isDirectory
      ? ""
      : "not a directory, ";
    throw refusal(`${kind}owner ${info.uid}, mode ${mode}`);
  }
  // A directory, which `mkdir` makes or fails to make and never follows a
  // link to, under a name nothing else in the parent has.
  const probe = joinHostPath(parent, `.owner-probe-${crypto.randomUUID()}`);
  try {
    await Deno.mkdir(probe, { mode: 0o700 });
  } catch (error) {
    throw refusal(
      `owner ${info.uid}, mode ${mode}; this process could not make an entry in it: ${
        describeFailure(error)
      }`,
    );
  }
  let parentOwner: number | null;
  let madeOwner: number | null;
  try {
    parentOwner = await ownerOf(parent);
    madeOwner = await ownerOf(probe);
  } finally {
    await Deno.remove(probe);
  }
  if (madeOwner !== parentOwner) {
    throw refusal(
      `owner ${parentOwner}, mode ${mode}; what this process makes there is owned by ${madeOwner}`,
    );
  }
};

/** Resolve when `promise` does or after `ms`, without leaving a timer behind. */
const waitUpTo = (promise: Promise<unknown>, ms: number): Promise<void> => {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<void>((resolve) => {
    timer = setTimeout(resolve, ms);
  });
  return Promise.race([promise.then(() => undefined), timeout]).finally(() => {
    if (timer !== undefined) clearTimeout(timer);
  });
};

const dirnameHost = (p: string): string => {
  const trimmed = p.replace(/\/+$/, "");
  const i = trimmed.lastIndexOf("/");
  if (i <= 0) return "/";
  return trimmed.slice(0, i);
};

const sanitizeIdPart = (value: string): string =>
  value.replace(/[^A-Za-z0-9_.-]/g, "-").slice(0, 40);

export class RunscSandboxRuntime implements SandboxRuntime {
  readonly config: RunscSandboxConfig;
  readonly #runner: ProcessRunner;
  readonly #sessions = new Map<string, SessionState>();
  /**
   * Sessions that ended underneath the run (their init died, a call in
   * them timed out) and have not been named since. The next call that names
   * one is told its state is lost, once; the call after that starts an empty
   * session. A session that failed to start is not kept here: it held
   * nothing, and the next call that names it starts it again.
   */
  readonly #lostSessions = new Map<string, string>();
  /** Fresh-call containers in flight, so `close()` can take them down. */
  readonly #liveCalls = new Set<string>();
  /**
   * Every fresh call from the moment it is set up until it has ended, its
   * bundle and state gone: what stops it under pasta, what tells that it has
   * ended, and whether it has started. `close()` waits for a call under pasta,
   * which it stops, and for one not yet started, which then refuses to.
   */
  readonly #calls = new Map<
    string,
    { stop: AbortController; ended: Promise<void>; started: boolean }
  >();
  #sessionsStarted = 0;
  #scratchVerified: Promise<void> | undefined;
  /**
   * What names this runtime's containers: a readable slice of the run id
   * plus a nonce minted here, so two runs whose ids share a prefix — or
   * two runtimes for one run — never resolve a session name to the same
   * container (review, verified live with a shared 12-character prefix).
   */
  readonly #runTag: string;
  #closed = false;
  #preview?: Promise<PreviewService>;
  readonly #previewStop = new AbortController();

  async closePatternPreview() {
    this.#previewStop.abort();
    const preview = await this.#preview?.catch(() => undefined);
    await preview?.close();
  }

  /** Spawn only the fixed preview entry point in its own offline guest. No author-writable bind is shared. */
  startPatternPreview(): Promise<PreviewService> {
    return this.#preview ??= this.#startPatternPreview();
  }

  async #startPatternPreview(): Promise<PreviewService> {
    if (this.#closed || !this.config.cfcPolicyPath) {
      throw new Error("preview needs CFC");
    }
    await this.#verifyScratch();
    await Deno.mkdir(this.config.scratchDir, { recursive: true, mode: 0o700 });
    const root = await Deno.makeTempDir({
      dir: this.config.scratchDir,
      prefix: "preview-",
    });
    try {
      const workspace = joinHostPath(root, "workspace");
      await Deno.mkdir(workspace, { mode: 0o700 });
      const required = [
        "/tools",
        "/labs",
        "/preview-packages",
        "/pattern-contract",
      ];
      const mounts = this.config.additionalMounts.filter((m) =>
        m.kind === "host-bind" &&
        m.readOnly && required.includes(m.sandboxPath)
      );
      if (
        !required.every((p) =>
          mounts.filter((m) => m.sandboxPath === p).length === 1
        )
      ) throw new Error("preview mounts unavailable");
      const writable = this.#mounts().filter((m) => !m.readOnly);
      if (
        mounts.some((m) =>
          writable.some((w) =>
            pathsOverlap(
              normalizeSandboxRoot(w.hostPath).split("/").filter(Boolean),
              normalizeSandboxRoot(m.hostPath).split("/").filter(Boolean),
            )
          )
        )
      ) throw new Error("preview requires immutable mounts");
      // Clone the host-prepared public dependency tree before boot. Walking it over
      // virtiofs pins tens of thousands of gofer descriptors on a Mac.
      const seed = mounts.find((m) => m.sandboxPath === "/preview-packages")
        ?.hostPath;
      if (!seed) throw new Error("preview cache unavailable");
      if (
        !(await Deno.lstat(joinHostPath(seed, "READY"))).isFile ||
        !(await Deno.lstat(joinHostPath(seed, "deno"))).isDirectory ||
        await Deno.realPath(seed) !== seed
      ) throw new Error("preview cache unavailable");
      const copied = await new Deno.Command("/bin/cp", {
        signal: this.#previewStop.signal,
        args: [
          ...(Deno.build.os === "darwin" ? ["-cRp"] : ["-a", "--reflink=auto"]),
          joinHostPath(seed, "deno"),
          joinHostPath(workspace, ".deno-cache"),
        ],
        stdout: "null",
        stderr: "null",
      }).output();
      if (!copied.success) {
        throw new Error("could not seed private preview cache");
      }
      const isolated = new RunscSandboxRuntime({
        ...this.config,
        workspaceHostPath: workspace,
        workspaceMountPath: "/workspace",
        scratchDir: root,
        networkMode: "none",
        extraRunscArgs: [],
        additionalMounts: mounts.filter((m) =>
          m.sandboxPath !== "/preview-packages"
        ),
      }, this.#runner);
      const id = "p-" + this.#runTag;
      const spec = JSON.parse(
        isolated.#spec({
          argv: ["/bin/bash", "/tools/preview.sh", "pattern", "--service"],
        }),
      );
      spec.annotations = { "dev.gvisor.cfc.service-observations": "true" };
      const bundle = await isolated.#writeBundle(id, JSON.stringify(spec));
      this.#previewStop.signal.throwIfAborted();
      const child = new Deno.Command(this.config.runscBinary, {
        args: [...isolated.#globalArgs(), "run", "--bundle", bundle, id],
        stdin: "piped",
        stdout: "piped",
        stderr: "null",
      }).spawn();
      return new PreviewService(child.stdin, child.stdout, async () => {
        const result = await isolated.#control([
          "state",
          "--cfc-service-observation",
          id,
        ]);
        return result?.exitCode === 0 &&
          publicServiceObservation(result.stdout, id);
      }, async () => {
        await isolated.#destroyContainer(id);
        await child.status;
        await Deno.remove(root, { recursive: true });
      });
    } catch (error) {
      await Deno.remove(root, { recursive: true });
      throw error;
    }
  }

  constructor(config: RunscSandboxConfig, runner?: ProcessRunner) {
    this.config = config;
    this.#runner = runner ?? new DenoProcessRunner();
    this.#runTag = `${sanitizeIdPart(config.runId).slice(0, 12)}-${
      crypto.randomUUID().slice(0, 8)
    }`;
  }

  describe(): SandboxRuntimeDescription {
    return {
      kind: "runsc-cfc",
      defaultWorkingDirectory: this.defaultWorkingDirectory(),
      // Pasta starts what it runs in a PID namespace of its own, so a
      // session's container started under it records pids that `exec` and
      // the control commands, run outside it, cannot find.
      sessions: this.#pasta() === undefined,
      cfc: {
        runtimeRequested: this.config.cfcPolicyPath !== undefined,
        image: this.config.rootfs,
        workspaceMountPath: this.config.workspaceMountPath,
        mounts: this.#mountDescriptions(),
        networkMode: this.config.networkMode,
        invocationContextTransport: "fd",
        invocationContextTransportReadiness: "intrinsic",
      },
    };
  }

  defaultWorkingDirectory(): string {
    return this.config.workspaceMountPath;
  }

  isPathWithinWorkspace(path: string): boolean {
    return isWithinRoot(this.config.workspaceMountPath, path);
  }

  /** Inside a mount, and not inside a path a host bind hides. */
  isPathWithinAllowedRoots(path: string): boolean {
    return this.#mounts().some((mount) =>
      isWithinRoot(mount.sandboxPath, path)
    ) && this.#hiddenPathCovering(path) === undefined;
  }

  resolvePath(path: string, cwd?: string): string {
    const normalized = isAbsoluteSandboxPath(path)
      ? normalize(path)
      : normalize(joinSandboxPath(cwd ?? this.defaultWorkingDirectory(), path));
    const hidden = this.#hiddenPathCovering(normalized);
    if (hidden !== undefined) {
      throw new SandboxPathEscapeError(
        path,
        `path is hidden from the sandbox: ${path} (inside ${hidden})`,
      );
    }
    if (!this.isPathWithinAllowedRoots(normalized)) {
      throw new SandboxPathEscapeError(
        path,
        `path escapes allowed sandbox roots: ${path}`,
      );
    }
    return normalized;
  }

  /**
   * The hidden path `path` is inside, in any spelling of its name, or
   * `undefined` when it is in none.
   */
  #hiddenPathCovering(path: string): string | undefined {
    const normalized = normalizeSandboxRoot(path);
    for (const mount of this.#mounts()) {
      const root = normalizeSandboxRoot(mount.sandboxPath);
      if (mount.hidden === undefined || !isWithinRoot(root, normalized)) {
        continue;
      }
      const name = normalized.slice(root === "/" ? 1 : root.length + 1)
        .split("/")[0];
      const hidden = mount.hidden.find((hiddenName) =>
        spellsHiddenName(hiddenName, name)
      );
      if (hidden !== undefined) return joinSandboxPath(root, hidden);
    }
    return undefined;
  }

  /** See {@link hiddenPathMasksThrough}. */
  #hiddenPathMasks(): OciMount[] {
    return hiddenPathMasksThrough(Deno.lstatSync, this.#mounts());
  }

  #mounts(): Array<
    {
      kind: "workspace" | "fabric-fuse" | "host-bind";
      name?: string;
      hostPath: string;
      sandboxPath: string;
      readOnly: boolean;
      hidden?: readonly string[];
    }
  > {
    return [
      {
        kind: "workspace",
        hostPath: this.config.workspaceHostPath,
        sandboxPath: this.config.workspaceMountPath,
        readOnly: this.config.workspaceReadOnly === true,
      },
      ...this.config.additionalMounts.map((m) => ({
        kind: m.kind,
        ...(m.kind === "host-bind" ? { name: m.name } : {}),
        hostPath: m.hostPath,
        sandboxPath: m.sandboxPath,
        readOnly: m.readOnly,
        ...(m.kind === "host-bind" && m.hidden !== undefined
          ? { hidden: m.hidden }
          : {}),
      })),
    ];
  }

  #mountDescriptions(): SandboxRuntimeMountDescription[] {
    return this.#mounts().map((m) => ({
      kind: m.kind,
      ...(m.name !== undefined ? { name: m.name } : {}),
      hostPath: m.hostPath,
      sandboxPath: m.sandboxPath,
      readOnly: m.readOnly,
      ...(m.kind === "host-bind"
        ? { mode: m.readOnly ? "readonly" as const : "writable" as const }
        : {}),
      ...(m.hidden !== undefined ? { hidden: m.hidden } : {}),
    }));
  }

  /**
   * The global flags of every runsc command of this runtime: its state root,
   * `--rootless` where it runs rootless, and the network, which under pasta
   * is `host`, pasta's namespace. `callId` names the call a container is
   * started for under pasta, which keeps its state in a root of its own,
   * {@link RunscSandboxRuntime.#stateRoot}.
   */
  #globalArgs(callId?: string): string[] {
    return [
      "--root",
      this.#stateRoot(callId),
      "--ignore-cgroups",
      ...(this.config.rootless ? ["--rootless"] : []),
      // Under pasta runsc takes pasta's namespace as the host's network.
      `--network=${
        this.#pasta() !== undefined ? "host" : this.config.networkMode
      }`,
      "--overlay2=root:memory",
      ...(this.config.cfcPolicyPath !== undefined
        ? ["--cfc", "--cfc-policy", this.config.cfcPolicyPath]
        : []),
      ...this.config.extraRunscArgs,
    ];
  }

  /**
   * Where runsc keeps container state: the run's `state` directory, and for
   * the call `callId` names a directory of its own inside it. A container
   * under pasta that is stopped dies with pasta's namespace, before runsc can
   * take its state down, and a root of the call's own is one that can be
   * taken down after it whole, touching no other call's.
   */
  #stateRoot(callId?: string): string {
    const state = joinHostPath(this.config.scratchDir, "state");
    return callId === undefined ? state : joinHostPath(state, callId);
  }

  /** A call's working directory: inside the mounts. */
  #cwd(cwd: string | undefined): string {
    return cwd === undefined
      ? this.defaultWorkingDirectory()
      : this.resolvePath(cwd);
  }

  /**
   * An enforcing invocation context with no policy: runsc runs with no
   * `--cfc`, so the context would be dropped and no result produced.
   * The engine refuses such a run at its start, but a runtime constructed
   * or injected directly has no engine in front of it.
   */
  #refusedForEnforcement(
    request: SandboxCommandRequest,
  ): SandboxCommandResult | undefined {
    const mode = request.cfcInvocationContext?.cfcEnforcementMode;
    if (
      mode === undefined ||
      cfcEnforcementStrictness(mode) < CFC_ENFORCING_STRICTNESS ||
      this.config.cfcPolicyPath !== undefined
    ) {
      return undefined;
    }
    return {
      stdout: "",
      stderr:
        `refusing to start a container under cfc enforcement mode '${mode}': the runsc sandbox has no CFC policy, so this invocation's CFC input labels would be dropped and no result produced\n`,
      exitCode: 125,
    };
  }

  /** The OCI spec for a container running argv, as `config.json` text. */
  #spec(
    request: { argv: string[]; cwd?: string; env?: Record<string, string> },
  ): string {
    const mounts: OciMount[] = [
      { destination: "/proc", type: "proc", source: "proc", options: [] },
      {
        destination: "/dev",
        type: "tmpfs",
        source: "tmpfs",
        options: ["nosuid", "strictatime", "mode=755", "size=65536k"],
      },
      {
        destination: "/dev/pts",
        type: "devpts",
        source: "devpts",
        options: [
          "nosuid",
          "noexec",
          "newinstance",
          "ptmxmode=0666",
          "mode=0620",
        ],
      },
      {
        destination: "/dev/shm",
        type: "tmpfs",
        source: "shm",
        options: ["nosuid", "noexec", "nodev", "mode=1777", "size=65536k"],
      },
      {
        destination: "/sys",
        type: "sysfs",
        source: "sysfs",
        options: ["nosuid", "noexec", "nodev", "ro"],
      },
      {
        destination: "/tmp",
        type: "tmpfs",
        source: "tmpfs",
        options: ["nosuid", "nodev", "mode=1777", `size=${RUNSC_TMPFS_SIZE}`],
      },
      ...this.#mounts().map((m) => ({
        destination: m.sandboxPath,
        type: "bind",
        source: m.hostPath,
        options: ["rbind", m.readOnly ? "ro" : "rw"],
      })),
      ...(this.config.maskedPaths ?? []).map(maskMount),
      ...this.#hiddenPathMasks(),
      ...(this.#pasta() !== undefined
        ? [{
          destination: PASTA_HOSTS_PATH,
          type: "bind",
          source: this.#hostsFile(),
          options: ["rbind", "ro"],
        }, {
          destination: PASTA_RESOLV_PATH,
          type: "bind",
          source: this.#resolvFile(),
          options: ["rbind", "ro"],
        }]
        : []),
    ];
    const env = {
      PATH: "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
      HOME: "/root",
      TERM: "xterm",
      ...request.env,
    };
    const [uid, gid] = this.config.containerUser?.split(":").map(Number) ??
      [0, 0];
    const spec = {
      ociVersion: "1.1.0",
      process: {
        terminal: false,
        user: { uid: uid ?? 0, gid: gid ?? 0 },
        args: request.argv,
        env: Object.entries(env).sort(([a], [b]) => a.localeCompare(b)).map((
          [k, v],
        ) => `${k}=${v}`),
        cwd: this.#cwd(request.cwd),
      },
      root: { path: this.config.rootfs, readonly: false },
      hostname: "cf-harness",
      mounts,
      linux: {
        // With the host's network, the container has no network namespace
        // of its own: runsc would otherwise make an empty one and leave the
        // container its loopback alone.
        namespaces: [
          { type: "pid" },
          ...(this.config.networkMode === "host" || this.#pasta() !== undefined
            ? []
            : [{ type: "network" }]),
          { type: "ipc" },
          { type: "uts" },
          { type: "mount" },
        ],
      },
    };
    return `${JSON.stringify(spec, null, 2)}\n`;
  }

  /** Before anything is written under scratch: see verifyPrivateScratchParent. */
  #verifyScratch(): Promise<void> {
    this.#scratchVerified ??= this.config.scratchParentToVerify === undefined
      ? Promise.resolve()
      : verifyPrivateScratchParent(this.config.scratchParentToVerify);
    return this.#scratchVerified;
  }

  /**
   * A runsc control command: bounded, and never throwing. None is run while
   * the scratch parent has not passed, because a control command reads the
   * state of its container from under the scratch directory.
   */
  async #control(args: string[]): Promise<ProcessRunResult | undefined> {
    const request: ProcessRunRequest = {
      command: this.config.runscBinary,
      args: [...this.#globalArgs(), ...args],
      timeoutMs: RUNSC_CONTROL_TIMEOUT_MS,
    };
    try {
      await this.#verifyScratch();
      return await this.#runner.run(request);
    } catch {
      return undefined;
    }
  }

  /**
   * Take a container down and make sure it is gone: `delete --force`, and
   * when runsc still knows the container afterwards, kill and delete once
   * more. An ignored failure here is a sandbox left running.
   */
  async #destroyContainer(id: string): Promise<void> {
    for (let attempt = 0; attempt < 2; attempt += 1) {
      await this.#control(["delete", "--force", id]);
      const state = await this.#control(["state", id]);
      if (state === undefined || state.exitCode !== 0) return;
      await this.#control(["kill", "--all", id, "KILL"]);
    }
  }

  async #writeBundle(id: string, specText: string): Promise<string> {
    await this.#verifyScratch();
    const dir = joinHostPath(this.config.scratchDir, "bundles", id);
    await Deno.mkdir(dir, { recursive: true, mode: 0o700 });
    await Deno.writeTextFile(joinHostPath(dir, "config.json"), specText);
    if (this.#pasta() !== undefined) {
      // Each written aside and renamed into place, so a container that binds
      // the file as it is rewritten never finds it empty.
      for (
        const [path, text] of [
          [this.#hostsFile(), PASTA_HOSTS_FILE],
          [this.#resolvFile(), PASTA_RESOLV_FILE],
        ]
      ) {
        const aside = `${path}.${crypto.randomUUID()}`;
        await Deno.writeTextFile(aside, text, { mode: 0o644 });
        await Deno.rename(aside, path);
      }
    }
    return dir;
  }

  /** The `pasta` a container runs under: under the `sandbox` network alone. */
  #pasta(): string | undefined {
    return this.config.networkMode === "sandbox"
      ? this.config.networkHelper
      : undefined;
  }

  /** The hosts file a container under pasta gets, in the scratch directory. */
  #hostsFile(): string {
    return joinHostPath(this.config.scratchDir, "hosts");
  }

  /**
   * The resolver configuration a container under pasta gets, in the scratch
   * directory.
   */
  #resolvFile(): string {
    return joinHostPath(this.config.scratchDir, "resolv.conf");
  }

  /**
   * The command that starts a container: `command` with `args`, under pasta
   * where the container gets pasta's network. A command that only reaches a
   * running container (`exec`, and the control commands) runs as it is.
   */
  #starting(
    command: string,
    args: readonly string[],
  ): { command: string; args: string[] } {
    const pasta = this.#pasta();
    if (pasta === undefined) return { command, args: [...args] };
    if (this.config.setpriv === undefined) {
      throw new Error(
        "a container under pasta would outlive a pasta that is stopped, " +
          "since no `setpriv` was given to tie it to pasta",
      );
    }
    const underPasta = [
      ...pastaArgs(
        this.config.forwardedHostPorts ?? [],
        this.config.internet === true,
      ),
      ...(this.config.unshare !== undefined ? PASTA_ROOT_ARGS : []),
      "--log-file",
      joinHostPath(this.config.scratchDir, "pasta.log"),
      "--",
      this.config.setpriv,
      ...SETPRIV_ARGS,
      "--",
      command,
      ...args,
    ];
    if (this.config.unshare === undefined) {
      return { command: pasta, args: underPasta };
    }
    return {
      command: this.config.unshare,
      args: [...UNSHARE_ARGS, "--", pasta, ...underPasta],
    };
  }

  /**
   * One container per call. Deno cannot hand a child arbitrary descriptors,
   * so a shell opens the context and result files as fds 3 and 4 and execs
   * runsc; on the Mac the darwin runsc carries those fds into the VM, on
   * Linux runsc reads and writes them directly. Both files are private to
   * this call under the run's scratch directory.
   */
  async #runOnce(
    request: SandboxCommandRequest,
  ): Promise<SandboxCommandResult> {
    const callId = `c-${this.#runTag}-${crypto.randomUUID().slice(0, 8)}`;
    // Validated before anything is written or registered.
    const specText = this.#spec(request);
    // Registered before anything is awaited, so a close() that begins while
    // the call is set up finds it.
    let ended!: () => void;
    const call = {
      stop: new AbortController(),
      ended: new Promise<void>((resolve) => (ended = resolve)),
      started: false,
    };
    this.#calls.set(callId, call);
    try {
      return await this.#setUpAndRun(request, callId, specText, call);
    } finally {
      this.#calls.delete(callId);
      ended();
    }
  }

  /** {@link RunscSandboxRuntime.#runOnce}, once the call is registered. */
  async #setUpAndRun(
    request: SandboxCommandRequest,
    callId: string,
    specText: string,
    call: { stop: AbortController; started: boolean },
  ): Promise<SandboxCommandResult> {
    const underPasta = this.#pasta() !== undefined;
    this.#liveCalls.add(callId);
    const bundleDir = await this.#writeBundle(callId, specText).catch(
      (error) => {
        this.#liveCalls.delete(callId);
        throw error;
      },
    );
    const contextPath = joinHostPath(bundleDir, "cfc-invocation-context.json");
    const resultPath = joinHostPath(bundleDir, "cfc-result.json");
    // Both descriptors go with `--cfc` or not at all: a runsc that is not
    // tracking refuses them rather than take a context it would drop.
    const withContext = request.cfcInvocationContext !== undefined &&
      this.config.cfcPolicyPath !== undefined;
    if (withContext) {
      await Deno.writeTextFile(
        contextPath,
        `${JSON.stringify(request.cfcInvocationContext, null, 2)}\n`,
      );
    }
    const withResult = this.config.cfcPolicyPath !== undefined;
    const runscArgs = [
      ...this.#globalArgs(underPasta ? callId : undefined),
      "run",
      ...(withContext ? ["--cfc-invocation-context-fd", "3"] : []),
      ...(withResult ? ["--cfc-result-fd", "4"] : []),
      "--bundle",
      bundleDir,
      callId,
    ];
    // `exec 3<ctx 4>result` then exec runsc: the descriptors are inherited
    // at the numbers runsc was told, and nothing else about the environment
    // changes. Under pasta the shell's name is the call's start mark, which
    // it writes to stderr first (pastaStartMark).
    const startMark = underPasta ? pastaStartMark(callId) : undefined;
    const shellArgs = [
      "-c",
      `${
        startMark !== undefined ? `printf '%s\\n' "$0" >&2; ` : ""
      }exec 3<"$1" 4>"$2"; shift 2; exec "$@"`,
      startMark ?? "sh",
      withContext ? contextPath : "/dev/null",
      withResult ? resultPath : "/dev/null",
      this.config.runscBinary,
      ...runscArgs,
    ];
    // The bundle (and the context and result files in it) goes whatever
    // happens below: a run that throws — a timeout, a runsc that will not
    // start — must not leave one behind per call, since the bash tool turns
    // timeouts into recoverable results and the model may repeat them.
    try {
      let result: ProcessRunResult;
      try {
        // A close() that began while the bundle was written found nothing of
        // this call to stop yet; nothing awaits between here and the start,
        // so one that begins after this finds it registered.
        if (this.#closed) {
          throw new Error("sandbox runtime closed before the call started");
        }
        call.started = true;
        result = await this.#runner.run({
          ...this.#starting("/bin/sh", shellArgs),
          stdin: request.stdin,
          timeoutMs: request.timeoutMs,
          ...(underPasta ? { signal: call.stop.signal } : {}),
        });
      } finally {
        // A timed-out or killed run leaves the container registered; make
        // sure the sandbox is gone before the bundle it was started from.
        // Not under pasta: the state of a container started there records
        // pids of pasta's PID namespace, and a control command run out here
        // would signal whatever process of this one has that pid. There the
        // run ends only once pasta has, and every process of its namespace
        // with it (see SETPRIV_ARGS), so all that is left is the state of a
        // container whose `runsc run` died before it could remove it.
        if (underPasta) {
          await Deno.remove(this.#stateRoot(callId), { recursive: true })
            .catch((error) => {
              if (!(error instanceof Deno.errors.NotFound)) throw error;
            });
        } else {
          await this.#destroyContainer(callId);
        }
        this.#liveCalls.delete(callId);
      }
      const commandResult: SandboxCommandResult = {
        stdout: result.stdout,
        stderr: startMark !== undefined
          ? afterPastaStart(result.stderr, startMark)
          : result.stderr,
        exitCode: result.exitCode,
      };
      if (!withResult) {
        return commandResult;
      }
      let cfcResult: CfcSandboxResult;
      try {
        const text = await Deno.readTextFile(resultPath);
        const parsed = JSON.parse(text) as RunscCfcResultSidecar;
        cfcResult = cfcResultFromRunscSidecar(parsed, callId, commandResult);
      } catch (error) {
        cfcResult = deniedCfcResult(
          "runsc_cfc_result_fd_unreadable",
          "runsc did not deliver a CFC result on the result descriptor",
          {
            containerId: callId,
            error: describeFailure(error),
          },
        );
      }
      return { ...commandResult, cfcResult };
    } finally {
      await Deno.remove(bundleDir, { recursive: true }).catch(() => undefined);
    }
  }

  /**
   * A container id for a new session. Minted, not derived from the name:
   * runsc resolves abbreviated ids, so with the name in the id a session
   * `build` ran inside the container of `build2`, and `a` became ambiguous
   * once `ab` existed (review, verified live). A fixed-width counter under
   * this runtime's tag makes no id a prefix of another, differs for names
   * that differ only in case, and is never reused, so a session started
   * again after it ended does not meet what the old one left behind.
   */
  #mintSessionContainerId(): string {
    this.#sessionsStarted += 1;
    return `s-${this.#runTag}-${
      String(this.#sessionsStarted).padStart(4, "0")
    }`;
  }

  /** Whether the session's container is there and running, asked of runsc. */
  async #containerRunning(state: SessionState): Promise<boolean> {
    if (state.ended) return false;
    const st = await this.#control(["state", state.containerId]);
    return st !== undefined && st.exitCode === 0 &&
      /"status":\s*"running"/.test(st.stdout);
  }

  /** Forget a session and take down everything it held. */
  async #dropSession(state: SessionState, lostBecause?: string): Promise<void> {
    if (this.#sessions.get(state.name) === state) {
      this.#sessions.delete(state.name);
      if (lostBecause !== undefined) {
        this.#lostSessions.set(state.name, lostBecause);
      }
    }
    state.handle?.kill("SIGKILL");
    await this.#destroyContainer(state.containerId);
    await waitUpTo(state.handle?.exited ?? Promise.resolve(), 5_000);
    if (state.bundleDir !== "") {
      await Deno.remove(state.bundleDir, { recursive: true }).catch(() =>
        undefined
      );
    }
  }

  /**
   * Start a session's container on first use: an attached `runsc run` kept
   * as a child of this process, whose init reads the stdin pipe this
   * process holds. Ready once `runsc state` says running.
   */
  #ensureSession(session: string): SessionState {
    if (!SANDBOX_SESSION_NAME_PATTERN.test(session)) {
      throw new SandboxSessionUnavailableError(
        `invalid sandbox session name ${
          JSON.stringify(session)
        }: use 1 to 32 letters, digits, '_', '.' or '-', starting with a letter or digit`,
        "invalid-name",
      );
    }
    const lost = this.#lostSessions.get(session);
    if (lost !== undefined) {
      // Told once. The model must not carry on as if the files and
      // processes it left in the session were still there.
      this.#lostSessions.delete(session);
      throw new SandboxSessionUnavailableError(
        `sandbox session "${session}" ended (${lost}) and its state is lost; name it again to start an empty session`,
        "session-lost",
      );
    }
    const existing = this.#sessions.get(session);
    if (existing !== undefined) return existing;
    if (this.#sessions.size >= RUNSC_MAX_SESSIONS) {
      throw new SandboxSessionUnavailableError(
        `this run already holds ${RUNSC_MAX_SESSIONS} sandbox sessions (${
          [...this.#sessions.keys()].join(", ")
        }); reuse one of them, or run without a session`,
        "session-limit",
      );
    }
    const state: SessionState = {
      name: session,
      containerId: this.#mintSessionContainerId(),
      bundleDir: "",
      ready: Promise.resolve(),
      ended: false,
    };
    const start = async (): Promise<void> => {
      const spec = this.#spec({
        // Waits on stdin, which this process holds open: EOF is the harness
        // going away, and the container goes with it.
        argv: [this.config.shellPath, "-c", "while read -r _; do :; done"],
        cwd: this.defaultWorkingDirectory(),
      });
      state.bundleDir = await this.#writeBundle(state.containerId, spec);
      const spawn = this.#runner.spawn;
      if (spawn === undefined) {
        throw new Error(
          "process runner cannot keep a session alive (no spawn)",
        );
      }
      const handle = spawn.call(this.#runner, {
        ...this.#starting(this.config.runscBinary, [
          ...this.#globalArgs(),
          "run",
          "--bundle",
          state.bundleDir,
          state.containerId,
        ]),
        stdin: "held",
      });
      state.handle = handle;
      let exitCode: number | undefined;
      handle.exited.then((status) => {
        exitCode = status.exitCode;
        state.ended = true;
      });
      const deadline = Date.now() + this.config.sessionStartTimeoutMs;
      while (Date.now() < deadline) {
        if (state.ended) {
          throw new Error(
            `its container exited with code ${
              exitCode ?? "unknown"
            } before it was running`,
          );
        }
        const st = await this.#control(["state", state.containerId]);
        if (
          st !== undefined && st.exitCode === 0 &&
          /"status":\s*"running"/.test(st.stdout)
        ) {
          return;
        }
        await waitUpTo(handle.exited, 25);
      }
      throw new Error(
        `it did not start within ${this.config.sessionStartTimeoutMs}ms`,
      );
    };
    state.ready = start().catch(async (error) => {
      // A start that failed is not cached: the entry goes, so does whatever
      // the attempt created, and the refusal is one the model can act on.
      await this.#dropSession(state);
      throw new SandboxSessionUnavailableError(
        `sandbox session "${session}" could not start: ${
          describeFailure(error)
        }; run without a session, or try again`,
        "start-failed",
      );
    });
    // Awaited by every caller; marked handled so a session nobody awaits
    // (a close racing the start) is not an unhandled rejection.
    state.ready.catch(() => undefined);
    this.#sessions.set(session, state);
    return state;
  }

  async #runInSession(
    request: SandboxCommandRequest,
    session: string,
  ): Promise<SandboxCommandResult> {
    const mode = request.cfcInvocationContext?.cfcEnforcementMode;
    if (mode !== undefined && !sandboxSessionsAllowedUnder(mode)) {
      // See the header: a session's result cannot vouch for what reaches
      // the call's output, so an enforcing run gets no session at all.
      throw new SandboxSessionUnavailableError(
        `sandbox sessions are not available under cfc enforcement mode '${mode}': a session's CFC result cannot vouch for everything that reaches its output; run this command without a session`,
        "enforcing-mode",
      );
    }
    const cwd = this.#cwd(request.cwd);
    const state = this.#ensureSession(session);
    await state.ready;
    if (this.#closed) {
      throw new Error("sandbox runtime is closed");
    }
    if (state.ended) {
      await this.#dropSession(state);
      throw new SandboxSessionUnavailableError(
        `sandbox session "${session}" ended (its container exited) and its state is lost; name it again to start an empty session`,
        "session-lost",
      );
    }
    // Per call, the same transport a fresh container gets: the context on
    // fd 3, the result on fd 4, both private files under scratch that go
    // when the call does.
    const callId = `x-${this.#runTag}-${crypto.randomUUID().slice(0, 8)}`;
    const callDir = joinHostPath(this.config.scratchDir, "calls", callId);
    await Deno.mkdir(callDir, { recursive: true, mode: 0o700 });
    const contextPath = joinHostPath(callDir, "cfc-invocation-context.json");
    const resultPath = joinHostPath(callDir, "cfc-result.json");
    // Both descriptors go with `--cfc` or not at all: a runsc that is not
    // tracking refuses them rather than take a context it would drop.
    const withContext = request.cfcInvocationContext !== undefined &&
      this.config.cfcPolicyPath !== undefined;
    const withResult = this.config.cfcPolicyPath !== undefined;
    try {
      if (withContext) {
        await Deno.writeTextFile(
          contextPath,
          `${JSON.stringify(request.cfcInvocationContext, null, 2)}\n`,
        );
      }
      const runscArgs = [
        ...this.#globalArgs(),
        "exec",
        ...(withContext ? ["--cfc-invocation-context-fd", "3"] : []),
        ...(withResult ? ["--cfc-result-fd", "4"] : []),
        "--cwd",
        cwd,
        ...Object.entries(request.env ?? {})
          .sort(([a], [b]) => a.localeCompare(b))
          .flatMap(([k, v]) => ["--env", `${k}=${v}`]),
        ...(this.config.containerUser !== undefined
          ? ["--user", this.config.containerUser]
          : []),
        state.containerId,
        ...request.argv,
      ];
      let result: ProcessRunResult;
      try {
        result = await this.#runner.run({
          command: "/bin/sh",
          args: [
            "-c",
            'exec 3<"$1" 4>"$2"; shift 2; exec "$@"',
            "sh",
            withContext ? contextPath : "/dev/null",
            withResult ? resultPath : "/dev/null",
            this.config.runscBinary,
            ...runscArgs,
          ],
          stdin: request.stdin,
          timeoutMs: request.timeoutMs,
        });
      } catch (error) {
        // A timeout stops the host side of the exec only: the command would
        // keep running in the session, with the workspace and the network,
        // and a retry would stack another on top (review, verified live).
        // There is no handle on the one process, so the session goes.
        await this.#dropSession(
          state,
          error instanceof Error && error.name === "ProcessTimeoutError"
            ? "a command in it timed out and was stopped with the session"
            : "a command in it could not be run",
        );
        throw error;
      }
      if (result.exitCode !== 0 && !(await this.#containerRunning(state))) {
        // runsc returns 128 with nothing on stdout when it could not reach
        // the container at all, and a command that ran can exit the same
        // way, so whether the command ran is not known. Anything else is a
        // command that took the container down with it, whose own result
        // stands.
        const unknownIfRan = result.exitCode === 128 && result.stdout === "";
        await this.#dropSession(
          state,
          unknownIfRan ? undefined : "its container exited",
        );
        if (unknownIfRan) {
          throw new SandboxSessionUnavailableError(
            `sandbox session "${session}" ended (its container exited) and its state is lost; name it again to start an empty session`,
            "session-ended-during-call",
          );
        }
      }
      const commandResult: SandboxCommandResult = {
        stdout: result.stdout,
        stderr: result.stderr,
        exitCode: result.exitCode,
      };
      if (!withResult) {
        return commandResult;
      }
      let cfcResult: CfcSandboxResult;
      try {
        const text = await Deno.readTextFile(resultPath);
        const parsed = JSON.parse(text) as RunscCfcResultSidecar;
        cfcResult = cfcResultFromRunscSidecar(
          parsed,
          state.containerId,
          commandResult,
        );
      } catch (error) {
        cfcResult = deniedCfcResult(
          "runsc_cfc_result_fd_unreadable",
          "runsc exec did not deliver a CFC result on the result descriptor",
          {
            containerId: state.containerId,
            error: describeFailure(error),
          },
        );
      }
      return { ...commandResult, cfcResult };
    } finally {
      await Deno.remove(callDir, { recursive: true }).catch(() => undefined);
    }
  }

  async run(request: SandboxCommandRequest): Promise<SandboxCommandResult> {
    if (this.#closed) {
      throw new Error("sandbox runtime is closed");
    }
    const refusal = this.#refusedForEnforcement(request);
    if (refusal !== undefined) return refusal;
    if (request.session !== undefined) {
      if (this.#pasta() !== undefined) {
        throw new SandboxSessionUnavailableError(
          "sandbox sessions are not offered under pasta's network: pasta " +
            "starts a session's container in a PID namespace of its own, " +
            "which the session's later calls cannot reach",
          "start-failed",
        );
      }
      return await this.#runInSession(request, request.session);
    }
    return await this.#runOnce(request);
  }

  runShell(request: SandboxShellRequest): Promise<SandboxCommandResult> {
    return this.run({
      argv: [
        this.config.shellPath,
        "-lc",
        request.command,
        this.config.shellPath,
        ...(request.args ?? []),
      ],
      cwd: request.cwd,
      env: request.env,
      stdin: request.stdin,
      timeoutMs: request.timeoutMs,
      cfcInvocationContext: request.cfcInvocationContext,
      session: request.session,
    });
  }

  /** Session container ids currently alive, for tests and diagnostics. */
  sessionContainerIds(): string[] {
    return [...this.#sessions.values()].map((s) => s.containerId);
  }

  /**
   * Stop everything this runtime started: every session, and every fresh
   * call still in flight (a call racing the close, or one whose run was
   * interrupted). Idempotent.
   */
  async close(): Promise<void> {
    this.#closed = true;
    try {
      await this.closePatternPreview();
    } finally {
      await this.#closeCallsAndSessions();
    }
  }

  async #closeCallsAndSessions(): Promise<void> {
    const sessions = [...this.#sessions.values()];
    this.#sessions.clear();
    this.#lostSessions.clear();
    for (const state of sessions) {
      await state.ready.catch(() => undefined);
      await this.#dropSession(state);
    }
    // A call under pasta is stopped through pasta, and its container ends
    // with it; one not yet started refuses to start. Both are waited for,
    // their bundles and state gone, before anything here is taken down. A
    // started call off pasta has its container destroyed below.
    const waited: Promise<void>[] = [];
    for (const call of this.#calls.values()) {
      if (this.#pasta() !== undefined) {
        call.stop.abort(
          new Error("the sandbox runtime closed while the call was running"),
        );
      }
      if (this.#pasta() !== undefined || !call.started) {
        waited.push(call.ended);
      }
    }
    await Promise.all(waited);
    for (const callId of [...this.#liveCalls]) {
      // Not under pasta, for the reason `#runOnce` gives.
      if (this.#pasta() === undefined) await this.#destroyContainer(callId);
      await Deno.remove(
        joinHostPath(this.config.scratchDir, "bundles", callId),
        { recursive: true },
      ).catch(() => undefined);
    }
    // The scratch tree is this run's; take it down when nothing is left in
    // it (non-recursive on purpose: anything still there is evidence). The
    // hosts file, the resolver configuration and pasta's log are the
    // runtime's own, not evidence.
    for (const file of ["hosts", "resolv.conf", "pasta.log"]) {
      await Deno.remove(joinHostPath(this.config.scratchDir, file)).catch(() =>
        undefined
      );
    }
    for (const sub of ["calls", "bundles", "state"]) {
      await Deno.remove(joinHostPath(this.config.scratchDir, sub)).catch(() =>
        undefined
      );
    }
    await Deno.remove(this.config.scratchDir).catch(() => undefined);
  }
}
