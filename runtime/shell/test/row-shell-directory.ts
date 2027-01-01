/** Native directory, build publication and owner setup for live shell tests. */

import { expect } from "@std/expect";
import { dirname, fromFileUrl } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import { parseAddressStrict } from "@commonfabric/client/address";
import {
  type Bytes,
  inviteArguments,
  spaceVerbs,
} from "@commonfabric/client/protocol";

import { addArguments, committed } from "../../client/conformance/matrix.ts";
import { browserWasm, withServer } from "../../client/integration/browser.ts";
import {
  createSpace,
  instantiate,
} from "../../client/integration/directory.ts";
import { RowDriver } from "../../client/src/driver/mod.ts";
import { buildFixture } from "../../client/scripts/native-fixture.ts";
import { spaceDatabase } from "../../client/scripts/space-path.ts";
import { buildShell } from "../../client/src/boot/assets.ts";
import { assetPath, buildManifest } from "../../client/src/boot/manifest.ts";
import {
  authenticateSocket,
  signSocketInvocation,
} from "../../client/src/host/transport.ts";
import {
  didFromDigest,
  parseDid,
  SigningKey,
} from "../../client/src/identity/mod.ts";
import {
  connect,
  type Deployment,
  receipt,
  resolveRoot,
} from "./row-shell-wire.ts";

/** Publishes a minimal replacement inventory for native signing and client verification. */
async function publish(dir: string) {
  const text = new TextEncoder();
  return await publishFiles(dir, {
    "index.html": text.encode("<main></main>"),
    "main.js": text.encode("export {}"),
    "worker.js": text.encode("postMessage(1)"),
    "commonfabric_core_wasm.wasm": Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0),
  });
}

/** Publishes immutable assets and the inventory signed by the native directory. */
export async function publishFiles(
  dir: string,
  files: Parameters<typeof buildManifest>[0],
) {
  const text = new TextEncoder();
  const manifest = buildManifest(files);
  const write = async (path: string, bytes: Bytes) => {
    await Deno.mkdir(dirname(dir + path), { recursive: true });
    await Deno.writeFile(dir + path, bytes);
  };
  for (const file of manifest.files) await write(file.path, files[file.name]!);
  const bytes = text.encode(JSON.stringify(manifest));
  await write(assetPath("build-manifest.json", sha256(bytes).toHex()), bytes);
  await write("/build-manifest.json", bytes);
  return manifest;
}

type Installed = Deployment & { space: string; instance: string };

/** The build of the core that `installBuild()` started, if it did. */
let core: ReturnType<typeof browserWasm> | undefined;

/**
 * Returns an installer that builds `entry` as the page module, with the
 * dedicated worker and the core from the same checkout, and publishes them
 * as the deployment's signed build. The core is the same for every deployment
 * and takes many seconds to optimize, so all tests of a file share one build.
 * Each deployment gets its own copy of the files.
 */
export function installBuild(entry: string) {
  return async (dir: string, identity: string) => {
    await Deno.mkdir(dir);
    const wasm = "commonfabric_core_wasm.wasm";
    const [{ js, worker, map }, binary] = await Promise.all([
      buildShell(entry),
      core ??= browserWasm(),
    ]);
    const files = {
      "index.html": new TextEncoder().encode(
        `<!doctype html><meta charset=utf-8><link rel="icon" href="data:,">` +
          `<meta name="server" content="${identity}"><main></main>` +
          (entry.endsWith("/row/start.ts")
            ? '<script type="module" data-worker="/worker.js" data-wasm="/commonfabric_core_wasm.wasm" src="/main.js"></script>'
            : '<script type="module" src="/main.js"></script>'),
      ),
      "main.js": js,
      "map.js": map,
      "worker.js": worker,
      [wasm]: binary,
    };
    for (const [name, bytes] of Object.entries(files)) {
      await Deno.writeFile(dir + "/" + name, bytes);
    }
    return publishFiles(dir, files);
  };
}

/** What a test does with the directory after its first run. */
interface NextRun {
  space: string;

  /** Changes the files while no server uses them. */
  stopped?: () => Promise<void>;

  /** Uses the directory, which has the same address again. */
  visit: () => Promise<void>;
}

/** Installs the conformance root on a stopped directory and instantiates it as owner. */
export async function withDirectory(
  owner: SigningKey,
  guest: string,
  run: (
    deployment: Installed,
    manifest: ReturnType<typeof buildManifest>,
    assets: string,
  ) => Promise<void | NextRun>,
  install: (
    dir: string,
    identity: string,
  ) => Promise<ReturnType<typeof buildManifest>> = publish,
  devReload = false,
  settings: Record<string, unknown> = {},
  binary: "commonfabric-row-server" | "cf" = "commonfabric-row-server",
  ownerQuota = guest === owner.did ? 2 : 1,
  otherQuota?: number,
) {
  const dir = await Deno.makeTempDir();
  try {
    const { fixture, server } = await buildFixture(
      dir,
      fromFileUrl(
        new URL("../../core/server/tests/driver.rs", import.meta.url),
      ),
      binary,
    );
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const identity = new SigningKey(seed).did;

    const manifest = await install(dir + "/public", identity);
    await Deno.writeFile(dir + "/seed", seed, { mode: 0o600 });
    await Deno.writeTextFile(
      dir + "/creation.json",
      JSON.stringify({
        default: otherQuota,
        creators: { [guest]: 1, [owner.did]: ownerQuota },
        invitation_lifetime_ms: 120000,
        invitation_by_secret: true,
      }),
    );
    const config = {
      ...settings,
      server: identity,
      static_dir: dir + "/public",
      data_dir: dir,
    };
    const path = dir + "/server.json";
    const args = binary === "cf"
      ? ["serve", "--compile-mode", "in-process", "--config", path]
      : ["--compile-mode", "in-process", path];
    const env = {
      CF_SIGNING_SEED_FILE: dir + "/seed",
      CF_DEV_RELOAD: String(devReload),
    };
    const start = async (
      visit: (url: string) => Promise<void>,
      listen = "127.0.0.1:0",
    ) => {
      await Deno.writeTextFile(path, JSON.stringify({ ...config, listen }));
      await withServer(server, args, (host) => visit("http://" + host), env);
    };
    const lineage = "01".repeat(32);
    let target: Awaited<ReturnType<typeof createSpace>> | undefined;
    await start(async (url) => {
      target = await createSpace(url, identity, owner, lineage);
    });
    if (!target) throw new Error("Missing test space");
    const db = spaceDatabase(dir, target.space);
    const installed = await new Deno.Command(fixture, {
      cwd: dir,
      args: [db],
      stderr: "inherit",
    }).output();
    expect(installed.success).toBe(true);
    let next: NextRun & { listen: string } | undefined;
    const { space, instance } = target;
    await start(async (url) => {
      const driver = await RowDriver.connectDirectory(
        url,
        owner,
        identity,
        space,
      );
      try {
        await instantiate(driver, lineage);
      } finally {
        await driver.close();
      }
      const result = await run(
        { url, identity, space, instance },
        manifest,
        config.static_dir,
      );
      if (result) next = { ...result, listen: new URL(url).host };
    });
    if (next) {
      await next.stopped?.();
      await start(next.visit, next.listen);
    }
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

/** Issues a single-use writer invitation for a fresh space. */
export async function invite(deployment: Installed, key: SigningKey) {
  await using owner = await connect(deployment);
  const { socket } = owner;
  await authenticateSocket(socket, { key, identity: deployment.identity });
  const { space, instance } = deployment;
  const verbId = spaceVerbs.invite;
  const id = crypto.getRandomValues(new Uint8Array(16));
  const secret = crypto.getRandomValues(new Uint8Array(32));
  const args = inviteArguments({
    id,
    secret,
    uses: 1,
    role: 2,
    note: "Join as writer",
    spaceName: "Café",
    inviterName: "Renée",
    expiresAtMs: BigInt(Date.now() + 60000),
  });
  const clientEventId = crypto.getRandomValues(new Uint8Array(32)).toHex();
  socket.send(
    await signSocketInvocation(socket, {
      kind: "event",
      space,
      instance,
      handler: verbId,
      clientEventId,
      createdAtMs: Date.now(),
      arguments: args,
      sessionValues: new Uint8Array(),
      dependencies: [],
    }, true),
  );
  expect((await receipt(socket)).outcomes[0]).toMatchObject({
    kind: "committed",
    clientEventId,
  });
  const address = "cf://" + new URL(deployment.url).host + "/" +
    didFromDigest(Uint8Array.fromHex(space)) +
    "/~space";
  const url = new URL("/join", deployment.url);
  url.searchParams.set("address", address);
  url.searchParams.set("invite", id.toHex());
  url.searchParams.set("instance", instance);
  url.hash = secret.toBase64({ alphabet: "base64url", omitPadding: true });
  return url;
}

/** Decodes the compiler output through the pinned Rust IR crate. */
export async function checkSender(
  dir: string,
  relations: Record<string, number>,
) {
  const { fixture } = await buildFixture(
    dir,
    fromFileUrl(new URL("./row-interface.rs", import.meta.url)),
  );
  const result = await new Deno.Command(fixture, {
    args: [
      dir + "/root.plan",
      ...["offers", "choices", "blocked", "spaces"].map((name) =>
        String(relations["entry#Home." + name])
      ),
    ],
    stderr: "inherit",
  }).output();
  expect(result.success).toBe(true);
  return Number(new TextDecoder().decode(result.stdout));
}

/** The grouped template renders one button for each key already present. */
export async function seedCounter(
  deployment: Deployment,
  key: SigningKey,
  address: string,
) {
  await using owner = await connect(deployment);
  const { socket } = owner;
  await authenticateSocket(socket, { key, identity: deployment.identity });
  const space = parseDid(parseAddressStrict(address).space!)!.toHex();
  const root = await resolveRoot(socket, { space, address });
  const event = {
    kind: "event" as const,
    space,
    instance: root.instance,
    handler: root.handler,
    planHash: root.description.planHash,
    clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
    createdAtMs: Date.now(),
    dependencies: [],
    sessionValues: new Uint8Array(),
    arguments: addArguments(7),
  };
  socket.send(await signSocketInvocation(socket, event));
  committed(event, (await receipt(socket)).outcomes[0]);
  return root;
}

/**
 * Runs in the page. While the page's global `worker.held` is a list, each call
 * to a worker waits in it.
 */
export function installWorkerHold() {
  const post = Worker.prototype.postMessage;
  const worker: { held?: (() => void)[] } = {};
  Object.assign(globalThis, { worker });
  Worker.prototype.postMessage = function (
    this: Worker,
    message: unknown,
    transfer?: Transferable[] | StructuredSerializeOptions,
  ) {
    const options = Array.isArray(transfer) ? { transfer } : transfer;
    const send = () => post.call(this, message, options);
    if (worker.held) worker.held.push(send);
    else send();
  };
}

/** Runs in the page. Passes on each call that waits, and holds no other. */
export const releaseWorker =
  "{ const { held } = worker; worker.held = undefined; held.forEach((send) => send()); }";

/**
 * Saves the pattern at `source`, with the modules beside it that `imports`
 * names, and returns the identifier of a new instance in the driver's space.
 */
export async function saveInstance(
  driver: RowDriver,
  source: URL,
  imports: readonly string[] = [],
): Promise<string> {
  const entry = "main.tsx";
  const { result } = await driver.save(
    {
      entry,
      modules: new Map([
        [entry, await Deno.readFile(source)],
        ...await Promise.all(
          imports.map(async (name) =>
            [name, await Deno.readFile(new URL(name, source))] as const
          ),
        ),
      ]),
    },
    "init",
    undefined,
    {
      condition: { kind: "first" },
      clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
    },
  );
  if (result.kind !== "accepted" || result.outcome.kind !== "committed") {
    throw new Error("Save failed");
  }
  const { lineage } = JSON.parse(new TextDecoder().decode(result.lock));
  return await instantiate(driver, lineage, false);
}
