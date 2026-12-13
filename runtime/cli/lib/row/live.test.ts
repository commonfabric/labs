import { expect } from "@std/expect";
import { dirname, fromFileUrl, join } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import {
  formatAddress,
  parseAddressStrict,
} from "@commonfabric/row-client/address";
import type { Bytes, EventOutcome } from "@commonfabric/row-client/protocol";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { describe, it } from "@commonfabric/test-support/test";

import { buildFixture } from "../../../row-client/scripts/native-fixture.ts";
import { RowDriver } from "../../../row-client/src/driver/mod.ts";
import {
  didFromDigest,
  SigningKey,
} from "../../../row-client/src/identity/mod.ts";
import { rowAddress, rowName } from "./address.ts";
import { detectServerKind, openCliRowSession } from "./client.ts";
import { EventJournal } from "./journal.ts";
import { deliver, prepareCall } from "./operations.ts";

const root = fromFileUrl(new URL("../../../../", import.meta.url));
const space = "01".repeat(32);
const decoder = new TextDecoder();
const modules = {
  "main.tsx":
    `import {pattern, type PatternState, UI} from "@commonfabric/pattern-language";
import type { State } from "./state.ts";
export const App = pattern((s: PatternState<State>) => ({[UI]: <div>{s.items.map(item => <span>{item.title}</span>)}</div>}));`,
  "state.ts":
    'import type { Item } from "./title.ts";\nimport type { Default } from "@commonfabric/pattern-language";\nexport type State = {items:Default<Item[],[]>};\n',
  "title.ts": "export type Item = { title: string };\n",
};

/** Configures a second root so the saved plan can be requested under live demand. */
async function install(dir: string, server: string) {
  for (const [file, text] of Object.entries(modules)) {
    await Deno.writeTextFile(join(dir, file), text);
  }
  const compiled = await new Deno.Command(
    join(dirname(server), "commonfabric-compiler"),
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
  if (!compiled.success) throw new Error(decoder.decode(compiled.stderr));
  const lock = (await Deno.readFile(join(dir, "app.lock"))).toHex();
  await Deno.writeTextFile(
    join(dir, "bundle.json"),
    JSON.stringify({ entry: "main.tsx", modules, lock }),
  );
  return JSON.parse(await Deno.readTextFile(join(dir, "app", "manifest.json")))
    .root.planHash;
}

/** Binds an ephemeral loopback port and tears down the server on every exit. */
async function fixture(
  dir: string,
  run: (
    origin: string,
    serverDid: string,
    key: SigningKey,
    hash: string,
  ) => Promise<void>,
) {
  const { server, fixture } = await buildFixture(
    dir,
    join(root, "runtime/cli/lib/row/private-view.rs"),
  );
  expect((await new Deno.Command(fixture, { cwd: dir }).output()).success).toBe(
    true,
  );
  const hash = await install(dir, server);
  const seed = crypto.getRandomValues(new Uint8Array(32));
  const clientSeed = crypto.getRandomValues(new Uint8Array(32));
  const serverDid = new SigningKey(seed).did;
  const key = new SigningKey(clientSeed);
  const viewerSeed = crypto.getRandomValues(new Uint8Array(32));
  await Deno.writeFile(join(dir, "viewer"), viewerSeed, { mode: 0o600 });
  const file = join(dir, "server.seed");
  await Deno.writeFile(file, seed, { mode: 0o600 });
  await Deno.writeFile(join(dir, "key"), clientSeed, { mode: 0o600 });
  await Deno.mkdir(join(dir, "public"));
  const config = join(dir, "server.json");
  await Deno.writeTextFile(
    config,
    JSON.stringify({
      listen: "127.0.0.1:0",
      server: serverDid,
      principals: [key.did, new SigningKey(viewerSeed).did],
      pattern_owners: { [space]: key.did },
      static_dir: join(dir, "public"),
      database: join(dir, "space.sqlite"),
      space,
      plans: [join(dir, "root.plan"), join(dir, "app", "root.plan")],
    }),
  );
  const child = new Deno.Command(server, {
    env: { CF_ROW_SIGNING_SEED_FILE: file },
    args: ["--compile-mode", "in-process", config],
    stderr: "piped",
  }).spawn();
  const listening = Promise.withResolvers<string>();
  let log = "";
  const logs = child.stderr.pipeThrough(new TextDecoderStream()).pipeTo(
    new WritableStream({
      write(text) {
        log += text;
        const match = /Compiled-row server listening on (127\.0\.0\.1:\d+)\n/
          .exec(log);
        if (match) listening.resolve("http://" + match[1]);
      },
      close() {
        listening.reject(new Error(log));
      },
    }),
  );
  try {
    await run(await listening.promise, serverDid, key, hash);
  } catch (error) {
    console.error(log);
    throw error;
  } finally {
    stopServer(child);
    await Promise.all([child.status, logs]);
  }
}

function stopServer(child: Deno.ChildProcess) {
  try {
    child.kill("SIGTERM");
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
}

describe("live", () => {
  it("resolves, reads, replays interrupted writes and returns exact source bytes", async () => {
    const dir = await Deno.makeTempDir();
    try {
      await fixture(dir, async (origin, serverDid, key, hash) => {
        expect((await detectServerKind(origin)).kind).toBe("compiled-row");
        const driver = await RowDriver.connect(
          origin,
          key,
          serverDid,
          sha256(await Deno.readFile(join(dir, "root.plan"))).toHex(),
        );
        const bootstrap = driver.root;
        await driver.close();
        const address = rowAddress(formatAddress({
          authority: { host: "127.0.0.1", port: Number(new URL(origin).port) },
          space: didFromDigest(Uint8Array.fromHex(space)),
          entity: null,
          tokens: [],
        }));
        const spaceName = formatAddress(address);
        const state = join(dir, "journal");
        const cli = (status: number, ...args: string[]) =>
          runAs("key", status, ...args);
        async function runAs(
          identity: string,
          status: number,
          ...args: string[]
        ) {
          const output = await runDenoCommandWithTemporaryLock({
            root,
            args: (lock) => [
              "run",
              "--frozen",
              "--lock",
              lock,
              "--unstable-lazy-dynamic-imports",
              "-A",
              "runtime/cli/mod.ts",
              "row",
              ...args,
              "--json",
              "--identity",
              join(dir, identity),
              "--api-url",
              origin,
              "--journal-dir",
              state,
            ],
          });
          const text = decoder.decode(output.stdout);
          if (output.code !== status) {
            throw new Error(
              args[0] + " " + output.code + " " +
                decoder.decode(output.stderr) + text,
            );
          }
          return JSON.parse(text);
        }
        const instance = rowName(address, bootstrap.instanceId);
        const verb = rowName(address, bootstrap.instanceId, ["add"]);
        const lenient = instance.replace("cf:", "CF:") + "/";
        expect((await cli(0, "resolve", lenient)).canonical).toBe(instance);
        expect(
          (await cli(21, "resolve", rowName(address, "ff".repeat(32)))).kind,
        ).toBe("notFound");
        const description = await cli(0, "describe", lenient);
        expect(description.exports).toContainEqual(
          expect.objectContaining({
            kind: "verb",
            name: "add",
            callable: "meets",
          }),
        );
        expect((await cli(0, "source", instance)).kind).toBe("no-source");
        const before = await cli(0, "read", instance);
        const result = await cli(0, "call", verb, '{"0":7}');
        expect(result.kind).toBe("committed");
        expect(result.address).toBe(verb);
        expect(result.result.value.address).toBe(result.minted[0].address);
        parseAddressStrict(result.minted[0].address);
        expect(await cli(0, "journal")).toEqual([]);
        const after = await cli(
          0,
          "read",
          instance,
          "--limit",
          "1",
          "--fields",
          "0",
        );
        expect(after.rows).toHaveLength(1);
        expect(Object.keys(after.rows[0].fields)).toEqual(["0"]);
        expect(formatAddress(parseAddressStrict(after.rows[0].address))).toBe(
          after.rows[0].address,
        );
        expect(after.positions.space).toBe(result.positions.space);
        expect(after.positions.user).toBe(result.positions.user);
        expect(
          BigInt(after.positions.user) > BigInt(before.positions.user ?? 0),
        )
          .toBe(true);
        const privateView = await runAs("viewer", 0, "read", instance);
        expect(privateView.rows).toEqual([]);
        expect(privateView.hasMore).toBe(false);
        await expect(openCliRowSession(origin, new SigningKey())).rejects
          .toThrow("authentication");
        const otherSpace = { ...address, space: new SigningKey().did };
        expect(
          (await cli(21, "resolve", rowName(otherSpace, bootstrap.instanceId)))
            .kind,
        ).toBe("notFound");
        const journal = new EventJournal(state);
        const session = await openCliRowSession(origin, key);
        try {
          const entry = await prepareCall(session, rowAddress(verb), {
            "0": 42,
          }, journal);
          const id = entry.clientEventIdHex;
          const wire = Uint8Array.fromHex(
            (await journal.recoverJournalEntry(id)).wireHex,
          );
          const original = await session.invoke(wire, id);
          if (original.kind !== "committed") throw new Error(original.kind);
          await session.close();
          expect(await cli(0, "journal")).toContainEqual(
            expect.objectContaining({ journalId: id }),
          );
          const replay = await cli(0, "call", "--retry", id);
          expect(replay.journalId).toBe(id);
          expect(replay.positions.space).toBe(String(original.positions.space));
          expect(replay.positions.user).toBe(String(original.positions.user));
          expect(replay.minted[0].address).toBe(
            rowName(address, original.minted[0].id),
          );
          expect((await cli(0, "read", instance)).rows).toHaveLength(2);
          expect(await journal.listPendingJournalEntries()).toEqual([]);
        } finally {
          await session.close();
        }
        const fresh = await openCliRowSession(origin, key);
        try {
          const entry = await prepareCall(
            fresh,
            rowAddress(verb),
            { "0": 43 },
            journal,
          );
          await expect(deliver(fresh, new SigningKey(), journal, entry)).rejects
            .toThrow("binding mismatch");

          // Drop the first receipt at the transport boundary after the real
          // server has committed, before the command sees the outcome.
          let sent: string | undefined;
          let original: EventOutcome | undefined;
          const interrupted = {
            ...fresh,
            async invoke(wire: Bytes, id: string): Promise<never> {
              sent = (await journal.recoverJournalEntry(id)).wireHex;
              original = await fresh.invoke(wire, id);
              await fresh.close();
              throw new Error("Lost receipt");
            },
          };
          const replay = await deliver(interrupted, key, journal, entry);
          expect(sent).toBe(entry.wireHex);
          expect(original?.kind).toBe("committed");
          expect(replay.status).toBe(0);
          expect(replay.body).toMatchObject({
            journalId: entry.clientEventIdHex,
            positions: original?.kind === "committed"
              ? original.positions
              : undefined,
          });
          expect(await journal.listPendingJournalEntries()).toEqual([]);
        } finally {
          await fresh.close();
        }
        const restarted = await openCliRowSession(origin, key);
        try {
          const pending = await prepareCall(restarted, rowAddress(verb), {
            "0": 44,
          }, journal);
          // Simulate backpressure before admission and resume in a new process.
          const busy = await deliver(
            {
              ...restarted,
              invoke: (_wire, clientEventId) =>
                Promise.resolve({
                  kind: "busy",
                  clientEventId,
                  retryAfterMs: 1,
                }),
            },
            key,
            journal,
            pending,
          );
          expect(busy.status).toBe(11);
          expect(busy.body.journalId).toBe(pending.clientEventIdHex);
          expect(await journal.listPendingJournalEntries()).toEqual([pending]);
          await restarted.close();
          const recovered = await cli(0, "call", verb, '{"0":44}');
          expect(recovered.journalId).toBe(pending.clientEventIdHex);
          expect(recovered.kind).toBe("committed");
        } finally {
          await restarted.close();
        }
        const window = await cli(0, "read", instance, "--limit", "1");
        expect(window.rows).toHaveLength(1);
        expect(window.hasMore).toBe(true);
        expect((await cli(0, "source", spaceName, hash)).kind).toBe(
          "no-source",
        );
        const bundle = join(dir, "bundle.json");
        const prior = await cli(0, "read", instance);
        expect(prior.rows).toHaveLength(4);
        expect((await cli(0, "save", spaceName, bundle, "--check")).kind).toBe(
          "checked",
        );
        expect((await cli(0, "read", instance)).positions).toEqual(
          prior.positions,
        );
        expect((await cli(0, "source", spaceName, hash)).kind).toBe(
          "no-source",
        );
        const invalid = join(dir, "invalid.json");
        await Deno.writeTextFile(
          invalid,
          JSON.stringify({
            entry: "main.tsx",
            modules: { "main.tsx": "export {" },
          }),
        );
        const rejected = await cli(20, "save", spaceName, invalid, "--check");
        expect(rejected.kind).toBe("rejected");
        expect(rejected.diagnostics.length).toBeGreaterThan(0);
        const saved = await cli(0, "save", spaceName, bundle);
        expect(saved.planHash).toBe(hash);
        expect(saved.outcome.kind).toBe("committed");
        const fetched = await cli(0, "source", spaceName, saved.planHash);
        expect(fetched.modules).toEqual(modules);
        expect(fetched.lock).toBe(saved.lock);
      });
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
});
