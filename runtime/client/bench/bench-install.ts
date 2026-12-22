/** Installs native CLI plans in disposable signed directories for repeatable restarts. */

import { dirname, join, resolve } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import {
  decodeExecutablePlanForTestingOnly as decodeExecutablePlan,
  type ExecutablePlan,
  parsePlanLockForTestingOnly as parsePlanLock,
} from "@commonfabric/pattern-language/for-testing-only";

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

/** Follows only executable dependencies reachable from the selected root. */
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
  const lock = parsePlanLock(
    await Deno.readTextFile(join(dir, "instance.lock")),
  );
  const read = async (file: string) =>
    decodeExecutablePlan(await Deno.readFile(join(dir, file)));
  // A standalone executable needs only its lock for binding singleton fields.
  const plan = manifest.links.length ? await read("root.plan") : undefined;
  const plans = [join(dir, "root.plan")];
  const reachable = new Set<string>();
  function dependencies(p: Awaited<ReturnType<typeof read>>) {
    for (const { target } of p.subPlans.values()) {
      if (target.variant === "Plan") reachable.add(target.hash.toHex());
    }
  }
  if (plan) dependencies(plan);
  for (const link of manifest.links.toReversed()) {
    if (!reachable.has(link.planHash)) continue;
    dependencies(await read(link.plan));
    plans.splice(1, 0, join(dir, link.plan));
  }
  const inputs: number[][] = [];
  const members: Record<number, unknown> = {};
  if (plan) {
    for (const [id, def] of plan.inputs) {
      const type = plan.types[def.ty];
      if (type.variant === "Reference" && type.kind.variant === "Members") {
        const order = plan.interface.requires.get(type.kind.interface)?.outputs
          .keys().next().value;
        if (order === undefined) throw new Error("Missing member ordering");
        members[id] = {
          order,
          collection: Array.from(
            sha256(new TextEncoder().encode(lock.lineage + "/" + id)),
          ),
        };
      }
    }
  }
  for (const [name, relation] of Object.entries(lock.relations.active)) {
    if (!name.startsWith(root + "/")) continue;
    for (const [key, field] of Object.entries(lock.fields[relation].active)) {
      if (lock.exports.active["input:" + root + "." + key] in members) continue;
      for (const prefix of ["state", "input"]) {
        const id = lock.exports.active[prefix + ":" + root + "." + key];
        if (id !== undefined && (!plan || plan.inputs.has(id))) {
          inputs.push([id, relation, field]);
        }
      }
    }
  }
  const relation = (name: string) => {
    const id =
      lock.relations.active[root + (name.startsWith("/") ? "" : ".") + name];
    if (id === undefined) throw new Error("Unknown relation " + name);
    return id;
  };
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
  return {
    dir,
    sourceRoot: sourceRoot ?? dirname(entry),
    entry: manifest.entry,
    plans,
    lock,
    bootstrap,
    relation,
    hash: manifest.root.planHash,
  };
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

/** Finds the main composer's title in the template that owns the send.
 * Hole numbers are local to each conditional arm of the same view. */
function composerTitle(
  plan: ExecutablePlan,
  handler: number,
  action: string,
  hole: number,
) {
  for (const template of plan.templates.values()) {
    const nodes = [template.root];
    while (nodes.length) {
      const node = nodes.pop()!;
      if ("children" in node) {
        for (const child of node.children) nodes.push(child);
      }
      if (!("events" in node)) continue;
      for (const event of node.events.values()) {
        const { target } = event;
        if (
          target.variant !== "Reviewed" || target.handler !== handler ||
          String(target.node) !== action || !target.discloses.has(hole)
        ) continue;
        // The composer sets both erase and inThread to false.
        if (
          event.arguments.size !== 2 ||
          ![...event.arguments.values()].every((arg) => {
            if (arg.variant !== "Constant") return false;
            const c = plan.constants[arg.value];
            return c.variant === "Value" && c.value.variant === "Bool" &&
              !c.value.value;
          })
        ) continue;
        const column = template.holes.get(hole)?.field;
        if (column !== undefined) return { view: template.view, column };
      }
    }
  }
  throw new Error("Missing composer title binding");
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
) {
  const source = join(base, "parked"), data = join(base, "sample");
  await Deno.mkdir(source, { recursive: true });
  const seed = join(base, "deployment.seed");
  const random = () => crypto.getRandomValues(new Uint8Array(32));
  await Deno.writeFile(seed, random(), { mode: 0o600 });
  const identity = new SigningKey(await Deno.readFile(seed)).did;
  const secrets = Array.from({ length: count }, random);
  const keys = secrets.map((bytes) => new SigningKey(bytes));
  const viewers = keys.map((k) => k.did);
  const signers = { identity, keys };
  const creators: Record<string, number> = { [viewers[0]]: 1 };
  if (home) {
    const extra = profile ? 2 : 1;
    for (const did of viewers) creators[did] = (creators[did] ?? 0) + extra;
  }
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
  ) {
    const config = join(base, "server.json");
    await Deno.writeTextFile(
      config,
      JSON.stringify({ listen, static_dir: build.assets, data_dir: dir }),
    );
    const child = new Deno.Command(server, {
      cwd: root,
      args: ["--compile-mode", "in-process", config],
      env: { CF_SIGNING_SEED_FILE: seed },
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
      app.plans,
      [],
      viewers,
      bootstrap,
      false,
    ]);
  if (home) {
    for (const [user, id] of homes.entries()) {
      const viewer = viewers[user];
      const path = spaceDatabase(source, id);
      const args = [path, home.plans, [], [viewer]];
      await run(build.fixture, ["--import"], undefined, [...args, null, false]);
      const seed = home.bootstrap([{
        relation: "/PerSpace",
        subject: 0,
        fields: { owner: { context: "principal" } },
      }], viewer);
      await run(build.fixture, [], undefined, [...args, seed, false]);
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
  const bootstrap = app.bootstrap(rows, viewers[0]);
  const submit = app.lock.handlers.active["fabrichat/rows.tsx#submit"];
  let chat;
  if (home && submit !== undefined) {
    const session = app.relation("/PerSession");
    const metadata: {
      send: { template: string; action: string; verb: number };
      actions: object[];
      rows: string[];
      holes: number[];
    } = JSON.parse(
      await run(build.fixture, ["--chat"], undefined, [
        db,
        app.plans[0],
        session,
        submit,
        viewers,
        bootstrap.rows,
      ]),
    );
    if (metadata.holes.length !== 1) {
      throw new Error("Expected the room title disclosure");
    }
    const fields = app.lock.fields[session].active;
    const plan = decodeExecutablePlan(await Deno.readFile(app.plans[0]));
    chat = {
      ...metadata,
      title: composerTitle(
        plan,
        submit,
        metadata.send.action,
        metadata.holes[0],
      ),
      session,
      draft: fields.draft,
      editing: fields.editing,
    };
    await Deno.writeTextFile(
      creation,
      JSON.stringify({ creators, reviewed_actions: metadata.actions }),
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
    async serve(
      layer: string,
      last: boolean,
      visit: (url: string) => Promise<void>,
    ) {
      try {
        await run("cp", [
          Deno.build.os === "darwin" ? "-cR" : "-R",
          source,
          data,
        ]);
        return await host(data, layer, visit, last);
      } finally {
        await Deno.remove(data, { recursive: true });
      }
    },
  };
}
