/** Exercises signed creation, membership, and delivery after a directory restart. */

import { expect } from "@std/expect";
import { join } from "@std/path";
// deno-lint-ignore no-import-prefix no-external-import -- Same SQLite pin as state-inspector.
import { Database } from "jsr:@db/sqlite@0.13.0";

import { sha256 } from "@commonfabric/content-hash";
import { type FabricValue, taggedHashStringOf } from "@commonfabric/data-model";
import { jsonFromFabricValue } from "@commonfabric/data-model/codecs";
import {
  Identity,
  isCanonicalEd25519DID,
  issueDelegation,
} from "@commonfabric/identity";

import type { ResultValue } from "@commonfabric/row-client/protocol";
import {
  afterAll,
  beforeAll,
  describe,
  it,
} from "@commonfabric/test-support/test";

import vectors from "../../core/identity/tests/vectors/hybrid-identity.json" with {
  type: "json",
};

import {
  decodeDelegation,
  SigningKey,
  verifyControl,
} from "../../row-client/src/identity/mod.ts";
import { directory } from "../src/directory.ts";
import { encodeArguments } from "../src/maps.ts";
import { buildServer, serveDirectory, serveNative } from "../src/native.ts";
import { compareViews } from "../src/verify.ts";
import { snapshot } from "../src/source.ts";
import {
  connect,
  destination,
  eventFor,
  readView,
  submit,
} from "../src/target.ts";
import {
  type Declaration,
  type Options,
  type Report,
  runTransition,
  TransitionFailure,
  transitionIdentities,
} from "../mod.ts";

const binding = {
  ...vectors.bindingStatements[0],
  publicKey: vectors.seeds[0].publicKey,
};
const owner = new SigningKey(Uint8Array.fromHex(vectors.seeds[0].seed));

const title = "cf://example.org/row/looks-like-a-reference";
const topic = { title, body: "After patch", createdBy: { name: "Pat" } };
const legacy = "social";

/** Creates a memory v2 copy, including a patch over an older value. */
function fixture(
  dir: string,
  comment: string,
  profile: string,
  unbound: string,
  extraTopics: number,
) {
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
    db.exec("BEGIN");
    write("of:" + legacy, {
      value: {
        [binding.legacy]: "OWNER",
        [vectors.seeds[1].ed25519Did]: "READ",
        [profile]: "WRITE",
        [unbound]: "READ",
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
        : options.label === "user"
        ? {
          confidentiality: [{
            type: "https://commonfabric.org/cfc/atom/User",
            subject: binding.legacy,
          }],
        }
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
      body: comment,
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
    add("meal", "lunch-poll", { title: "Soup" });
    const message = { name: "Pat", text: "A message" };
    add("message", "fabrichat", message);
    add("note", "fabrichat", { ...message, text: "Only Pat" }, {
      label: "user",
    });
    add("local", "fabrichat", { ...message, text: "A draft" }, {
      scope: "user:" + encodeURIComponent(binding.legacy),
      label: "missing",
    });
    add("conflict", "fabrichat", {
      ...message,
      recipient: vectors.seeds[1].ed25519Did,
    }, { label: "user" });
    add("absent", "fabrichat", message, {
      scope: "user:" + encodeURIComponent(unbound),
    });
    for (let i = 0; i < extraTopics; i++) {
      add("copy-" + i, "topics", topic, { label: "missing" });
    }
    db.exec("COMMIT");
    put.finalize();
  } finally {
    db.close();
  }
  return { file, catalog };
}

/** Writes ordered versions so the inspector must select the current value. */
function database(path: string, id: string, ...values: FabricValue[]) {
  const db = new Database(path);
  try {
    db.exec(
      "CREATE TABLE revision (branch TEXT, id TEXT, scope_key TEXT, seq INTEGER, op_index INTEGER, op TEXT, data TEXT, commit_seq INTEGER)",
    );
    const insert = db.prepare(
      "INSERT INTO revision VALUES ('',?,'space',?,0,'set',?,?)",
    );
    try {
      for (const [index, value] of values.entries()) {
        insert.run(id, index + 1, jsonFromFabricValue({ value }), index + 1);
      }
    } finally {
      insert.finalize();
    }
  } finally {
    db.close();
  }
}

const member = new SigningKey(Uint8Array.fromHex(vectors.seeds[1].seed));

/** Only the independent applications that open the finished directory hold member keys. */
async function setup(
  build: Awaited<ReturnType<typeof buildServer>>,
  run: (options: Options, profile: string, absent: string) => Promise<void>,
  comment = "A reply",
  extraTopics = 0,
) {
  const dir = Deno.makeTempDirSync();
  try {
    const source = join(dir, "copies");
    Deno.mkdirSync(source);
    const profile = await Identity.generate();
    const absent = (await Identity.generate()).did();
    if (!isCanonicalEd25519DID(binding.legacy)) {
      throw new Error("Invalid test identity");
    }
    const root = await issueDelegation(profile, {
      aud: binding.legacy,
      sub: profile.did(),
      cmd: "/memory",
      pol: [],
    });
    const { file, catalog } = fixture(
      source,
      comment,
      profile.did(),
      absent,
      extraTopics,
    );
    const original = sha256(Deno.readFileSync(file)).toHex();
    const person = vectors.seeds[1];
    const signer = await Identity.fromRaw(
      Uint8Array.fromHex(person.ed25519Seed),
    );
    const proof = await signer.sign(
      new TextEncoder().encode(
        "commonfabric/identity/binding\n" + person.ed25519Did + "\n" +
          member.did,
      ),
    );
    if (proof.error) throw proof.error;
    const second = {
      legacy: person.ed25519Did,
      publicKey: person.publicKey,
      mldsa65Did: member.did,
      signature: proof.ok.toHex(),
    };
    database(join(source, "first.sqlite"), "decision", {
      ...binding,
      signature: "00",
    }, binding);
    database(join(source, "second.sqlite"), "decision", second);
    database(join(source, "profile.sqlite"), "control", root.bytes.toHex());
    database(join(source, "unbound.sqlite"), "of:other", {
      [absent]: "OWNER",
      [binding.legacy]: "READ",
    });
    database(join(source, "missing.sqlite"), "of:missing", {
      invalid: "UNKNOWN",
    });
    database(join(source, "private.sqlite"), "of:private", {
      [binding.legacy]: "OWNER",
    });
    const spaces = {
      "board.sqlite": { legacy, catalog },
      "first.sqlite": {
        legacy: binding.legacy,
        catalog: [],
        home: { binding: "decision" },
      },
      "second.sqlite": {
        legacy: second.legacy,
        catalog: [],
        home: { binding: "decision" },
      },
      "profile.sqlite": {
        legacy: profile.did(),
        catalog: [],
        home: { root: "control" },
      },
      "unbound.sqlite": { legacy: "other", catalog: [] },
      "missing.sqlite": { legacy: "missing", catalog: [] },
      "private.sqlite": { legacy: "private", catalog: [] },
    };
    await run(
      {
        source,
        target: join(dir, "target"),
        authority: "test.invalid",
        compiled: build,
        key: new SigningKey(),
        controls: dir,
        carry: ["topics", "comments", "lunch-poll", "fabrichat"],
        spaces,
        confirm: () => true,
      },
      profile.did(),
      absent,
    );
    expect(sha256(Deno.readFileSync(file)).toHex()).toBe(original);
    expect(Array.from(Deno.readDirSync(source), (e) => e.name).sort()).toEqual(
      Object.keys(spaces).sort(),
    );
  } finally {
    Deno.removeSync(dir, { recursive: true });
  }
}

/** Reads the array projection produced by a viewer filter. */
function visible(rows: Map<string, ReadonlyMap<number, ResultValue>>) {
  const [row] = rows.values();
  const [list] = row.values();
  if (list?.kind !== "array") throw new Error("Expected personal view");
  return list.items.map((item) =>
    item?.kind === "record"
      ? [...item.fields.values()].map((v) => "value" in v ? v.value : null)
      : []
  );
}

/** Starts the offline result with a separate test client's authentication list. */
async function reopen(
  options: Options,
  report: Report,
  run: (url: string) => Promise<void>,
) {
  expect(report.server).toBeTruthy();
  const config = join(options.target, "server.json");
  const data = JSON.parse(Deno.readTextFileSync(config));
  expect(data.principals).not.toContain(owner.did);
  expect(data.principals).not.toContain(member.did);
  const ready = join(options.target, "open.json");
  const allowed = JSON.parse(Deno.readTextFileSync(ready)).principals;
  expect(allowed).toContain(owner.did);
  expect(allowed).toContain(member.did);
  expect(report.viewers.every((v) => !allowed.includes(v.viewer))).toBe(true);
  await serveNative(
    options.compiled!.binary,
    ready,
    join(options.target, "server.seed"),
    run,
  );
}

describe("runTransition()", () => {
  let dir: string;
  let build: Awaited<ReturnType<typeof buildServer>>;
  beforeAll(async () => {
    dir = Deno.makeTempDirSync();
    build = await buildServer(dir, true);
  });
  afterAll(() => Deno.removeSync(dir, { recursive: true }));

  it("carries bound members, omits Homes and ownerless spaces and exits after checking", async () => {
    await setup(build, async (options, profile, absent) => {
      const report = await runTransition({
        ...options,
        confirm(review) {
          expect(review).toHaveLength(3);
          expect(review[0].temporary.map((m) => m.role).sort()).toEqual([
            "OWNER",
            "READ",
            "WRITE",
          ]);
          expect(review[0].members.map((m) => m.did)).toContain(owner.did);
          return true;
        },
      });
      const board = report.spaces[0];
      expect(board.left).toBe(true);
      expect(board.omitted).toEqual([{ legacy: absent, reason: "unbound" }]);
      expect(board.revoked).toHaveLength(3);
      expect(board.grants).toHaveLength(6);
      expect(report.spaces.filter((s) => s.reason === "home")).toHaveLength(3);
      expect(report.spaces.find((s) => s.file === "unbound.sqlite")?.reason)
        .toBe("no-carried-owner");
      expect(report.spaces.find((s) => s.file === "missing.sqlite")?.reason)
        .toBe("missing-member-list");
      const grants = [...report.spaces, report.directory!].flatMap((s) =>
        s.grants
      );
      expect(new Set(grants.map((g) => g.nonce)).size).toBe(grants.length);
      expect(grants.every((g) => g.surface === "terminal")).toBe(true);
      expect(report.principalMap[binding.legacy]).toBe(owner.did);
      expect(report.principalMap[absent]).toBeUndefined();
      const control = report.identities.find((i) => i.legacy === profile);
      if (!control || !("control" in control) || !control.control) {
        throw new Error("Missing profile statement");
      }
      const statement = decodeDelegation(Uint8Array.fromHex(control.control));
      expect(verifyControl(statement, report.principalMap[profile], 0n)).toBe(
        true,
      );
      expect(statement.delegate).toBe(owner.did);
      expect(
        board.grants.some((g) =>
          g.did === statement.issuer && g.role === "WRITE"
        ),
      ).toBe(true);
      expect(report.counts.topics).toMatchObject({
        carried: 3,
        explicit: 2,
        spaceGoverned: 1,
        refused: 1,
        unmappedLabels: 2,
        incompatible: 2,
        reasons: {
          history: 1,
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
      expect(report.counts.comments.reasons).toEqual({
        "missing-reference": 1,
      });
      expect(report.counts.other.missingCarryMap).toBe(1);
      expect(report.items.find((i) => i.id === "wrong")?.reason).toBe(
        "missing-carry-map",
      );
      expect(report.items.find((i) => i.id === "integer")?.fingerprint).not
        .toBe(report.items.find((i) => i.id === "text")?.fingerprint);
      expect(report.counts["lunch-poll"].carried).toBe(1);
      expect(report.counts.fabrichat).toMatchObject({
        carried: 3,
        explicit: 2,
        spaceGoverned: 1,
        reasons: { unbound: 1, "unmapped-label": 1 },
      });
      expect(report.viewers.flatMap((v) => v.differences)).toEqual([]);
      expect(
        report.viewers.slice(0, 4).map((v) => [v.matches, v.unchecked.length]),
      ).toEqual([[19, 2], [19, 2], [19, 2], [6, 2]]);
      expect(report.viewers.every((v) => v.viewer !== v.represents)).toBe(true);
      await reopen(options, report, async (url) => {
        const server = { url, server: report.server };
        const index = report.directory!;
        const privateSpace = report.spaces.find((s) =>
          s.file === "private.sqlite"
        )!;
        const listing = destination(index.installations.directory, {
          verb: "record",
          view: "spaces",
        });
        const notes = destination(board.installations.notes, {
          verb: "deliver",
          view: "notes",
        });
        for (const person of [owner, member, options.key]) {
          const client = await connect(server, person);
          try {
            const addresses = visible(
              await readView(client, index.created!.space, listing),
            ).flat().sort();
            expect(addresses).toEqual(
              person === owner
                ? [board.address, privateSpace.address].sort()
                : person === member
                ? [board.address]
                : [],
            );
            if (person === options.key) {
              await expect(readView(client, board.created!.space, notes))
                .rejects.toThrow("refused");
            } else {
              const messages = visible(
                await readView(client, board.created!.space, notes),
              );
              expect(messages.flat().sort()).toEqual(
                person === owner ? ["A draft", "Only Pat", "Pat", "Pat"] : [],
              );
            }
          } finally {
            await client.close();
          }
        }
      });
    });
  });

  it("checks continuations across a split surrogate pair and detects a changed projection", async () => {
    await setup(build, async (options) => {
      const report = await runTransition(options);
      expect(report.viewers.flatMap((v) => v.differences)).toEqual([]);
      const item = report.items.find((i) => i.id === "a-post")!;
      expect(item.status).toBe("carried");
      const board = report.spaces[0];
      await reopen(options, report, async (url) => {
        const server = { url, server: report.server };
        const current = snapshot(
          join(options.source, "board.sqlite"),
          legacy,
          options.spaces["board.sqlite"].catalog,
        );
        const source = current.rows.find((r) => r.id === "a-post")!;
        source.document = {
          ...source.document!,
          value: {
            author: { name: "Changed" },
            body: "x".repeat(32767) + "🌿",
            topic: "z-board",
          },
        };
        const result = await compareViews(
          server,
          board.created!.space,
          report.items.filter((i) => i.file === "board.sqlite"),
          current.rows,
          new Map([[binding.legacy, {
            legacy: binding.legacy,
            did: owner.did,
          }]]),
          board.installations,
          options.key.did,
          owner,
          { did: owner.did, role: "OWNER" },
          current.acl,
        );
        expect(result.differences).toEqual([{
          file: "board.sqlite",
          id: "a-post",
          field: "author",
          expected: "Changed",
          actual: "Lee",
        }]);
      });
    }, "x".repeat(32767) + "🌿");
  });

  it("refuses an existing deployment and stops on denied membership review", async () => {
    await setup(build, async (options) => {
      await expect(runTransition({ ...options, confirm: () => false })).rejects
        .toThrow("review canceled");
      expect(Array.from(Deno.readDirSync(options.target), (e) => e.name)).not
        .toContain("open.json");
      await expect(runTransition(options)).rejects.toThrow("exists");
    });
  });

  it("ignores an older valid binding when the current Home decision is invalid", async () => {
    await setup(build, async (options) => {
      const home = new Database(join(options.source, "first.sqlite"));
      try {
        home.exec("DELETE FROM revision WHERE seq=1");
        home.exec(
          "INSERT INTO revision VALUES ('','decision','space',3,0,'set','{}',3)",
        );
      } finally {
        home.close();
      }
      const report = await runTransition({
        ...options,
        confirm: () => {
          throw new Error("No carried owner");
        },
      });
      expect(report.principalMap[binding.legacy]).toBeUndefined();
      expect(report.spaces[0].reason).toBe("no-carried-owner");
      expect(report.spaces.every((s) => !s.created)).toBe(true);
      expect(report.directory).toBeUndefined();
    });
  });

  it("does not treat a pipe or closed input as terminal confirmation", async () => {
    const cli = new URL("../cli.ts", import.meta.url).href;
    const config = new URL("../../../deno.jsonc", import.meta.url);
    for (const stdin of ["null", "piped"] as const) {
      const child = new Deno.Command(Deno.execPath(), {
        args: [
          "eval",
          "--frozen",
          "--config",
          config.pathname,
          'import {confirmMembers} from "' + cli +
          '"; console.log(confirmMembers([]));',
        ],
        stdin,
        stdout: "piped",
        stderr: "piped",
      }).spawn();
      if (stdin === "piped") {
        const writer = child.stdin.getWriter();
        await writer.write(new TextEncoder().encode("yes\n"));
        await writer.close();
      }
      const result = await child.output();
      expect(result.success).toBe(true);
      expect(new TextDecoder().decode(result.stdout).trim()).toBe("false");
    }
  });

  it("replays signed receipts and reads beyond the first window without duplicating rows", async () => {
    const key = new SigningKey();
    await serveDirectory(
      join(dir, "window"),
      build.binary,
      key.did,
      [],
      1,
      async (server) => {
        const session = await connect(server, key);
        try {
          const admin = await directory(session, key);
          try {
            const created = await admin.create();
            const installation = await admin.install(
              created,
              build.patterns.topics,
            );
            const target = destination(installation, {
              verb: "file",
              view: "topics",
            });
            const ids: string[] = [];
            for (let i = 0; i < 257; i += 64) {
              const args = encodeArguments(
                [Array.from(
                  { length: Math.min(64, 257 - i) },
                  (_, j) => ({
                    record: ["Ann", "Body", [], "Title " + (i + j)],
                  }),
                )],
                target.plan,
                target.verb!.argumentRowType,
              );
              const event = eventFor(
                {
                  file: "topics.sqlite",
                  scope: "space",
                  id: "batch" + i,
                  kind: "topics",
                  history: 0,
                },
                created.space,
                target,
                args,
                Date.now(),
              );
              const receipt = await submit(session, event);
              if (receipt.kind !== "committed") {
                throw new Error(
                  "Missing receipt",
                );
              }
              const replay = await submit(session, event);
              if (replay.kind !== "committed") {
                throw new Error(
                  "Missing replay",
                );
              }
              expect(replay.minted).toEqual(receipt.minted);
              for (const row of receipt.minted) ids.push(row.id);
            }
            const rows = await readView(session, created.space, target);
            expect(rows.size).toBe(257);
            expect(rows.get(ids[256])?.get(5)).toEqual({
              kind: "text",
              value: "Title 256",
            });
          } finally {
            await admin.close();
          }
        } finally {
          await session.close();
        }
      },
    );
  });

  it("keeps discussions readable across the evaluator's 4096-row limit", async () => {
    await setup(
      build,
      async (options) => {
        const report = await runTransition({
          ...options,
          carry: ["topics", "comments"],
        });
        const board = report.spaces[0];
        expect(board.additionalBoards).toHaveLength(1);
        expect(report.counts.topics.carried).toBe(4099);
        expect(report.viewers.flatMap((v) => v.differences)).toEqual([]);
        const parent = report.items.find((i) =>
          i.id === "z-board" && i.status === "carried"
        )!;
        const reply = report.items.find((i) => i.id === "a-post")!;
        expect(parent.instance).toBe(
          board.additionalBoards[0].installation.instance,
        );
        expect(reply.instance).toBe(parent.instance);
        await reopen(options, report, async (url) => {
          const client = await connect({ url, server: report.server }, member);
          try {
            const index = report.directory!;
            const listing = destination(index.installations.directory, {
              verb: "record",
              view: "spaces",
            });
            expect(
              visible(await readView(client, index.created!.space, listing))
                .flat().sort(),
            ).toEqual(
              [board.address, board.additionalBoards[0].address].sort(),
            );
          } finally {
            await client.close();
          }
        });
      },
      "A reply",
      4096,
    );
  });

  it("applies a space-wide write grant to the outsider and excludes the wildcard from the directory", async () => {
    await setup(build, async (options) => {
      const copy = Deno.makeTempDirSync({ dir: options.controls });
      for (const file of Object.keys(options.spaces)) {
        Deno.copyFileSync(join(options.source, file), join(copy, file));
      }
      const db = new Database(join(copy, "board.sqlite"));
      try {
        db.prepare("UPDATE revision SET data=? WHERE id=?").run(
          jsonFromFabricValue({
            value: { [binding.legacy]: "OWNER", "*": "WRITE" },
          }),
          "of:" + legacy,
        );
      } finally {
        db.close();
      }
      const report = await runTransition({
        ...options,
        source: copy,
        carry: ["topics", "comments"],
      });
      expect(
        report.spaces[0].grants.some((g) =>
          g.did === "*" && g.role === "WRITE"
        ),
      ).toBe(true);
      expect(report.directory!.grants.map((g) => g.did)).toEqual([owner.did]);
      expect(report.viewers.find((v) => v.role === "outsider")).toMatchObject({
        matches: 16,
        differences: [],
      });
      expect(report.spaces[0].left).toBe(true);
    });
  });

  it("keeps integrity evidence on read, write, and verification failures", async () => {
    await setup(build, async (options) => {
      for (const stage of ["read", "write", "verify"]) {
        const failure = await runTransition({
          ...options,
          target: options.target + stage,
          onStep(step) {
            if (stage === step) throw new Error("Injected " + stage);
          },
        }).catch((e: unknown) => e);
        if (!(failure instanceof TransitionFailure)) {
          throw new Error("Expected a guarded failure");
        }
        expect(failure.message).toContain("Injected " + stage);
        expect(failure.integrity.every((i) => i.before === i.after)).toBe(true);
      }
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
