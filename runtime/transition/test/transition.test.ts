/** Exercises signed creation, membership, and delivery after a directory restart. */

import { expect } from "@std/expect";
import { dirname, fromFileUrl, join, toFileUrl } from "@std/path";
// deno-lint-ignore no-import-prefix no-external-import -- Same SQLite pin as state-inspector.
import { Database } from "jsr:@db/sqlite@0.13.0";

import { sha256 } from "@commonfabric/content-hash";
import { type FabricValue, taggedHashStringOf } from "@commonfabric/data-model";
import { jsonFromFabricValue } from "@commonfabric/data-model/codecs";
import {
  ED25519_SIGNATURE_LENGTH,
  Identity,
  isCanonicalEd25519DID,
  issueDelegation,
} from "@commonfabric/identity";
import { applyCommit, close, open, read } from "@commonfabric/memory/v2/engine";
import {
  decodeControl,
  FrameWriter,
  type ResultValue,
} from "@commonfabric/client/protocol";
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
  parseDid,
  SigningKey,
  verifyControl,
} from "../../client/src/identity/mod.ts";
import { createSpace } from "../../client/integration/directory.ts";
import { RowDriver } from "../../client/src/driver/mod.ts";
import { sessionSocket } from "../../client/src/host/transport.ts";
import { spaceDatabase, spacePath } from "../../client/scripts/space-path.ts";
import { inspectCompiledRowSpace } from "../../state-inspector/row/reader.ts";
import { buildDecoder } from "../../state-inspector/row/native.ts";
import { directory } from "../src/directory.ts";
import { carryMaps, encodeArguments } from "../src/maps.ts";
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
  type Installation,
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
      {
        mldsa65Seed: Uint8Array.fromHex(person.seed),
        ed25519Signing: "mldsa65",
      },
    );
    // The bound proof ends with the identity's own binding signature.
    const proof = await signer.sign(new Uint8Array());
    if (proof.error) throw proof.error;
    const second = {
      legacy: person.ed25519Did,
      publicKey: person.publicKey,
      mldsa65Did: member.did,
      signature: proof.ok.slice(-ED25519_SIGNATURE_LENGTH).toHex(),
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

/** Reads each viewer-filtered record in column order. */
function visible(
  rows: Map<string, ReadonlyMap<number, ResultValue>>,
  width: number,
) {
  return Array.from(rows.values(), (row) => {
    expect(row.size).toBe(width);
    return Array.from({ length: width }, (_, column) => {
      const field = row.get(column);
      if (field?.kind !== "text") throw new Error("Expected a text column");
      return field.value;
    });
  });
}

/** Starts the completed deployment with its persisted membership. */
async function reopen(
  options: Options,
  report: Report,
  run: (url: string) => Promise<void>,
) {
  expect(report.server).toBeTruthy();
  const ready = join(options.target, "open.json");
  expect(JSON.parse(Deno.readTextFileSync(ready))).toEqual({
    listen: "127.0.0.1:0",
    server: report.server,
    static_dir: join(options.target, "public"),
    data_dir: options.target,
  });
  await serveNative(
    options.compiled!.binary,
    ready,
    join(options.target, "server.seed"),
    run,
  );
}

/**
 * Presents a bound person's earlier signing key, once under the identifier of
 * that key and once under the person's ML-DSA-65 key.
 */
async function refuseEarlierKey(url: string, server: string) {
  const person = await Identity.fromRaw(
    Uint8Array.fromHex(vectors.seeds[1].ed25519Seed),
  );
  const earlier = new TextEncoder().encode(person.did());
  for (const signingKey of [earlier, member.publicKey]) {
    const socket = await sessionSocket(url, server);
    socket.binaryType = "arraybuffer";
    const closed = Promise.withResolvers<void>();
    socket.onclose = () => closed.resolve();
    const receive = () =>
      new Promise<ArrayBuffer>((resolve) => {
        socket.onmessage = (e) => resolve(e.data);
      });
    try {
      const hello = decodeControl(new Uint8Array(await receive()));
      if (hello.kind !== "challenge") throw new Error("Missing challenge");
      const utf8 = new TextEncoder();
      const proof = await person.sign(
        Uint8Array.of(
          ...utf8.encode("cf-row/open-v2\0"),
          ...hello.nonce,
          ...utf8.encode(server + new URL(url).host),
        ),
      );
      if (proof.error) throw proof.error;
      const response = receive();
      // The normal session encoder rejects Ed25519 proofs locally.
      const request = new FrameWriter();
      request.messageKind(14);
      const features = new FrameWriter("payload");
      features.list(["base"], (name) => features.text(name));
      const base = features.finish();
      const chain = new FrameWriter("payload");
      chain.u32(0);
      socket.send(request.finishMessage([
        [1, Uint8Array.of(0)],
        [2, base],
        [3, base],
        [4, crypto.getRandomValues(new Uint8Array(16))],
        [5, signingKey],
        [6, Uint8Array.from(proof.ok)],
        [7, chain.finish()],
      ]));
      const result = await Promise.race([response, closed.promise]);
      if (result) {
        expect(decodeControl(new Uint8Array(result)).kind).toBe("refused");
      }
    } finally {
      socket.close();
      await closed.promise;
    }
  }
}

/** Checkpoints only the disposable output, after the child has exited. */
function inspect(target: string, space: string, decoder: string) {
  const path = spaceDatabase(target, space);
  for (const { name } of Deno.readDirSync(dirname(path))) {
    if (!name.endsWith("-wal")) continue;
    const db = new Database(join(dirname(path), name.slice(0, -4)));
    try {
      db.exec("PRAGMA wal_checkpoint(TRUNCATE)");
    } finally {
      db.close();
    }
  }
  return inspectCompiledRowSpace(path, undefined, decoder);
}

it("keeps surrogate pairs intact at consecutive continuation boundaries", () => {
  const topic = carryMaps.find((map) => map.kind === "topics")!;
  const prefix = "x".repeat(32767);
  const middle = "🌿" + "y".repeat(32765);
  expect(
    topic.arguments({ author: "Pat", body: prefix + middle + "🌿", title }),
  )
    .toEqual([[{ record: ["Pat", prefix, [middle, "🌿"], title] }]]);
});

describe("runTransition()", () => {
  let decoder: string;
  let dir: string;
  let build: Awaited<ReturnType<typeof buildServer>>;
  beforeAll(async () => {
    dir = Deno.makeTempDirSync();
    build = await buildServer(dir, true);
    decoder = buildDecoder(dir);
  });
  afterAll(() => Deno.removeSync(dir, { recursive: true }));

  it("T-LIFE-23 reopens with only the reviewed members and lets the controller act as the profile", async () => {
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
      const by = parseDid(report.issuer)!.toHex();
      for (const result of [...report.spaces, report.directory!]) {
        if (!result.created) continue;
        const space = result.created.space;
        const check = inspect(options.target, space, decoder);
        const { Active } = JSON.parse(
          Deno.readTextFileSync(spacePath(options.target, "records", space)),
        );
        expect(Uint8Array.from(Active.genesis).toHex()).toBe(
          result.created.genesisHash,
        );
        expect(Uint8Array.from(Active.owner).toHex()).toBe(by);
        expect(check.memberChanges[0]).toMatchObject({
          cause: "Genesis",
          by,
          subject: by,
        });
        const grants = check.memberChanges.filter((change) =>
          change.cause === "Grant"
        );
        expect(grants).toHaveLength(result.grants.length);
        const remaining = result === report.directory ? [by] : [];
        for (const grant of result.grants) {
          const subject = parseDid(grant.did)!.toHex();
          expect(grants).toContainEqual(expect.objectContaining({
            by,
            subject,
            role: { READ: 1, WRITE: 2, OWNER: 3 }[grant.role],
          }));
          if (!result.revoked.includes(grant.did)) remaining.push(subject);
        }
        expect(check.members.map((m) => m.subject).sort()).toEqual(
          remaining.sort(),
        );
      }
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
      expect(new Set(grants.map((g) => g.clientEventId)).size).toBe(
        grants.length,
      );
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
      const profileId = parseDid(statement.issuer)!.toHex();
      const profileHome = inspect(options.target, profileId, decoder);
      expect(profileHome.members.map((m) => m.subject)).toEqual([profileId]);
      expect(profileHome.memberChanges).toEqual([
        expect.objectContaining({
          cause: "Genesis",
          by: profileId,
          subject: profileId,
        }),
      ]);
      expect(
        board.grants.some((g) =>
          g.did === statement.issuer && g.role === "WRITE"
        ),
      ).toBe(true);
      const controls = Array.from(Deno.readDirSync(options.controls!)).filter(
        (e) => e.isFile,
      );
      expect(controls).toHaveLength(1);
      expect(controls[0].name).toBe(profileId + ".control");
      expect(
        Deno.readFileSync(join(options.controls!, controls[0].name)).toHex(),
      ).toBe(control.control);
      Deno.writeTextFileSync(
        join(options.target, "creation.json"),
        JSON.stringify({ creators: { [owner.did]: 1 } }),
      );
      expect(report.viewers.flatMap((v) => v.differences)).toEqual([]);
      expect(
        report.viewers.slice(0, 4).map((v) => [v.matches, v.unchecked]),
      ).toEqual([19, 19, 19, 6].map((n) => [n, ["local", "note"]]));
      expect(report.viewers.every((v) => v.viewer !== v.represents)).toBe(true);
      await reopen(options, report, async (url) => {
        const server = { url, server: report.server };
        const home = await createSpace(
          url,
          report.server,
          owner,
          undefined,
          undefined,
          owner,
        );
        expect(home.space).toBe(parseDid(owner.did)!.toHex());
        await refuseEarlierKey(url, report.server);
        const driver = await RowDriver.connectDirectory(
          url,
          owner,
          report.server,
          board.created!.space,
        );
        const target = destination(board.installations["lunch-poll"], {
          verb: "addOption",
          view: "options",
        });
        try {
          const profileSession = await driver.openFurtherSession(owner, {
            chain: [statement],
          });
          expect(profileSession.principal).toBe(statement.issuer);
          const read = await profileSession.read(target.view!, {
            instance: target.instance,
          });
          expect(read.edits.filter((e) => e.kind === "place").map((e) => e.id))
            .toEqual([report.items.find((i) => i.id === "meal")!.targetId]);
          const added = await profileSession.call(
            target.verbId!,
            encodeArguments(
              [{ record: ["Salad"] }],
              target.plan,
              target.verb!.argumentRowType,
            ),
            { instance: target.instance, planHash: target.planHash },
          );
          expect(added.kind).toBe("committed");
        } finally {
          await driver.close();
        }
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
            if (person === member) {
              expect(
                (await readView(client, board.created!.space, target)).size,
              ).toBe(2);
            }
            const addresses = visible(
              await readView(client, index.created!.space, listing),
              1,
            ).flat().sort();
            const spaces = person === owner
              ? [board, privateSpace]
              : person === member
              ? [board]
              : [];
            expect(addresses).toHaveLength(
              spaces.reduce(
                (n, s) => n + Object.keys(s.installations).length,
                0,
              ),
            );
            for (const space of spaces) {
              expect(addresses).toContain(space.address);
              for (const { instance } of Object.values(space.installations)) {
                expect(
                  addresses.some((a) =>
                    typeof a === "string" && a.includes(instance)
                  ),
                ).toBe(true);
              }
            }
            if (person === options.key) {
              await expect(readView(client, board.created!.space, notes))
                .rejects.toThrow("refused");
            } else {
              const messages = visible(
                await readView(client, board.created!.space, notes),
                2,
              );
              expect(messages.sort()).toEqual(
                person === owner
                  ? [["Pat", "A draft"], ["Pat", "Only Pat"]]
                  : [],
              );
            }
          } finally {
            await client.close();
          }
        }
      });
    });
  });

  it("T-LIFE-12 and T-LIFE-5 drain a live memory v2 space, resume on no and open only on yes", async () => {
    await setup(build, async (options) => {
      const root = dirname(options.target);
      const file = join(root, "original.sqlite");
      const source = join(root, "checkpoint");
      Deno.mkdirSync(source);
      for (const name of ["first.sqlite", "second.sqlite"]) {
        Deno.copyFileSync(join(options.source, name), join(source, name));
      }
      const documents: [string, string, FabricValue][] = [
        ["of:thread", "topics", topic],
        ["of:reply", "comments", {
          topic: "of:thread",
          body: "Hi",
          author: { name: "Pat" },
        }],
        ["of:vote", "lunch-poll", { title: "Soup" }],
        ["of:chat", "fabrichat", { name: "Pat", text: "Hello" }],
      ];
      const url = toFileUrl(file);
      let engine = await open({ url });
      const commit = (id: string, value: Record<string, FabricValue>) =>
        applyCommit(engine, {
          sessionId: "session:" + id,
          commit: {
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            operations: [{ op: "set", id, value }],
          },
        });
      commit("of:" + legacy, {
        value: {
          [binding.legacy]: "OWNER",
          [vectors.seeds[1].ed25519Did]: "READ",
        },
      });
      const admitted = Promise.withResolvers<void>();
      const drain = Promise.withResolvers<void>();
      let count = 0;
      let accepting = true;
      await using old = Deno.serve({
        hostname: "127.0.0.1",
        port: 0,
        onListen() {},
      }, async (req) => {
        if (!accepting) return new Response("stopped", { status: 503 });
        const [id, kind, value] =
          documents[Number(new URL(req.url).pathname.slice(1))];
        if (req.method === "GET") {
          return Response.json(read(engine, { id })?.value);
        }
        if (++count === documents.length) admitted.resolve();
        await drain.promise;
        commit(id, {
          patternIdentity: { identity: "pattern-" + kind },
          schema: {
            type: "object",
            title: kind,
            properties: { title: { type: "string" } },
          },
          value,
        });
        return new Response("committed");
      });
      const origin = "http://127.0.0.1:" + old.addr.port;
      const send = async (i: number) =>
        (await fetch(origin + "/" + i, { method: "POST" })).text();
      const pending = documents.map((_, i) => send(i));
      await admitted.promise;
      accepting = false;
      drain.resolve();
      expect(await Promise.all(pending)).toEqual(
        documents.map(() => "committed"),
      );
      close(engine);
      for (const decision of ["no", "yes"]) {
        const digest = sha256(Deno.readFileSync(file));
        Deno.copyFileSync(file, join(source, "board.sqlite"));
        const spaces = Object.fromEntries(
          ["board.sqlite", "first.sqlite", "second.sqlite"].map(
            (file) => [file, options.spaces[file]],
          ),
        );
        const run = {
          ...options,
          spaces,
          source,
          target: join(root, decision),
        };
        const report = await runTransition({
          ...run,
          confirm: async () => {
            expect(await send(0)).toBe("stopped");
            expect(() => Deno.statSync(join(run.target, "open.json"))).toThrow(
              Deno.errors.NotFound,
            );
            return true;
          },
        });
        expect(sha256(Deno.readFileSync(file))).toEqual(digest);
        expect(
          report.items.filter((i) => i.status === "carried").map((i) => i.id)
            .sort(),
        ).toEqual(documents.map(([id]) => id).sort());
        expect(report.viewers.map((v) => v.role).sort()).toEqual([
          "OWNER",
          "READ",
          "outsider",
        ]);
        for (const viewer of report.viewers) {
          expect(viewer.differences).toEqual([]);
          expect(viewer.unchecked).toEqual([]);
          expect(Object.values(report.principalMap)).not.toContain(
            viewer.viewer,
          );
        }
        if (decision === "no") {
          engine = await open({ url });
          accepting = true;
          try {
            for (const [i, [, , value]] of documents.entries()) {
              expect(await (await fetch(origin + "/" + i)).json()).toEqual(
                value,
              );
            }
          } finally {
            accepting = false;
            close(engine);
          }
          continue;
        }
        const board = report.spaces[0];
        const space = board.created!.space;
        const stored: Record<string, unknown>[] = inspect(
          run.target,
          space,
          decoder,
        ).relations.flatMap((r) => r.rows);
        for (const item of report.items.filter((i) => i.status === "carried")) {
          expect(item.targetId).not.toBe(item.id);
          expect(stored.some((r) => r.id === item.targetId)).toBe(true);
        }
        await reopen(run, report, async (url) => {
          const client = await connect({ url, server: report.server }, member);
          try {
            const target = destination(board.installations.topics, {
              verb: "file",
              view: "topics",
            });
            expect((await readView(client, space, target)).size).toBe(1);
          } finally {
            await client.close();
          }
        });
      }
    });
  });

  it("T-LIFE-7 matches stored handler fields and labels and continues numbering for another writer", async () => {
    await setup(build, async (options) => {
      const report = await runTransition(options);
      const board = report.spaces[0];
      const space = board.created!.space;
      const rows = (target: string, id: string): Record<string, unknown>[] =>
        inspect(target, id, decoder).relations.flatMap((r) => r.rows);
      const carried = rows(options.target, space);
      const first = carried.find((r) =>
        r.id === report.items.find((i) => i.id === "nolabel")!.targetId
      )!;
      const file = async (
        client: Awaited<ReturnType<typeof connect>>,
        id: string,
        installation: Installation,
      ) => {
        const target = destination(installation, {
          verb: "file",
          view: "topics",
        });
        const args = encodeArguments(
          [[{ record: ["Pat", topic.body, [], title] }]],
          target.plan,
          target.verb!.argumentRowType,
        );
        const receipt = await submit(
          client,
          eventFor(
            {
              file: "client",
              scope: "space",
              id: "filing",
              kind: "topics",
              history: 0,
            },
            id,
            target,
            args,
            Date.now(),
          ),
        );
        if (receipt.kind !== "committed") throw new Error("Filing failed");
        return receipt.minted[0].id;
      };
      const baseline = join(dirname(options.target), "baseline");
      const control = await serveDirectory(
        baseline,
        build.binary,
        options.key.did,
        1,
        async (server) => {
          const client = await connect(server, options.key);
          try {
            const admin = await directory(client, options.key);
            try {
              const created = await admin.create();
              const installation = await admin.install(
                created,
                build.patterns.topics,
              );
              const id = await file(client, created.space, installation);
              return { id, space: created.space };
            } finally {
              await admin.close();
            }
          } finally {
            await client.close();
          }
        },
      );
      const ordinary = rows(baseline, control.space).find((r) =>
        r.id === control.id
      )!;
      for (
        const field of [
          "fields",
          "labels",
          "fieldLabels",
          "referenceLabels",
          "issuer",
          "expiry",
          "partition",
        ]
      ) {
        expect(first[field]).toEqual(ordinary[field]);
      }
      const values = (row: Record<string, unknown>) =>
        Object.values(row.fields as Record<string, unknown>);
      const issuer = (did: string) => ({
        Opaque: [...new TextEncoder().encode(did)],
      });
      expect(values(first)).toContainEqual(issuer(options.key.did));
      let next: string | undefined;
      await reopen(options, report, async (url) => {
        const client = await connect({ url, server: report.server }, owner);
        try {
          next = await file(client, space, board.installations.topics);
        } finally {
          await client.close();
        }
      });
      const written = rows(options.target, space).find((r) => r.id === next)!;
      expect(values(written)).toContainEqual(issuer(owner.did));
      expect(values(written)).toContain(report.counts.topics.carried + 1);
      expect(written.labels).toEqual(first.labels);
      expect(written.fieldLabels).toEqual(first.fieldLabels);
    });
  });

  it("T-LIFE-6 preserves text and reports incompatible types and unmapped labels separately", async () => {
    await setup(build, async (options) => {
      const report = await runTransition(options);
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
      const item = (id: string) =>
        report.items.find((i) => i.id === id && i.reason !== "history")!;
      expect(item("lookalike").reason).toBe("incompatible");
      expect(item("integer").reason).toBe("incompatible");
      expect(item("secret").reason).toBe("unmapped-label");
      expect(item("nolabel").status).toBe("carried");
      const rows: Record<string, unknown>[] = inspect(
        options.target,
        report.spaces[0].created!.space,
        decoder,
      ).relations.flatMap((r) => r.rows);
      const values = (id: string) =>
        Object.values(
          rows.find((r) => r.id === item(id).targetId)!.fields as Record<
            string,
            unknown
          >,
        );
      expect(values("z-board")).toContain(title);
      expect(values("text")).toContain("9223372036854775807");
      expect(values("a-post")).toContainEqual({
        ref: item("z-board").targetId,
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
        const note = current.rows.find((r) => r.id === "note")!;
        note.document = {
          ...note.document!,
          value: { name: "Pat", text: "Changed" },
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
        expect(result.unchecked).toEqual([]);
        expect(result.differences).toEqual([{
          file: "board.sqlite",
          id: "a-post",
          field: "author",
          expected: "Changed",
          actual: "Lee",
        }, {
          file: "board.sqlite",
          id: "note",
          field: "note",
          expected: "matching name and text",
          actual: "missing",
        }, {
          file: "board.sqlite",
          id: "notes",
          field: "visibility",
          expected: "only matching notes",
          actual: "unexpected notes",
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

  it("T-LIFE-23 leaves only genesis memberships when the CLI has closed input", async () => {
    await setup(build, async (options) => {
      const { source, target, spaces, authority, controls } = options;
      const config = join(dirname(target), "inventory.json");
      const key = join(dirname(target), "transition.seed");
      Deno.writeTextFileSync(
        config,
        JSON.stringify({ spaces, authority, controls }),
      );
      Deno.writeFileSync(key, crypto.getRandomValues(new Uint8Array(32)), {
        mode: 0o600,
      });
      const result = await new Deno.Command(Deno.execPath(), {
        args: [
          "run",
          "-A",
          "--frozen",
          "--config",
          fromFileUrl(new URL("../../../deno.jsonc", import.meta.url)),
          new URL("../cli.ts", import.meta.url).href,
          "--source",
          source,
          "--target",
          target,
          "--config",
          config,
          "--identity",
          key,
          "--carry",
          "topics",
        ],
        stdin: "null",
      }).output();
      const log = new TextDecoder().decode(result.stderr);
      expect(result.code, log).toBe(1);
      expect(log).toContain("Membership review canceled");
      const reviewed = JSON.parse(
        log.slice(log.indexOf("[\n  {"), log.indexOf("Grant these roles")),
      );
      expect(reviewed).toHaveLength(3);
      for (const { space } of reviewed) {
        const stored = inspect(target, parseDid(space)!.toHex(), decoder);
        expect(stored.memberChanges.map((c) => c.cause)).toEqual(["Genesis"]);
      }
      expect(() => Deno.statSync(join(target, "open.json"))).toThrow(
        Deno.errors.NotFound,
      );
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
          fromFileUrl(config),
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
              visible(await readView(client, index.created!.space, listing), 1)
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
