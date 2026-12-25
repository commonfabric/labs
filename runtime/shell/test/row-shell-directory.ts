/** Native directory, build publication and owner setup for live shell tests. */

import { expect } from "@std/expect";
import { dirname, fromFileUrl } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import { parseAddressStrict } from "@commonfabric/client/address";
import {
  type Bytes,
  decodeClientMessage,
  decodeServerMessage,
  inviteArguments,
  spaceVerbs,
} from "@commonfabric/client/protocol";
import { spaceDigest } from "@commonfabric/lib-shell/row";

import { addArguments, committed } from "../../client/conformance/matrix.ts";
import {
  type Page,
  run,
  withServer,
} from "../../client/integration/browser.ts";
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
  didFromPublicKey,
  parseDid,
  SigningKey,
} from "../../client/src/identity/mod.ts";
import { decodeSigned } from "../../client/src/trusted/interaction.ts";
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

/**
 * Returns an installer that builds `entry` as the page module, with the
 * dedicated worker and the core from the same checkout, and publishes them
 * as the deployment's signed build.
 */
export function installBuild(entry: string) {
  return async (dir: string, identity: string) => {
    await Deno.mkdir(dir);
    const wasm = "commonfabric_core_wasm.wasm";
    const [{ js, worker, map }] = await Promise.all([
      buildShell(entry),
      run("bash", ["runtime/core/wasm/build-browser.sh", dir + "/" + wasm]),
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
      [wasm]: await Deno.readFile(dir + "/" + wasm),
    };
    for (const [name, bytes] of Object.entries(files)) {
      if (name !== wasm) await Deno.writeFile(dir + "/" + name, bytes);
    }
    return publishFiles(dir, files);
  };
}

/** Installs the conformance root on a stopped directory and instantiates it as owner. */
export async function withDirectory(
  owner: SigningKey,
  guest: string,
  run: (
    deployment: Installed,
    manifest: ReturnType<typeof buildManifest>,
    assets: string,
  ) => Promise<void | { space: string; visit: () => Promise<void> }>,
  install: (
    dir: string,
    identity: string,
  ) => Promise<ReturnType<typeof buildManifest>> = publish,
  devReload = false,
  settings: Record<string, unknown> = {},
  binary: "commonfabric-row-server" | "cf" = "commonfabric-row-server",
  ownerQuota = guest === owner.did ? 2 : 1,
  defaultQuota?: number,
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
        creators: { [guest]: 1, [owner.did]: ownerQuota },
        default: defaultQuota,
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
    let next: { listen: string; visit: () => Promise<void> } | undefined;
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
    if (next) await start(next.visit, next.listen);
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

/** Drops the first successful redemption receipt before Home can record the join. */
export async function loseRedemptionReceipt(page: Page, space: string) {
  const committed = Promise.withResolvers<void>();
  const calls = { previews: 0, redemptions: 0 };
  await page.routeWebSocket("**/*", (socket) => {
    const upstream = socket.connectToServer();
    let redeem: string | undefined;
    socket.onMessage((payload) => {
      if (typeof payload !== "string" && payload[5] === 0) {
        const read = decodeClientMessage(new Uint8Array(payload));
        if (
          read.kind === "subscribe" && read.space === space &&
          read.view === 5
        ) calls.previews++;
      }
      if (typeof payload !== "string" && payload[5] === 41) {
        const event = decodeSigned(new Uint8Array(payload));
        if (
          event.kind === "event" &&
          spaceDigest(didFromPublicKey(event.spaceId)) === space &&
          event.target.handler === spaceVerbs.redeem
        ) {
          calls.redemptions++;
          if (calls.redemptions === 1) redeem = event.clientEventId.toHex();
        }
      }
      upstream.send(payload);
    });
    upstream.onMessage((payload) => {
      if (redeem && typeof payload !== "string" && payload[5] === 5) {
        const frame = decodeServerMessage(new Uint8Array(payload));
        if (
          frame.kind === "frame" &&
          frame.outcomes.some((outcome) =>
            outcome.clientEventId === redeem &&
            outcome.kind === "committed"
          )
        ) {
          committed.resolve();
          return;
        }
      }
      socket.send(payload);
    });
  });
  return { calls, committed: committed.promise };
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
