/** Installs native CLI plans in disposable signed directories for repeatable restarts. */

import { dirname, join, resolve } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import type { PlanLock } from "@commonfabric/pattern-language/for-testing-only";

import { openSession } from "../demo/session.ts";
import { root, run } from "../integration/browser.ts";
import { createSpace, instantiate, receive } from "../integration/directory.ts";
import { buildShell } from "../src/boot/assets.ts";
import { assetPath, buildManifest } from "../src/boot/manifest.ts";
import { RowDriver } from "../src/driver/mod.ts";
import {
  authenticateSocket,
  sessionSocket,
  signSocketInvocation,
} from "../src/host/transport.ts";
import { parseDid, SigningKey } from "../src/identity/mod.ts";
import {
  decodeServerMessage,
  FrameWriter,
  type ResultValue,
  type SaveCondition,
  spaceArguments,
  spaceVerbs,
} from "../src/protocol/mod.ts";
import {
  directorySizes,
  rssBytes,
  type ServerMemory,
} from "../scripts/bench-resources.ts";
import { buildFixture } from "../scripts/native-fixture.ts";
import { spaceDatabase } from "../scripts/space-path.ts";

const client = resolve(import.meta.dirname!, "..");
const wasm = "commonfabric_core_wasm.wasm";

/** Resolves the fixture loader and bundles the static demo once for all routes. */
export async function tools(temp: string, release: string, rebuild = false) {
  const external = Deno.env.has("CF_RELEASE_DIR") &&
    !rebuild;
  const fixture = external
    ? Deno.env.get("CF_FIXTURE") ?? join(release, "fixture")
    : (await buildFixture(temp, join(client, "demo/fixtures.rs"))).fixture;
  await Deno.stat(fixture);
  const binary = external
    ? join(dirname(release), "browser", wasm)
    : join(temp, wasm);
  if (!external) {
    await run("bash", [join(client, "../core/wasm/build-browser.sh"), binary]);
  }
  const bytes = await Deno.readFile(binary);
  const { js, worker, map } = await buildShell();
  const source = new TextDecoder().decode(js)
    .replaceAll(
      '"/main.js"',
      JSON.stringify(assetPath("worker.js", sha256(worker).toHex())),
    )
    .replaceAll(
      '"/' + wasm + '"',
      JSON.stringify(assetPath(wasm, sha256(bytes).toHex())),
    );
  const encoder = new TextEncoder();
  const assets = join(temp, "public");
  const resources = {
    [wasm]: bytes,
    "main.js": encoder.encode(source),
    "map.js": map,
    "worker.js": worker,
    "index.html": encoder.encode(
      '<!doctype html><meta charset=utf-8><meta name="viewport" content="width=device-width,initial-scale=1"><title>Row client</title><link rel="icon" href="data:,"><main id="app"></main><script type=module src="/main.js"></script>',
    ),
  };
  const manifest = buildManifest(resources);
  for (const file of manifest.files) {
    const target = join(assets, file.path);
    await Deno.mkdir(dirname(target), { recursive: true });
    await Deno.writeFile(target, resources[file.name]);
    await Deno.link(target, join(assets, file.name));
  }
  const inventory = encoder.encode(JSON.stringify(manifest));
  const path = join(
    assets,
    assetPath("build-manifest.json", sha256(inventory).toHex()),
  );
  await Deno.mkdir(dirname(path), { recursive: true });
  await Deno.writeFile(path, inventory);
  await Deno.writeTextFile(
    join(assets, "build-manifest.json"),
    JSON.stringify(manifest),
  );
  return {
    assets,
    fixture,
    jsBytes: resources["main.js"].length + worker.length,
    wasmBytes: bytes.length,
  };
}

/** Named columns in a pattern fixture are resolved against the actual native lock. */
export type SeedRow = {
  relation: string;
  id?: string;
  singleton?: boolean;
  fields: Record<string, unknown>;
  attest?: string[];
  subject?: number;
};

/** Compiles an entry and reads its manifest and lock. */
export async function compile(
  dir: string,
  release: string,
  entry: string,
  sourceRoot?: string,
) {
  await Deno.mkdir(dir);
  await run(join(release, "commonfabric-compiler"), [
    "--compile",
    entry,
    ...(sourceRoot ? ["--root", sourceRoot] : []),
    "--out-dir",
    dir,
  ]);
  const manifest: {
    entry: string;
    root: { root: string; planHash: string };
    links: { planHash: string; plan: string }[];
  } = JSON.parse(await Deno.readTextFile(join(dir, "manifest.json")));
  const root = manifest.root.root;
  for (const suffix of ["plan", "lock"]) {
    await Deno.link(
      join(dir, "root." + suffix),
      join(dir, "instance." + suffix),
    );
  }
  const lock: PlanLock = JSON.parse(
    await Deno.readTextFile(join(dir, "instance.lock")),
  );
  const relation = (name: string) => {
    const id =
      lock.relations.active[root + (name.startsWith("/") ? "" : ".") + name];
    if (id === undefined) throw new Error("Unknown relation " + name);
    return id;
  };
  return {
    dir,
    sourceRoot: sourceRoot ?? dirname(entry),
    entry: manifest.entry,
    links: manifest.links,
    lock,
    relation,
    root,
    hash: manifest.root.planHash,
  };
}

/** Facts that the native fixture tool reads from one compiled plan. */
export type PlanFacts = {
  /** Hashes of the plans that this plan links. */
  links: string[];

  inputs: number[];

  /** Each member collection's input and the field that orders its members. */
  collections: [input: number, order: number | null][];

  fields: Record<string, number[]>;
};

/** Reads facts from compiled plans in the order of their paths. */
export async function planFacts(
  fixture: string,
  paths: string[],
): Promise<PlanFacts[]> {
  return JSON.parse(await run(fixture, ["--facts"], undefined, paths));
}

/**
 * Selects the plans reachable from the root and binds its inputs to the
 * columns of the lock.
 */
export async function bindPlans(
  fixture: string,
  app: Awaited<ReturnType<typeof compile>>,
) {
  const { dir, links, lock, relation, root } = app;
  const [plan, ...linked] = await planFacts(
    fixture,
    ["root.plan", ...links.map((link) => link.plan)].map((file) =>
      join(dir, file)
    ),
  );

  // The manifest lists a dependency before each plan that links it.
  const plans = [join(dir, "root.plan")];
  const reachable = new Set(plan.links);
  for (const [i, link] of [...links.entries()].toReversed()) {
    if (!reachable.has(link.planHash)) continue;
    for (const hash of linked[i].links) reachable.add(hash);
    plans.splice(1, 0, join(dir, link.plan));
  }

  const members: Record<number, unknown> = {};
  for (const [id, order] of plan.collections) {
    if (order === null) throw new Error("Missing member ordering");
    members[id] = {
      order,
      collection: Array.from(
        sha256(new TextEncoder().encode(lock.lineage + "/" + id)),
      ),
    };
  }
  const known = new Set(plan.inputs);
  const inputs: number[][] = [];
  for (const [name, relation] of Object.entries(lock.relations.active)) {
    if (!name.startsWith(root + "/")) continue;
    for (const [key, field] of Object.entries(lock.fields[relation].active)) {
      if (lock.exports.active["input:" + root + "." + key] in members) continue;
      for (const prefix of ["state", "input"]) {
        const id = lock.exports.active[prefix + ":" + root + "." + key];
        if (known.has(id)) inputs.push([id, relation, field]);
      }
    }
  }
  function bootstrap(rows: SeedRow[], owner: string) {
    return {
      inputs,
      members,
      rows: rows.map(
        ({ relation: path, fields, attest, subject, ...other }) => {
          const id = relation(path);
          const field = (name: string) => {
            const key = lock.fields[id].active[name];
            if (key === undefined) throw new Error("Unknown field " + name);
            return key;
          };
          return {
            ...other,
            relation: id,
            subject: subject === 0 ? owner : undefined,
            attest: attest?.map(field),
            fields: Object.fromEntries(
              Object.entries(fields).map((
                [name, value],
              ) => [
                field(name),
                value && typeof value === "object" && "row" in value &&
                  typeof value.row === "string"
                  ? { row: relation(value.row) }
                  : value,
              ]),
            ),
          };
        },
      ),
    };
  }
  return { plans, bootstrap };
}

/** Adds the other signed writers to a newly created benchmark space. */
export async function grantWriters(
  url: string,
  identity: string,
  key: SigningKey,
  writers: (SigningKey | "everyone")[],
  space: string,
  instance: string,
) {
  const socket = await sessionSocket(url, identity);
  try {
    await authenticateSocket(socket, { identity, key });
    const verbId = spaceVerbs.grant;
    for (const [i, writer] of writers.entries()) {
      const args = spaceArguments(
        new Map<number, ResultValue>([[1, {
          kind: "bytes",
          value: writer === "everyone"
            ? new Uint8Array()
            : parseDid(writer.did)!,
        }], [2, { kind: "enum", value: 2 }]]),
      );
      const receipt = receive(socket);
      socket.send(
        await signSocketInvocation(socket, {
          kind: "event",
          space,
          instance,
          handler: verbId,
          clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
          createdAtMs: Date.now(),
          arguments: args,
          sessionValues: new Uint8Array(),
          dependencies: [],
        }, "terminal"),
      );
      const reply = decodeServerMessage(await receipt);
      if (reply.kind !== "frame" || reply.outcomes[0]?.kind !== "committed") {
        throw new Error("Grant failed for writer " + i);
      }
    }
  } finally {
    socket.close();
  }
}

/** Signals only the spawned process, which can exit during a failed visit. */
function stop(child: Deno.ChildProcess) {
  try {
    child.kill("SIGTERM");
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
}

/** Keeps each parked directory immutable while a measured server owns its copy. */
export async function install(
  base: string,
  server: string,
  port: number,
  build: Awaited<ReturnType<typeof tools>>,
  app: Awaited<ReturnType<typeof compile>>,
  rows: SeedRow[],
  count: number,
  home?: Awaited<ReturnType<typeof compile>>,
  profile?: Awaited<ReturnType<typeof compile>>,
  piece?: Awaited<ReturnType<typeof compile>>,
) {
  if (piece && !home) throw new Error("Saving a piece requires Home.");
  const source = join(base, "parked"), data = join(base, "sample");
  const bound = await bindPlans(build.fixture, app);
  const boundHome = home && await bindPlans(build.fixture, home);
  await Deno.mkdir(source, { recursive: true });
  const seed = join(base, "deployment.seed");
  const random = () => crypto.getRandomValues(new Uint8Array(32));
  await Deno.writeFile(seed, random(), { mode: 0o600 });
  const identity = new SigningKey(await Deno.readFile(seed)).did;
  const secrets = Array.from({ length: count }, random);
  const keyFile = join(base, "viewer.key");
  await Deno.writeFile(keyFile, secrets[0], { mode: 0o600 });
  const keys = secrets.map((bytes) => new SigningKey(bytes));
  const viewers = keys.map((k) => k.did);
  const signers = { identity, keys };
  // The web shell makes a personal space for the viewer who signs in.
  const creators: Record<string, number> = { [viewers[0]]: 2 };
  if (home) {
    const extra = profile ? 2 : 1;
    for (const did of viewers) creators[did] = (creators[did] ?? 0) + extra;
  }
  if (piece) creators[viewers[0]]++;
  const creation = join(source, "creation.json");
  await Deno.writeTextFile(creation, JSON.stringify({ creators }));
  const listen = "127.0.0.1:" + port;

  const servers: ServerMemory[] = [];

  /** Owns the native PID from startup through the last live observation. */
  async function host(
    dir: string,
    phase: string,
    visit: (url: string) => Promise<void>,
    measureSize = false,
    assets = build.assets,
    env: Record<string, string> = {},
  ) {
    const config = join(base, "server.json");
    await Deno.writeTextFile(
      config,
      JSON.stringify({ listen, static_dir: assets, data_dir: dir }),
    );
    const child = new Deno.Command(server, {
      cwd: root,
      args: ["--compile-mode", "in-process", config],
      env: { ...env, CF_SIGNING_SEED_FILE: seed },
      stdout: "null",
      stderr: "piped",
    }).spawn();
    const ready = Promise.withResolvers<string>();
    let log = "";
    const drain = child.stderr.pipeThrough(new TextDecoderStream()).pipeTo(
      new WritableStream({
        write(chunk) {
          log = (log + chunk).slice(-8192);
          const match =
            /^Compiled-row server listening on (127\.0\.0\.1:\d+)\n/m.exec(log);
          if (match) ready.resolve(match[1]);
        },
        close() {
          ready.reject(new Error("Server exited before listening\n" + log));
        },
        abort: ready.reject,
      }),
    );
    try {
      const address = await ready.promise;
      if (port && address !== listen) {
        throw new Error("Unexpected server address");
      }
      const startRssBytes = await rssBytes(child.pid);
      await visit("http://" + address);
      const endRssBytes = await rssBytes(child.pid);
      servers.push({ phase, startRssBytes, endRssBytes });
      // SQLite can checkpoint and remove sidecars at shutdown.
      if (measureSize) return await directorySizes(dir);
    } catch (error) {
      console.error(log);
      throw error;
    } finally {
      stop(child);
      await Promise.all([child.status, drain]);
    }
  }

  const saveCompiled = async (
    driver: RowDriver,
    compiled: Awaited<ReturnType<typeof compile>>,
    condition: SaveCondition = { kind: "first" },
  ) => {
    const modules: Record<string, string> = JSON.parse(
      await run(build.fixture, ["--modules"], undefined, [
        compiled.sourceRoot,
        compiled.entry,
      ]),
    );
    const encoder = new TextEncoder();
    const { result } = await driver.save(
      {
        entry: compiled.entry,
        modules: new Map(
          Object.entries(modules).map((
            [name, body],
          ) => [name, encoder.encode(body)]),
        ),
        lock: await Deno.readFile(join(compiled.dir, "root.lock")),
      },
      "check",
      compiled.hash,
      { condition, clientEventId: random().toHex() },
    );
    if (result.kind !== "accepted" || result.outcome.kind !== "committed") {
      throw new Error("Failed to save pattern " + Deno.inspect(result));
    }
  };

  let space = "";
  const homes: string[] = [];
  const profileSpaces: { space: string; instance: string; did: string }[] = [];
  await host(source, "create", async (url) => {
    const created = await createSpace(
      url,
      identity,
      keys[0],
      app.lock.lineage,
      viewers[1],
    );
    space = created.space;
    if (count > 2) {
      await grantWriters(
        url,
        identity,
        keys[0],
        keys.slice(2),
        space,
        created.instance,
      );
    }
    if (home) {
      for (const key of keys) {
        homes.push(
          (await createSpace(
            url,
            identity,
            key,
            home.lock.lineage,
            undefined,
            key,
          )).space,
        );
        if (profile) {
          const signer = new SigningKey();
          const p = await createSpace(
            url,
            identity,
            key,
            profile.lock.lineage,
            undefined,
            signer,
          );
          profileSpaces.push({ ...p, did: signer.did });
          const driver = await RowDriver.connectDirectory(
            url,
            key,
            identity,
            p.space,
          );
          try {
            const args = spaceArguments(
              new Map<number, ResultValue>([
                [1, { kind: "bytes", value: new Uint8Array() }],
                [2, { kind: "enum", value: 1 }],
              ]),
            );
            const granted = await driver.invokeReviewed(
              {
                space: p.space,
                handler: spaceVerbs.grant,
                arguments: args,
                createdAtMs: Date.now(),
                dispose() {},
              },
              random().toHex(),
            );
            if (granted.kind !== "committed") {
              throw new Error("Failed to grant everyone read on profile");
            }
            await saveCompiled(driver, profile);
            await instantiate(driver, profile.lock.lineage, true, []);
          } finally {
            await driver.close();
          }
        }
      }
    }
  });
  const db = spaceDatabase(source, space);
  const load = (bootstrap: object | null) =>
    run(build.fixture, [], undefined, [
      db,
      bound.plans,
      [],
      viewers,
      bootstrap,
      false,
      null,
    ]);
  if (boundHome) {
    for (const [user, id] of homes.entries()) {
      const viewer = viewers[user];
      const path = spaceDatabase(source, id);
      const args = [path, boundHome.plans, [], [viewer]];
      await run(build.fixture, ["--import"], undefined, [
        ...args,
        null,
        false,
        null,
      ]);
      const seed = boundHome.bootstrap([{
        relation: "/PerSpace",
        subject: 0,
        fields: { owner: { context: "principal" } },
      }], viewer);
      await run(build.fixture, [], undefined, [...args, seed, false, null]);
    }
    if (profile) {
      await host(source, "profiles", async (url) => {
        for (const [user, id] of homes.entries()) {
          const p = profileSpaces[user];
          {
            const { socket, sub } = await openSession(
              url + "/spaces/" + p.space,
              user,
              { hash: profile.hash },
              signers,
            );
            try {
              const frame = await signSocketInvocation(socket, {
                kind: "event",
                instance: sub.instance!,
                space: p.space,
                planHash: profile.hash,
                handler: profile.lock.handlers.active["entry#rename"],
                arguments: spaceArguments(
                  new Map([[0, {
                    kind: "text",
                    value: "Member " + (user + 1),
                  }]]),
                ),
                clientEventId: random().toHex(),
                createdAtMs: Date.now(),
                sessionValues: new Uint8Array(),
                dependencies: [],
              });
              const result = receive(socket);
              socket.send(frame);
              const reply = decodeServerMessage(await result);
              if (
                reply.kind !== "frame" ||
                reply.outcomes[0]?.kind !== "committed"
              ) {
                throw new Error(
                  "Failed to name profile " + Deno.inspect(reply),
                );
              }
            } finally {
              socket.close();
            }
          }
          const driver = await RowDriver.connectDirectory(
            url,
            keys[user],
            identity,
            id,
          );
          try {
            const address = `cf://${new URL(url).host}/${p.did}/~root`;
            const resolved = await driver.resolve(address);
            if (
              resolved.kind !== "found" ||
              resolved.target.kind !== "instance"
            ) {
              throw new Error("Failed to resolve profile " + address);
            }
            const homeAddress = `cf://${new URL(url).host}/${
              keys[user].did
            }/~root`;
            const homeRoot = await driver.resolve(homeAddress);
            if (
              homeRoot.kind !== "found" ||
              homeRoot.target.kind !== "instance"
            ) {
              throw new Error("Missing Home root instance");
            }
            const api = await driver.describe(homeRoot.entity);
            const verb = api.exports.find((e) =>
              e.name === "addProfile" && e.kind === "verb"
            );
            const targetField = verb?.kind === "verb" &&
                verb.event.kind === "record"
              ? verb.event.fields.find((f) =>
                f.name === "target" || f.type.kind === "instance"
              )
              : undefined;
            if (verb?.kind !== "verb" || !targetField) {
              throw new Error(
                "Missing Home addProfile verb: " + Deno.inspect(api.exports),
              );
            }
            const w = new FrameWriter("payload");
            w.u32(2);
            w.u32(0);
            w.u8(4);
            w.text(address);
            w.u32(targetField.id);
            w.u8(29);
            w.bytes(Uint8Array.fromHex(resolved.space));
            w.bytes(Uint8Array.fromHex(resolved.entity));
            const outcome = await driver.invoke(
              driver.event(
                verb.id,
                w.finish(),
                random().toHex(),
                { instance: homeRoot.entity, planHash: api.planHash },
              ),
            );
            if (outcome.kind !== "committed") {
              throw new Error(
                "Failed to register profile " + Deno.inspect(outcome),
              );
            }
          } finally {
            await driver.close();
          }
        }
      });
    }
  }
  if (piece) {
    // Only the first viewer saves this piece. Both can act in its own space.
    await host(source, "piece", async (url) => {
      const signer = new SigningKey();
      const provider = await createSpace(
        url,
        identity,
        keys[0],
        piece.lock.lineage,
        viewers[1],
        signer,
      );
      const target = await RowDriver.connectDirectory(
        url,
        keys[0],
        identity,
        provider.space,
      );
      try {
        await saveCompiled(target, piece);
        await instantiate(target, piece.lock.lineage, true, []);
      } finally {
        await target.close();
      }
      const directory = await RowDriver.connectDirectory(
        url,
        keys[0],
        identity,
        homes[0],
      );
      try {
        const resolved = await directory.resolve(
          `cf://${new URL(url).host}/${signer.did}/~root`,
        );
        if (resolved.kind !== "found" || resolved.target.kind !== "instance") {
          throw new Error("Missing piece");
        }
        const root = await directory.resolve(
          `cf://${new URL(url).host}/${keys[0].did}/~root`,
        );
        if (root.kind !== "found") throw new Error("Missing Home");
        const api = await directory.describe(root.entity);
        const save = api.exports.find((e) => e.name === "savePiece");
        if (save?.kind !== "verb" || save.event.kind !== "record") {
          throw new Error("Missing savePiece");
        }
        const args = new FrameWriter("payload");
        args.u32(1);
        args.u32(save.event.fields[0].id);
        args.u8(29);
        args.bytes(Uint8Array.fromHex(resolved.space));
        args.bytes(Uint8Array.fromHex(resolved.entity));
        const outcome = await directory.call(save.id, args.finish(), {
          instance: root.entity,
          planHash: api.planHash,
        });
        if (outcome.kind !== "committed") {
          throw new Error("Failed to save piece " + Deno.inspect(outcome));
        }
      } finally {
        await directory.close();
      }
    });
  }
  const inputs = home ? [] : JSON.parse(await load(null));
  if (inputs !== null) {
    await host(source, "instantiate", async (url) => {
      const driver = await RowDriver.connectDirectory(
        url,
        keys[0],
        identity,
        space,
      );
      try {
        if (home) {
          // Directory-backed rooms resolve the viewer's Home and their
          // member collection through the saved source and lock.
          await saveCompiled(driver, app);
        }
        await instantiate(driver, app.lock.lineage, true, inputs);
      } finally {
        await driver.close();
      }
    });
  }
  // A large offline import needs larger SQLite pages to fit in a single
  // fixture transaction. Restore the original page size before any host visit.
  async function resize(size: number) {
    const result = await run("sqlite3", [
      "-batch",
      "-init",
      "/dev/null",
      db,
      "PRAGMA page_size; PRAGMA journal_mode=DELETE; PRAGMA page_size=" + size +
      "; VACUUM; PRAGMA journal_mode=WAL; PRAGMA page_size;",
    ]);
    const [before, mode, restored, after] = result.trim().split(/\s+/);
    if (
      !Number(before) || mode !== "delete" || restored !== "wal" ||
      Number(after) !== size
    ) {
      throw new Error("Unexpected fixture storage settings " + result);
    }
    return Number(before);
  }
  const original = rows.length > 1000 ? await resize(65536) : undefined;
  const bootstrap = bound.bootstrap(rows, viewers[0]);
  const submit = app.lock.handlers.active["fabrichat/rows.tsx#submit"];
  let chat;
  if (home && submit !== undefined) {
    const session = app.relation("/PerSession");
    const metadata: {
      send: { template: string; action: string; verb: number };
      rows: string[];
      holes: number[];
      title: { view: number; column: number };
    } = JSON.parse(
      await run(build.fixture, ["--chat"], undefined, [
        db,
        bound.plans[0],
        session,
        submit,
        viewers,
        bootstrap.rows,
      ]),
    );
    const fields = app.lock.fields[session].active;
    chat = {
      ...metadata,
      session,
      draft: fields.draft,
      editing: fields.editing,
    };
    await Deno.writeTextFile(
      creation,
      JSON.stringify({ creators }),
    );
  } else if (!home) {
    await load(bootstrap);
  }
  if (original) await resize(original);
  return {
    chat,
    space,
    signers,
    handlers: app.lock.handlers.active,
    credentials: (viewer: number) =>
      JSON.stringify({ seed: secrets[viewer].toHex(), identity, space }),
    /** The file with which the first viewer signs in to the web shell. */
    keyFile,
    servers,
    /** Saves a verified successor over the installed room without reseeding its rows. */
    async upgrade(next: Awaited<ReturnType<typeof compile>>, revision: bigint) {
      await host(source, "upgrade", async (url) => {
        const driver = await RowDriver.connectDirectory(
          url,
          keys[0],
          identity,
          space,
        );
        try {
          await saveCompiled(driver, next, {
            kind: "expectedRevision",
            revision,
          });
        } finally {
          await driver.close();
        }
      });
    },
    async seed(visit: (url: string) => Promise<void>) {
      await host(source, "seed", visit);
      return await directorySizes(source);
    },
    /**
     * Runs a visit on a copy. `assets` replaces the demo client's files, and
     * `env` adds variables to the server's environment.
     */
    async serve(
      layer: string,
      last: boolean,
      visit: (url: string) => Promise<void>,
      assets?: string,
      env?: Record<string, string>,
    ) {
      try {
        await run("cp", [
          Deno.build.os === "darwin" ? "-cR" : "-R",
          source,
          data,
        ]);
        return await host(data, layer, visit, last, assets, env);
      } finally {
        await Deno.remove(data, { recursive: true });
      }
    },
  };
}
