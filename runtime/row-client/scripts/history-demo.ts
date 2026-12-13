/**
 * Runs a disposable signed directory with a pre-seeded ballot.
 * Start with `deno run -A --frozen runtime/row-client/scripts/history-demo.ts`.
 */

import { parseArgs } from "@std/cli/parse-args";
import { join } from "@std/path";

import { createSpace, instantiate } from "../integration/directory.ts";
import { run, withServer } from "../integration/browser.ts";
import { RowDriver } from "../src/driver/mod.ts";
import { SigningKey } from "../src/identity/mod.ts";
import { spaceArguments } from "../src/protocol/mod.ts";

const source = `
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";

type Poll = { ballots: Default<{choice:string}[],[]> };
const tacos = handler<{},Poll>((_,s)=>{s.ballots.push({choice:"Tacos"});});
const ramen = handler<{},Poll>((_,s)=>{s.ballots.push({choice:"Ramen"});});
const pizza = handler<{},Poll>((_,s)=>{s.ballots.push({choice:"Pizza"});});

export const LunchPoll = pattern((s:PatternState<Poll>)=>({
  votes:s.ballots.map((b)=>b.choice),
  Tacos:tacos(s), Ramen:ramen(s), Pizza:pizza(s)
}));
`;

/** Compiles the fixture and seeds it through ordinary exported verbs. */
async function seed(driver: RowDriver) {
  const entry = "main.tsx";
  const { result } = await driver.save(
    { entry, modules: new Map([[entry, new TextEncoder().encode(source)]]) },
    "init",
    undefined,
    {
      condition: { kind: "first" },
      clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
    },
  );
  if (result.kind !== "accepted" || result.outcome.kind !== "committed") {
    throw new Error(
      result.kind === "rejected"
        ? JSON.stringify(result.diagnostics)
        : result.kind,
    );
  }
  const { lineage } = JSON.parse(new TextDecoder().decode(result.lock));
  const instance = await instantiate(driver, lineage, false);
  const description = await driver.describe(instance);
  const view = description.exports.find((e) =>
    e.kind !== "verb" && e.name === "votes"
  );
  if (!view) throw new Error("Missing ballot view");
  for (const name of ["Tacos", "Pizza", "Tacos", "Ramen"]) {
    const verb = description.exports.find((e) =>
      e.kind === "verb" && e.name === name
    );
    if (!verb) throw new Error("Missing ballot action");
    const reply = await driver.call(verb.id, spaceArguments(new Map()), {
      instance,
      planHash: description.planHash,
    });
    if (reply.kind !== "committed") {
      throw new Error("Seed failed " + reply.kind);
    }
  }
  return { instance, view: view.id };
}

/** Builds the native server with the workspace lock and locates its binary. */
async function binary() {
  const output = await run("cargo", [
    "build",
    "--locked",
    "--bin",
    "commonfabric-row-server",
    "--message-format=json-render-diagnostics",
  ], new URL("../../core/", import.meta.url));
  for (const line of output.trim().split("\n")) {
    const artifact = JSON.parse(line);
    if (
      artifact.target?.name === "commonfabric-row-server" &&
      typeof artifact.executable === "string"
    ) return artifact.executable;
  }
  throw new Error("Missing directory server");
}

/** Owns the database, signed deployment, and independent main reader. */
export async function withHistoryDemo(
  visit: (
    demo: { url: URL; reader: RowDriver; instance: string; view: number },
  ) => Promise<void>,
  { port = 0, devOrigin }: { port?: number; devOrigin?: string } = {},
) {
  const dir = await Deno.makeTempDir({ prefix: "row-history-" });
  try {
    const server = await binary();
    const signing = crypto.getRandomValues(new Uint8Array(32));
    const identity = new SigningKey(signing).did;
    const owner = crypto.getRandomValues(new Uint8Array(32));
    const key = new SigningKey(owner);
    const assets = join(dir, "public");
    await Deno.mkdir(assets);
    await Deno.writeFile(join(dir, "seed"), signing, { mode: 0o600 });
    await Deno.writeTextFile(
      join(dir, "creation.json"),
      JSON.stringify({ creators: { [key.did]: 1 } }),
    );
    const config = join(dir, "server.json");
    await Deno.writeTextFile(
      config,
      JSON.stringify({
        listen: "127.0.0.1:" + port,
        server: identity,
        dev_origins: devOrigin ? [devOrigin] : [],
        static_dir: assets,
        data_dir: dir,
      }),
    );
    await run(Deno.execPath(), [
      "bundle",
      "--frozen",
      "--platform",
      "browser",
      "runtime/shell/src/row/history-demo.ts",
      "-o",
      join(assets, "main.js"),
    ]);
    await Deno.writeTextFile(
      join(assets, "index.html"),
      `<!doctype html><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="referrer" content="no-referrer"><link rel="icon" href="data:,">
<title>Lunch Poll · Space history</title>
<style>
body{background:#f4f6f8;color:#192e33;font:16px system-ui;margin:6vh auto;padding:0 18px;max-width:850px}
main{margin:24px 0;padding:clamp(18px,5vw,42px);border-radius:22px;background:white}
main button{border:1px solid #acc8c4;color:#116059;border-radius:32px;background:#f2fbf8;padding:12px 20px;font:inherit;cursor:pointer;margin:4px}
main button:hover{background:#d4f1e7}ol{padding:0;display:grid;gap:6px;counter-reset:row}
li{display:block;padding:12px;border-bottom:1px solid #edf0f0}li:before{counter-increment:row;content:counter(row,decimal-leading-zero);color:#6a8287;margin-right:16px;font-size:13px}
</style><header></header><main><h1>Lunch Poll</h1><p>Where should we eat?</p><section></section></main>
<script type="module" src="/main.js"></script>`,
    );
    await withServer(
      server,
      ["--compile-mode", "in-process", config],
      async (host) => {
        const url = new URL("http://" + host);
        const { space } = await createSpace(url.origin, identity, key);
        const reader = await RowDriver.connectDirectory(
          url.origin,
          key,
          identity,
          space,
        );
        try {
          const target = await seed(reader);
          // Only the disposable owner link carries the development signer.
          url.hash = new URLSearchParams({
            identity,
            space,
            owner: owner.toHex(),
            instance: target.instance,
            view: String(target.view),
          }).toString();
          await visit({ url, reader, ...target });
        } finally {
          await reader.close();
        }
      },
      { CF_ROW_SIGNING_SEED_FILE: join(dir, "seed") },
    );
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

if (import.meta.main) {
  const args = parseArgs(Deno.args, { string: ["port", "dev-origin"] });
  const port = Number(args.port ?? 0);
  if (!Number.isInteger(port) || port < 0 || port > 65535) {
    throw new Error("Invalid port");
  }
  const devOrigin = args["dev-origin"];
  await withHistoryDemo(async ({ url }) => {
    const link = devOrigin ? new URL(url.hash, devOrigin) : url;
    const stop = Promise.withResolvers<void>();
    const close = () => stop.resolve();
    Deno.addSignalListener("SIGINT", close);
    Deno.addSignalListener("SIGTERM", close);
    console.log(
      "Private owner link (expires when this process stops)\n" + link.href,
    );
    await stop.promise;
    Deno.removeSignalListener("SIGINT", close);
    Deno.removeSignalListener("SIGTERM", close);
  }, { port, devOrigin });
}
