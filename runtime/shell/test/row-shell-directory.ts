/** Native directory, build publication and owner setup for live shell tests. */

import { expect } from "@std/expect";
import { dirname, fromFileUrl } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import {
  type Bytes,
  decodeSpaceMessage,
  encodeMessage,
  encodeSpaceMessage,
  genesisSigningBytes,
  inviteArguments,
  spaceReviewEvidence,
  spaceReviewSigningBytes,
  spaceVerbs,
} from "@commonfabric/row-client/protocol";

import { receive } from "../../row-client/conformance/matrix.ts";
import { withShellDirectory as withServer } from "../../row-client/integration/browser.ts";
import { buildFixture } from "../../row-client/scripts/native-fixture.ts";
import {
  assetPath,
  buildManifest,
} from "../../row-client/src/boot/manifest.ts";
import { authenticateSocket } from "../../row-client/src/host/transport.ts";
import { parseDid, SigningKey } from "../../row-client/src/identity/mod.ts";
import { connect, type Deployment, receipt } from "./row-shell-wire.ts";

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
  for (const file of manifest.files) await write(file.path, files[file.name]);
  const bytes = text.encode(JSON.stringify(manifest));
  await write(assetPath("build-manifest.json", sha256(bytes).toHex()), bytes);
  await write("/build-manifest.json", bytes);
  return manifest;
}

/** Installs the conformance root and enables the stock server's delegation provider. */
export async function withDirectory(
  owner: SigningKey,
  guest: string,
  run: (
    deployment: Deployment,
    manifest: ReturnType<typeof buildManifest>,
    assets: string,
  ) => Promise<void | { space: string; visit: () => Promise<void> }>,
  install: (
    dir: string,
    identity: string,
  ) => Promise<ReturnType<typeof buildManifest>> = publish,
) {
  const dir = await Deno.makeTempDir();
  try {
    const { fixture, server } = await buildFixture(
      dir,
      fromFileUrl(
        new URL("../../core/server/tests/driver.rs", import.meta.url),
      ),
    );
    const installed = await new Deno.Command(fixture, { cwd: dir }).output();
    expect(installed.success).toBe(true);
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const identity = new SigningKey(seed).did;
    const peer = new SigningKey().did;
    const manifest = await install(dir + "/public", identity);
    await Deno.writeFile(dir + "/seed", seed, { mode: 0o600 });
    await Deno.writeFile(
      dir + "/pair",
      crypto.getRandomValues(new Uint8Array(32)),
      { mode: 0o600 },
    );
    await Deno.writeTextFile(dir + "/revocations", "[]");
    await Deno.writeTextFile(
      dir + "/creation.json",
      JSON.stringify({
        creators: { [owner.did]: 1 },
        plans: ["root.plan"],
        invitation_lifetime_ms: 120000,
        invitation_by_secret: true,
      }),
    );
    const config = {
      server: identity,
      principals: [...new Set([owner.did, guest])],
      static_dir: dir + "/public",
      known_peers: { [peer]: "127.0.0.1:0" },
      peer_secrets: { [peer]: dir + "/pair" },
      peer_homes: [{
        issuer: guest,
        peer,
        generation: 0,
        journal: dir + "/revocations",
      }],
    };
    const path = dir + "/server.json";
    const args = ["--compile-mode", "in-process", path];
    const env = { CF_ROW_SIGNING_SEED_FILE: dir + "/seed" };
    await Deno.writeTextFile(
      path,
      JSON.stringify({
        ...config,
        listen: "127.0.0.1:0",
        spaces: [],
        plans_dir: dir,
      }),
    );
    let next:
      | { space: string; listen: string; visit: () => Promise<void> }
      | undefined;
    await withServer(server, args, async (host) => {
      const result = await run(
        { url: "http://" + host, identity },
        manifest,
        config.static_dir,
      );
      if (result) next = { ...result, listen: host };
    }, env);
    // The directory releases projected rows. The single-space server
    // supplies engine frames with executable dictionaries for the same store.
    if (next) {
      const { listen, space, visit } = next;
      await Deno.writeTextFile(
        path,
        JSON.stringify({
          ...config,
          listen,
          space,
          database: dir + "/spaces/data/" + space + "/space.sqlite",
          plans: [dir + "/root.plan"],
        }),
      );
      await withServer(server, args, visit, env);
    }
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

/** Issues a single-use writer invitation for a fresh space. */
export async function invite(deployment: Deployment, key: SigningKey) {
  await using owner = await connect(deployment);
  const { socket } = owner;
  await authenticateSocket(socket, { key, identity: deployment.identity });
  const signer = new SigningKey();
  const space = parseDid(signer.did)!.toHex();
  const genesis = {
    space,
    firstOwner: parseDid(key.did)!.toHex(),
    root: "01".repeat(32),
    createdAtMs: BigInt(Date.now()),
  };
  socket.send(encodeSpaceMessage({
    kind: "create",
    requestId: 1,
    genesis: {
      ...genesis,
      signature: signer.sign(genesisSigningBytes(genesis)).toHex(),
    },
  }));
  const reply = decodeSpaceMessage(await receive(socket));
  if (reply.kind !== "created" || reply.result.kind !== "created") {
    throw new Error("Space creation refused");
  }
  const instance = reply.result.spaceInstance;
  const verbId = spaceVerbs.invite;
  socket.send(
    encodeSpaceMessage({ kind: "review", space, verbId, requestId: 2 }),
  );
  const review = decodeSpaceMessage(await receive(socket));
  if (review.kind !== "nonce") throw new Error("Missing review nonce");
  const id = crypto.getRandomValues(new Uint8Array(16));
  const secret = crypto.getRandomValues(new Uint8Array(32));
  const args = inviteArguments({
    id,
    secret,
    uses: 1,
    role: 2,
    note: "Join as writer",
    expiresAtMs: BigInt(Date.now() + 60000),
  });
  const signed = spaceReviewSigningBytes({
    space,
    verbId,
    arguments: args,
    nonce: review.nonce,
    gestureTimeMs: BigInt(Date.now()),
    surface: "shell",
  });
  const clientEventId = crypto.getRandomValues(new Uint8Array(32)).toHex();
  socket.send(encodeMessage({
    kind: "event",
    space,
    instance,
    handler: verbId,
    clientEventId,
    createdAtMs: Date.now(),
    arguments: args,
    evidence: spaceReviewEvidence(signed, key.sign(signed)),
    sessionValues: new Uint8Array(),
    dependencies: [],
  }));
  expect((await receipt(socket)).outcomes[0]).toMatchObject({
    kind: "committed",
    clientEventId,
  });
  const address = "cf://" + new URL(deployment.url).host + "/" + signer.did +
    "/~space";
  const url = new URL("/row/join", deployment.url);
  url.searchParams.set("address", address);
  url.searchParams.set("invite", id.toHex());
  url.searchParams.set("instance", instance);
  url.hash = secret.toBase64({ alphabet: "base64url", omitPadding: true });
  return url;
}

/** Decodes the compiler output through the pinned Rust IR crate. */
export async function checkSender(dir: string) {
  const { fixture } = await buildFixture(
    dir,
    fromFileUrl(new URL("./row-interface.rs", import.meta.url)),
  );
  const result = await new Deno.Command(fixture, {
    args: [dir + "/root.plan"],
    stderr: "inherit",
  }).output();
  expect(result.success).toBe(true);
  return Number(new TextDecoder().decode(result.stdout));
}
