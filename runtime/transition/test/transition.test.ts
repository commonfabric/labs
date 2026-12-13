/**
 * Compiles the ordinary Topics board handlers and drives a native server.
 * The test entry exports their rows as viewer-readable projections.
 */

import { expect } from "@std/expect";
import { dirname, fromFileUrl, join } from "@std/path";
// deno-lint-ignore no-import-prefix no-external-import -- Same SQLite pin as state-inspector.
import { Database } from "jsr:@db/sqlite@0.13.0";

import { sha256 } from "@commonfabric/content-hash";
import { type FabricValue, taggedHashStringOf } from "@commonfabric/data-model";
import { jsonFromFabricValue } from "@commonfabric/data-model/codecs";
import { Identity, issueDelegation } from "@commonfabric/identity";
import { decodeExecutablePlan } from "@commonfabric/pattern-compiler";
import { FrameWriter } from "@commonfabric/row-client/protocol";
import {
  afterAll,
  beforeAll,
  describe,
  it,
} from "@commonfabric/test-support/test";

import vectors from "../../core/identity/tests/vectors/hybrid-identity.json" with {
  type: "json",
};
import { RowDriver } from "../../row-client/src/driver/mod.ts";
import {
  decodeDelegation,
  SigningKey,
  verifyControl,
} from "../../row-client/src/identity/mod.ts";
import { runCli } from "../cli.ts";
import { connect, destination, readDelivery, readView } from "../src/target.ts";
import {
  carryMaps,
  type Declaration,
  type Options,
  runTransition,
  TransitionFailure,
  transitionIdentities,
  verifyTransition,
} from "../mod.ts";

const app =
  `import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";
import { type Board, file, comment, update } from "./board.ts";
export const Topics = pattern((state: PatternState<Board>) => ({
  topics: state.topics.map(t=>({title:t.title,body:t.body,author:t.filed.agent,issuer:t.filed.by,number:t.number})),
  comments: state.comments.map(c=>({topic:c.topic,text:c.text,author:c.posted.agent,issuer:c.posted.by})),
  file: file(state),
  comment: comment(state),
  update: update(state),
  [UI]: <div>{state.topicCount}</div>
}));`;
const binding = {
  ...vectors.bindingStatements[0],
  publicKey: vectors.seeds[0].publicKey,
};
const owner = new SigningKey(Uint8Array.fromHex(vectors.seeds[0].seed));
const space = "01".repeat(32);
const title = "cf://example.org/row/looks-like-a-reference";
const topic = { title, body: "After patch", createdBy: { name: "Pat" } };
const legacy = vectors.seeds[0].ed25519Did;
const root = fromFileUrl(new URL("../../../", import.meta.url));

/** Builds both binaries outside the checkout with the workspace lock frozen. */
async function buildServer(dir: string) {
  const target = Deno.env.get("CARGO_TARGET_DIR") ?? join(dir, "target");
  const cwd = join(root, "runtime/core");
  const result = await new Deno.Command("cargo", {
    cwd,
    args: [
      "build",
      "--locked",
      "--target-dir",
      target,
      "-p",
      "commonfabric-core-server",
      "-p",
      "commonfabric-core-compiler",
    ],
  }).output();
  if (!result.success) throw new Error(new TextDecoder().decode(result.stderr));
  Deno.copyFileSync(
    join(root, "base/pattern-language/fidelity/topics/board.ts"),
    join(dir, "board.ts"),
  );
  Deno.writeTextFileSync(join(dir, "main.tsx"), app);
  const compiled = await new Deno.Command(
    join(target, "debug/commonfabric-compiler"),
    {
      cwd: dir,
      args: [
        "--compile",
        "main.tsx",
        "--out-dir",
        "app",
        "--init-lock",
        "app.lock",
      ],
    },
  ).output();
  if (!compiled.success) {
    throw new Error(new TextDecoder().decode(compiled.stderr));
  }
  const lock = JSON.parse(Deno.readTextFileSync(join(dir, "app.lock")));
  const inputs: number[][] = [];
  for (const scope of ["PerSpace", "PerUser", "PerSession"]) {
    const relation = lock.relations.active["entry#Topics/" + scope];
    const fields: Record<string, number> = lock.fields[relation].active;
    for (const [name, field] of Object.entries(fields)) {
      for (const prefix of ["state", "input"]) {
        const id = lock.exports.active[prefix + ":entry#Topics." + name];
        if (id !== undefined) inputs.push([id, relation, field]);
      }
    }
  }
  return {
    binary: join(target, "debug/commonfabric-row-server"),
    plan: join(dir, "app/root.plan"),
    inputs,
  };
}

/** Creates a memory v2 copy, including a patch over an older value. */
function fixture(dir: string) {
  const file = join(dir, "board.sqlite");
  const db = new Database(file);
  const catalog: Declaration[] = [];
  try {
    db.exec(`PRAGMA journal_mode=WAL;
      CREATE TABLE revision (branch TEXT, id TEXT, scope_key TEXT, seq INTEGER, op_index INTEGER, op TEXT, data TEXT, commit_seq INTEGER, PRIMARY KEY(branch,id,scope_key,seq,op_index))`);
    const put = db.prepare("INSERT INTO revision VALUES ('',?,?,?,0,?,?,?)");
    let seq = 0;
    const write = (
      id: string,
      value: FabricValue,
      scope = "space",
      op = "set",
    ) => put.run(id, scope, ++seq, op, jsonFromFabricValue(value), seq);
    write("of:" + legacy, {
      value: {
        [binding.legacy]: "OWNER",
        [vectors.seeds[1].ed25519Did]: "READ",
      },
    });
    const add = (
      id: string,
      kind: string,
      value: FabricValue,
      options: {
        scope?: string;
        label?: string;
        state?: Declaration["state"];
        schema?: string;
      } = {},
    ) => {
      const pattern = "pattern-" + kind;
      const schema = {
        type: "object",
        title: options.schema ?? options.state ?? kind,
        properties: { title: { type: "string" } },
      };
      const schemaHash = taggedHashStringOf(schema);
      if (
        !options.schema &&
        !catalog.some((c) =>
          c.pattern === pattern && c.schemaHash === schemaHash
        )
      ) catalog.push({ pattern, kind, schemaHash, state: options.state });
      const label = options.label === "unknown"
        ? { confidentiality: ["private"] }
        : { confidentiality: [] };
      const cfc = {
        version: 2,
        schemaHash: options.label === "mismatched" ? "unrelated" : schemaHash,
        labelMap: { version: 1, entries: [{ path: [], label }] },
      };
      write(id, {
        patternIdentity: { identity: pattern },
        schema,
        value,
        ...(options.label === "missing" ? {} : { cfc }),
      }, options.scope);
    };
    add("z-board", "topics", { ...topic, body: "Before" });
    write(
      "z-board",
      [{ op: "replace", path: "/value/body", value: topic.body }],
      "space",
      "patch",
    );
    add("a-post", "comments", {
      author: { name: "Lee" },
      body: "A reply",
      topic: "z-board",
    });
    add("orphan", "comments", {
      author: { name: "Lee" },
      body: "Unknown",
      topic: "unknown",
    });
    add("top/1", "other", topic);
    add("nolabel", "topics", topic, { label: "missing" });
    add("secret", "topics", topic, { label: "unknown" });
    add("mismatched", "topics", topic, { label: "mismatched" });
    add("lookalike", "topics", {
      ...topic,
      body: { "/": { "link@1": { id: "z-board", path: [] } } },
    });
    add("wrong", "topics", topic, { schema: "unrecognized" });
    for (const state of ["view", "pending", "effect", "derived"] as const) {
      add(state, "topics", topic, { state });
    }
    add("session", "topics", topic, {
      scope: "session:" + encodeURIComponent(binding.legacy) + ":abc",
    });
    add("integer", "topics", { ...topic, title: 9223372036854775807n });
    add("text", "topics", { ...topic, title: "9223372036854775807" });
    add("reject", "topics", { ...topic, title: " " });
    put.finalize();
  } finally {
    db.close();
  }
  return { file, catalog };
}

/** A failed startup may have already terminated the child. */
function stop(child: Deno.ChildProcess) {
  try {
    child.kill("SIGTERM");
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
}

/** Starts a fresh native store and an unrelated signed client on each run. */
async function setup(
  build: Awaited<ReturnType<typeof buildServer>>,
  run: (options: Options, driver: RowDriver, file: string) => Promise<void>,
  direct?: (driver: RowDriver) => Promise<void>,
) {
  const dir = Deno.makeTempDirSync();
  try {
    const source = join(dir, "copies");
    Deno.mkdirSync(source);
    const { file, catalog } = fixture(source);
    const original = sha256(Deno.readFileSync(file)).toHex();
    const writerSeed = crypto.getRandomValues(new Uint8Array(32));
    const key = new SigningKey(writerSeed);
    Deno.writeFileSync(join(dir, "writer"), writerSeed, { mode: 0o600 });
    Deno.writeTextFileSync(join(dir, "owner"), vectors.seeds[0].seed, {
      mode: 0o600,
    });
    const person = vectors.seeds[1];
    const member = new SigningKey(Uint8Array.fromHex(person.seed));
    const signer = await Identity.fromRaw(
      Uint8Array.fromHex(person.ed25519Seed),
    );
    const signed = await signer.sign(
      new TextEncoder().encode(
        "commonfabric/identity/binding\n" + person.ed25519Did + "\n" +
          member.did,
      ),
    );
    if (signed.error) throw signed.error;
    const second = {
      legacy: person.ed25519Did,
      publicKey: person.publicKey,
      mldsa65Did: member.did,
      signature: signed.ok.toHex(),
    };
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const server = new SigningKey(seed).did;
    const privateFile = join(dir, "seed");
    Deno.writeFileSync(privateFile, seed, { mode: 0o600 });
    const config = join(dir, "server.json");
    const assets = join(dir, "public");
    Deno.mkdirSync(assets);
    const serve = async (database: string, exercise: typeof run) => {
      Deno.writeTextFileSync(
        config,
        JSON.stringify({
          listen: "127.0.0.1:0",
          server,
          principals: [key.did, owner.did, member.did],
          pattern_owners: { [space]: key.did },
          static_dir: assets,
          database,
          space,
          plans: [build.plan],
          bootstrap: { inputs: build.inputs },
        }),
      );
      const child = new Deno.Command(build.binary, {
        args: ["--compile-mode", "in-process", config],
        env: { CF_ROW_SIGNING_SEED_FILE: privateFile },
        stderr: "piped",
      }).spawn();
      const ready = Promise.withResolvers<string>();
      let log = "";
      const output = child.stderr.pipeThrough(new TextDecoderStream()).pipeTo(
        new WritableStream({
          write(text) {
            log += text;
            const address = log.match(
              /Compiled-row server listening on (127\.0\.0\.1:\d+)/,
            );
            if (address) ready.resolve("http://" + address[1]);
          },
          close() {
            ready.reject(new Error(log));
          },
        }),
      );
      try {
        const url = await ready.promise;
        const driver = await RowDriver.connect(url, key, server);
        try {
          const installation = {
            plan: build.plan,
            instance: driver.root.instanceId,
          };
          await exercise(
            {
              url,
              source,
              key,
              server,
              bindings: [binding, second],
              carry: ["topics", "comments"],
              createdAtMs: Date.now(),
              rehearsal: true,
              spaces: {
                "board.sqlite": {
                  legacy,
                  space,
                  catalog,
                  installations: {
                    topics: installation,
                    comments: installation,
                  },
                },
              },
              viewers: [owner, member, new SigningKey()],
            },
            driver,
            file,
          );
        } finally {
          await driver.close();
        }
      } finally {
        stop(child);
        await Promise.all([child.status, output]);
        expect(sha256(Deno.readFileSync(file)).toHex()).toBe(original);
        expect(Array.from(Deno.readDirSync(source), (e) => e.name)).toEqual([
          "board.sqlite",
        ]);
      }
    };
    const target = join(dir, "new.sqlite");
    if (direct) {
      // Start from the same closed, empty target so the mint and sequence
      // are identical even though the clients submit independent events.
      await serve(target, async () => {});
      const baseline = join(dir, "baseline.sqlite");
      for (const suffix of ["", ".ingress"]) {
        Deno.copyFileSync(target + suffix, baseline + suffix);
      }
      await serve(baseline, (_options, driver) => direct(driver));
    }
    await serve(target, run);
  } finally {
    Deno.removeSync(dir, { recursive: true });
  }
}

/** Constructs the ordinary one-row filing independently of the carry map. */
function filing(subject = title) {
  const w = new FrameWriter("payload");
  w.u32(1);
  w.u32(0);
  w.u8(8);
  w.u32(1);
  w.u8(9);
  w.u32(4);
  w.u32(0);
  w.u8(4);
  w.text("Pat");
  w.u32(1);
  w.u8(4);
  w.text(topic.body);
  w.u32(2);
  w.u8(8);
  w.u32(0);
  w.u32(3);
  w.u8(4);
  w.text(subject);
  return w.finish();
}

/** Sends the direct client's comment with its own minted topic reference. */
function reply(relation: number, id: string) {
  const w = new FrameWriter("payload");
  w.u32(1);
  w.u32(0);
  w.u8(8);
  w.u32(1);
  w.u8(9);
  w.u32(5);
  w.u32(0);
  w.u8(4);
  w.text("Lee");
  w.u32(1);
  w.u8(8);
  w.u32(0);
  w.u32(2);
  w.u8(1);
  w.bool(false);
  w.u32(3);
  w.u8(4);
  w.text("A reply");
  w.u32(4);
  w.u8(10);
  w.u32(relation);
  w.bytes(Uint8Array.fromHex(id));
  return w.finish();
}

describe("transition", () => {
  let dir: string;
  let built: Awaited<ReturnType<typeof buildServer>>;
  beforeAll(async () => {
    dir = Deno.makeTempDirSync();
    built = await buildServer(dir);
  });
  afterAll(() => Deno.removeSync(dir, { recursive: true }));

  it("T-LIFE-5 carries current public values and remaps only declared references", async () => {
    const plan = decodeExecutablePlan(Deno.readFileSync(built.plan));
    const view =
      [...plan.interface.outputs].find(([, v]) =>
        v.name.current === "topics"
      )![0];
    const file = [...plan.interface.verbs.values()].find((v) =>
      v.name.current === "file"
    )!;
    const comments =
      [...plan.interface.outputs].find(([, v]) =>
        v.name.current === "comments"
      )![0];
    const comment = [...plan.interface.verbs.values()].find((v) =>
      v.name.current === "comment"
    )!;
    let ordinary: Uint8Array | undefined;
    let replies: Uint8Array | undefined;
    await setup(built, async (options, driver) => {
      const report = await runTransition(options);
      expect(report.counts.topics).toEqual({
        carried: 2,
        skipped: 11,
        refused: 1,
        unmappedLabels: 3,
        incompatible: 2,
        reasons: {
          history: 1,
          "missing-label": 1,
          "unmapped-label": 2,
          session: 1,
          incompatible: 2,
          derived: 1,
          pending: 1,
          effect: 1,
          view: 1,
          handler: 1,
        },
      });
      expect(report.counts.other.reasons).toEqual({ "not-listed": 1 });
      expect(report.counts.comments.reasons).toEqual({
        "missing-reference": 1,
      });
      expect(report.items.find((i) => i.id === "wrong")?.reason).toBe(
        "unclassified",
      );
      expect(report.items.find((i) => i.id === "integer")?.fingerprint).not
        .toBe(report.items.find((i) => i.id === "text")?.fingerprint);
      expect(report.viewers[0]).toEqual({
        viewer: owner.did,
        matches: 12,
        differences: [],
      });
      const first = await driver.subscribe(1, undefined, { view });
      if (first.kind !== "first") {
        throw new Error(first.kind);
      }
      expect(first.rows).toEqual(ordinary);
      const delivered = await driver.subscribe(3, undefined, {
        view: comments,
      });
      if (delivered.kind !== "first") throw new Error(delivered.kind);
      expect(delivered.rows).toEqual(replies);
      const carried = report.items.find((i) =>
        i.id === "z-board" && i.status === "carried"
      )!;
      expect(carried.targetId).toMatch(/^[0-9a-f]{64}$/);
      const replay = await driver.invoke(
        driver.event(file.handler, filing(), carried.clientEventId),
      );
      if (replay.kind !== "committed") {
        throw new Error(replay.kind);
      }
      expect(replay.minted[0].id).toEqual(carried.targetId);
      const after = await driver.subscribe(2, undefined, { view });
      if (after.kind !== "first") {
        throw new Error(after.kind);
      }
      expect(after.rows).toEqual(first.rows);
      const next = await driver.invoke(driver.event(file.handler, filing()));
      if (next.kind !== "committed") {
        throw new Error(next.kind);
      }
      expect(next.minted[0].id).not.toBe(carried.targetId);
      const member = await connect(options, owner);
      try {
        const target = destination(
          options.spaces["board.sqlite"].installations.topics,
          carryMaps.find((map) => map.kind === "topics")!,
        );
        const rows = await readView(member, space, target);
        expect(rows.size).toBe(3);
        const delivery = await readDelivery(member, space, target);
        const evidence = (id: string) => {
          const edit = delivery.edits.find((e) =>
            e.kind === "update" && e.id === id
          );
          if (edit?.kind !== "update") throw new Error("Missing row");
          return [
            edit.label,
            ...[...edit.fields.values()].map((c) => c?.labels),
          ];
        };
        expect(evidence(next.minted[0].id)).toEqual(
          evidence(carried.targetId!),
        );
        const direct = rows.get(next.minted[0].id)!;
        const original = rows.get(carried.targetId!)!;
        expect(original.get(3)).toEqual({ kind: "number", value: 2 });
        expect(direct.get(3)).toEqual({ kind: "number", value: 3 });
        for (const column of [0, 1, 2, 4]) {
          expect(direct.get(column)).toEqual(
            original.get(column),
          );
        }
      } finally {
        await member.close();
      }
    }, async (driver) => {
      await driver.subscribe(1, undefined, { view });
      for (const subject of [" ", "9223372036854775807", title]) {
        const result = await driver.invoke(
          driver.event(file.handler, filing(subject)),
        );
        expect(result.kind === "committed").toBe(subject !== " ");
        if (subject === title && result.kind === "committed") {
          const args = reply([...file.effects.creates][0], result.minted[0].id);
          const response = await driver.invoke(
            driver.event(comment.handler, args),
          );
          expect(response.kind).toBe("committed");
        }
      }
      const snapshot = await driver.subscribe(2, undefined, { view });
      if (snapshot.kind !== "first") throw new Error(snapshot.kind);
      ordinary = snapshot.rows;
      const delivered = await driver.subscribe(3, undefined, {
        view: comments,
      });
      if (delivered.kind !== "first") throw new Error(delivered.kind);
      replies = delivered.rows;
    });
  });

  it("T-LIFE-6 observes a later ordinary edit only for authorized viewers", async () => {
    await setup(built, async (options, driver) => {
      const report = await runTransition(options);
      expect(report.viewers.map((v) => [v.matches, v.differences])).toEqual([
        [
          12,
          [],
        ],
        [12, []],
        [3, []],
      ]);
      const item = report.items.find((i) =>
        i.id === "z-board" && i.status === "carried"
      )!;
      const plan = decodeExecutablePlan(Deno.readFileSync(built.plan));
      const view = [...plan.interface.outputs].find(([, v]) =>
        v.name.current === "topics"
      )![0];
      const update = [...plan.interface.verbs.values()].find((v) =>
        v.name.current === "update"
      )!;
      await driver.subscribe(1, undefined, { view });
      const w = new FrameWriter("payload");
      w.u32(4);
      w.u32(0);
      w.u8(4);
      w.text("Editor");
      w.u32(1);
      w.u8(4);
      w.text("Changed");
      w.u32(2);
      w.u8(1);
      w.bool(true);
      w.u32(3);
      w.u8(10);
      w.u32(item.relation!);
      w.bytes(Uint8Array.fromHex(item.targetId!));
      const outcome = await driver.invoke(
        driver.event(update.handler, w.finish()),
      );
      expect(outcome.kind).toBe("committed");
      const check = await verifyTransition(options, report);
      expect(check.viewers[0].differences).toEqual([{
        file: "board.sqlite",
        id: "z-board",
        field: "title",
        expected: title,
        actual: "Changed",
      }]);
      expect(check.viewers[1].differences).toEqual(
        check.viewers[0].differences,
      );
      expect(check.viewers[2].differences).toEqual([]);
      const dir = dirname(options.source);
      const config = join(dir, "inventory.json");
      const { server, createdAtMs, bindings, spaces } = options;
      Deno.writeTextFileSync(
        config,
        JSON.stringify({ server, createdAtMs, bindings, spaces }),
      );
      const cli = await runCli([
        "--source",
        options.source,
        "--target",
        options.url,
        "--config",
        config,
        "--carry",
        "topics,comments",
        "--rehearsal",
        "--identity",
        join(dir, "writer"),
        "--verify",
        "--viewer",
        join(dir, "owner"),
        "--json",
      ]);
      expect(cli.status).toBe(1);
      expect(JSON.parse(cli.output).viewers).toEqual([check.viewers[0]]);
    });
  });

  it("T-LIFE-7 preserves every byte at each failure and replays committed events", async () => {
    await setup(built, async (options, _driver, file) => {
      const hash = sha256(Deno.readFileSync(file)).toHex();
      for (const stage of ["read", "write", "verify"]) {
        const failure = await runTransition({
          ...options,
          source: file,
          onStep(step) {
            if (stage === step) throw new Error("Injected " + stage);
          },
        }).catch((error: unknown) => error);
        if (!(failure instanceof TransitionFailure)) {
          throw new Error("Expected failure with source evidence");
        }
        expect(failure.message).toContain("Injected " + stage);
        expect(failure.integrity).toEqual([{
          file: "board.sqlite",
          before: hash,
          after: hash,
        }]);
        expect(sha256(Deno.readFileSync(file)).toHex()).toBe(hash);
        expect(Array.from(Deno.readDirSync(options.source), (e) => e.name))
          .toEqual(["board.sqlite"]);
      }
      const report = await runTransition(options);
      expect(report.integrity).toEqual([{
        file: "board.sqlite",
        before: hash,
        after: hash,
      }]);
      expect(await runTransition(options)).toEqual(report);
    });
  });

  it("T-LIFE-23 verifies frozen bindings and replaces a verified profile root with a stable control", async () => {
    const person = await Identity.fromRaw(
      Uint8Array.fromHex(vectors.seeds[0].ed25519Seed),
    );
    const profile = await Identity.generate();
    const root = await issueDelegation(profile, {
      aud: person.did(),
      sub: profile.did(),
      cmd: "/memory",
      pol: [],
    });
    const records = {
      bindings: [binding],
      profiles: [{ legacy: profile.did(), root: root.bytes.toHex() }],
      controls: dir,
    };
    const identities = await transitionIdentities(records, ["absent"]);
    expect(identities.get(person.did())).toEqual({
      legacy: person.did(),
      did: owner.did,
    });
    expect(identities.get("absent")).toEqual({
      legacy: "absent",
      reason: "unbound",
    });
    const entry = identities.get(profile.did());
    if (!entry || !("control" in entry) || !entry.control) {
      throw new Error("Missing control");
    }
    const control = decodeDelegation(Uint8Array.fromHex(entry.control));
    expect(verifyControl(control, entry.did, 0n)).toBe(true);
    expect(control.delegate).toBe(owner.did);
    expect(await transitionIdentities(records, ["absent"])).toEqual(identities);
    for (
      const invalid of [
        { signature: "ff".repeat(64) },
        { signature: "00" + binding.signature.slice(2) },
        { publicKey: vectors.seeds[1].publicKey },
        { legacy: vectors.seeds[1].ed25519Did },
        { bytes: "00" },
      ]
    ) {
      const bad = { ...binding, ...invalid };
      const result = await transitionIdentities({ bindings: [bad] });
      expect(result.get(bad.legacy)).toEqual({
        legacy: bad.legacy,
        reason: "invalid-binding",
      });
    }
    const bad = await transitionIdentities({
      ...records,
      profiles: [{ legacy: profile.did(), root: "00" }],
    });
    expect(bad.get(profile.did())).toEqual({
      legacy: profile.did(),
      reason: "invalid-profile",
    });
  });
});
