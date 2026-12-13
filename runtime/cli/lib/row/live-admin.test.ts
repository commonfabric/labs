/** Runs separate `cf row` processes against a native signed space directory. */

import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import {
  decodeSpaceMessage,
  encodeSpaceMessage,
  genesisSigningBytes,
} from "@commonfabric/row-client/protocol";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { describe, it } from "@commonfabric/test-support/test";

import { receive } from "../../../row-client/conformance/matrix.ts";
import { withServer } from "../../../row-client/integration/browser.ts";
import { buildFixture } from "../../../row-client/scripts/native-fixture.ts";
import {
  authenticateSocket,
  sessionSocket,
} from "../../../row-client/src/host/transport.ts";
import { parseDid, SigningKey } from "../../../row-client/src/identity/mod.ts";
import { rowAddress, rowName } from "./address.ts";
import { openCliRowSession } from "./client.ts";
import { EventJournal } from "./journal.ts";
import { prepareCall } from "./operations.ts";

const root = fromFileUrl(new URL("../../../../", import.meta.url));
const decoder = new TextDecoder();
const lineage = "01".repeat(32);

/** Creates a space whose designated root is the native driver's add plan. */
async function createSpace(
  origin: string,
  deployment: Awaited<ReturnType<typeof configureDirectory>>,
) {
  const { dir, identity, key } = deployment;
  const signer = new SigningKey();
  const genesis = {
    space: parseDid(signer.did)!.toHex(),
    firstOwner: parseDid(key.did)!.toHex(),
    root: lineage,
    createdAtMs: BigInt(Date.now()),
  };
  const socket = await sessionSocket(origin, identity);
  const closed = Promise.withResolvers<void>();
  socket.addEventListener("close", () => closed.resolve(), { once: true });
  try {
    await authenticateSocket(socket, { identity, key });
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
      throw new Error("Directory refused signed space creation");
    }
    expect(reply.result.space).toBe(genesis.space);
    return {
      cli: commands(dir, origin),
      dir,
      origin,
      identity,
      key,
      space: "cf://" + new URL(origin).host + "/" + signer.did,
      instance: reply.result.spaceInstance,
    };
  } finally {
    socket.close();
    await closed.promise;
  }
}

/** Configures a private directory with one creator and an ephemeral listener. */
async function configureDirectory(dir: string) {
  const { fixture, server } = await buildFixture(
    dir,
    join(root, "runtime/core/server/tests/driver.rs"),
  );
  const installed = await new Deno.Command(fixture, { cwd: dir }).output();
  expect(installed.success, decoder.decode(installed.stderr)).toBe(true);
  const plan = sha256(await Deno.readFile(join(dir, "root.plan"))).toHex();

  async function seed(name: string) {
    const bytes = crypto.getRandomValues(new Uint8Array(32));
    await Deno.writeFile(join(dir, name), bytes, { mode: 0o600 });
    return new SigningKey(bytes);
  }

  const identity = (await seed("server.seed")).did;
  const key = await seed("owner.seed");
  await Deno.mkdir(join(dir, "public"));
  await Deno.writeTextFile(
    join(dir, "creation.json"),
    JSON.stringify({
      creators: { [key.did]: 1 },
      plans: ["root.plan"],
    }),
  );
  const config = join(dir, "directory.json");
  await Deno.writeTextFile(
    config,
    JSON.stringify({
      listen: "127.0.0.1:0",
      server: identity,
      principals: [key.did],
      static_dir: join(dir, "public"),
      spaces: [],
      plans_dir: dir,
    }),
  );
  return { dir, server, config, identity, key, plan };
}

/** Checks the process status before parsing a single command's JSON output. */
function commands(dir: string, origin: string) {
  return async (status: number, ...args: string[]) => {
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
        join(dir, "owner.seed"),
        "--api-url",
        origin,
        "--journal-dir",
        join(dir, "journal"),
      ],
    });
    const text = decoder.decode(output.stdout);
    expect(
      output.code,
      args.join(" ") + "\n" + decoder.decode(output.stderr) + text,
    ).toBe(status);
    return JSON.parse(text);
  };
}

/** Simulates an interruption between a durable commit and journal cleanup. */
async function checkReplay(
  operator: Awaited<ReturnType<typeof createSpace>>,
  canonical: string,
) {
  const { dir, origin, identity, key, cli, space } = operator;
  const app = space + "/~root";
  const verb = app + "/add";
  const first = await cli(0, "call", verb, '{"0":7}');
  expect(first.kind).toBe("committed");
  expect(first.address).toBe(canonical + "/add");
  expect(first.journalId).toMatch(/^[0-9a-f]{32}$/);
  expect(first.clientEventId).toBe(first.journalId);
  const read = await cli(0, "read", app);
  expect(read.positions.space).toBe(first.positions.space);
  expect(read.positions.generation).toBe(first.generation);
  expect(first.result.value.address).toBe(first.minted[0].address);
  // The fixture groups by field 0 and counts writes in field 1.
  expect(read.rows).toMatchObject([{
    fields: {
      "0": { kind: "int", value: "7" },
      "1": { kind: "int", value: "1" },
    },
  }]);
  expect(await cli(0, "journal")).toEqual([]);

  const base = rowAddress(space);
  const journal = new EventJournal(join(dir, "journal"));
  const session = await openCliRowSession(origin, key, identity);
  let original;
  let listed: unknown;
  try {
    const entry = await prepareCall(
      session,
      rowAddress(verb),
      { "0": 7 },
      journal,
    );
    const id = entry.clientEventIdHex;
    expect(id).not.toBe(first.journalId);
    listed = await cli(0, "journal");
    expect(listed).toEqual([{
      journalId: id,
      target: first.address,
      principal: key.did,
      createdAtMs: entry.createdAtMs,
      origin,
    }]);
    const pending = await journal.recoverJournalEntry(id);
    expect(pending).toEqual(entry);
    expect(await cli(0, "read", app)).toEqual(read);

    // Lose the receipt after commit, before local settlement.
    original = await session.invoke(
      Uint8Array.fromHex(pending.wireHex),
      id,
    );
    if (original.kind !== "committed") throw new Error(original.kind);
    expect(original.clientEventId).toBe(id);
  } finally {
    await session.close();
  }

  const id = original.clientEventId;
  expect(await cli(0, "journal")).toEqual(listed);
  const committed = await cli(0, "read", app);
  expect(committed.positions.space).toBe(
    String(original.positions.space),
  );
  expect(committed.rows).toMatchObject([{
    address: read.rows[0].address,
    fields: { "0": { value: "7" }, "1": { value: "2" } },
  }]);
  const replay = await cli(0, "call", "--retry", id);
  expect(replay).toMatchObject({
    kind: "committed",
    journalId: id,
    clientEventId: id,
    positions: { space: String(original.positions.space) },
    minted: [{ address: rowName(base, original.minted[0].id) }],
  });
  expect(await cli(0, "read", app)).toEqual(committed);
  expect(await cli(0, "journal")).toEqual([]);
}

/** Checks that only a save installs the bundle and its generated lock. */
async function checkSource(
  dir: string,
  cli: ReturnType<typeof commands>,
  space: string,
) {
  const entry = "main.tsx";
  const modules = {
    [entry]:
      `import { pattern, type PatternState } from "@commonfabric/pattern-language";
import type { State } from "./state.ts";
export const App = pattern((s: PatternState<State>) => ({ title: s.title }));
`,
    "state.ts": "// Café\r\nexport type State = { title: string };\r\n",
  };
  const bundle = join(dir, "bundle.json");
  await Deno.writeTextFile(bundle, JSON.stringify({ entry, modules }));
  const lineages = space + "/~space/lineages";
  const prior = await cli(0, "read", lineages);
  const checked = await cli(0, "save", space, bundle, "--check");
  expect(checked.kind).toBe("checked");
  expect(await cli(0, "read", lineages)).toEqual(prior);
  const saved = await cli(0, "save", space, bundle);
  expect(saved.kind).toBe("accepted");
  expect(saved.outcome).toMatchObject({
    kind: "committed",
    result: {
      kind: "value",
      value: { kind: "bytes", value: saved.planHash },
    },
  });
  expect(saved.lock).toMatch(/^(?:[0-9a-f]{2})+$/);
  const installed = await cli(0, "read", lineages);
  expect(installed.rows).toContainEqual(expect.objectContaining({
    fields: expect.objectContaining({
      planHash: { kind: "bytes", value: saved.planHash },
      hasBundle: { kind: "bool", value: true },
    }),
  }));
  const fetched = await cli(0, "source", space, saved.planHash);
  expect(fetched.kind).toBe("found");
  expect(fetched.planHash).toBe(saved.planHash);
  expect(fetched.entry).toBe(entry);
  expect(fetched.modules).toEqual(modules);
  expect(fetched.lock).toBe(saved.lock);
}

describe("live-admin", () => {
  it("resolves the owner's exports, recovers an interrupted call once and retrieves installed source", async () => {
    const dir = await Deno.makeTempDir();
    try {
      const deployment = await configureDirectory(dir);
      const { server, config, plan } = deployment;
      const args = ["--compile-mode", "in-process", config];
      await withServer(server, args, async (host) => {
        const operator = await createSpace("http://" + host, deployment);
        const { space, instance, cli } = operator;
        const base = rowAddress(space);
        const admin = space + "/~space";
        const app = space + "/~root";
        expect(await cli(0, "resolve", space)).toMatchObject({
          kind: "found",
          canonical: space,
          target: { kind: "space" },
        });
        const reserved = await cli(0, "resolve", admin);
        expect(reserved).toMatchObject({
          kind: "found",
          canonical: rowName(base, instance),
          entity: instance,
          target: { kind: "instance" },
        });
        const resolved = await cli(0, "resolve", app);
        expect(resolved.entity).not.toBe(instance);
        expect(resolved).toMatchObject({
          kind: "found",
          canonical: rowName(base, resolved.entity),
          target: { kind: "instance", lineage, plan },
        });
        const me = await cli(0, "read", admin + "/me");
        expect(me.rows).toMatchObject([{
          address: reserved.canonical,
          fields: {
            role: { kind: "enum", value: 3 },
            fromOwnEntry: { kind: "bool", value: true },
          },
        }]);
        const owner = await cli(0, "describe", admin);
        expect(owner.address).toBe(reserved.canonical);
        expect(owner.exports).toEqual(expect.arrayContaining([
          expect.objectContaining({ kind: "view", name: "members" }),
          expect.objectContaining({ kind: "view", name: "lineages" }),
          expect.objectContaining({
            kind: "verb",
            name: "invite",
            callable: "atCommit",
            requirements: ["owner", "review"],
          }),
        ]));
        const description = await cli(0, "describe", app);
        expect(description.address).toBe(resolved.canonical);
        expect(description.exports).toHaveLength(2);
        expect(description.exports).toEqual(expect.arrayContaining([
          expect.objectContaining({ kind: "view", name: "[UI]" }),
          expect.objectContaining({
            kind: "verb",
            name: "add",
            callable: "meets",
            requirements: ["writer"],
          }),
        ]));
        await checkReplay(operator, resolved.canonical);

        // The last owner cannot leave. Revocation requires signed review.
        expect(await cli(26, "call", admin + "/leave")).toMatchObject({
          kind: "refused",
          reason: { class: "guard" },
        });
        expect(await cli(27, "call", admin + "/revoke", '{"subject":[]}'))
          .toMatchObject({
            kind: "refused",
            reason: { class: "evidence" },
          });
        expect(await cli(0, "journal")).toEqual([]);

        await checkSource(dir, cli, space);
      }, { CF_ROW_SIGNING_SEED_FILE: join(dir, "server.seed") });
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
});
