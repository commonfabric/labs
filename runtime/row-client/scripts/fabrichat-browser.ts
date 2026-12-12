/**
 * Runs the unmodified survey on the local row server. Use --serve --port 8092
 * to leave the process attached, or --verify for two independent Chrome tabs.
 */

import { parseArgs } from "@std/cli/parse-args";
import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import { chromium, type Page } from "playwright-core";

import {
  type CompiledPattern,
  compilePatternSource,
} from "@commonfabric/pattern-compiler";

const root = fromFileUrl(new URL("../../../", import.meta.url));
const core = join(root, "runtime/core");

/**
 * Populates a fresh store before the server loads the sequenced image. The
 * installer reads numeric columns and typed fixture data on stdin. Only the
 * server owns the database once a listener opens.
 */
const installer = String.raw`
use commonfabric_core_ir::{
    identity::{Cause, Id, Partition, mint},
    plan::*,
};
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_server::auth::{did, random_key};
use commonfabric_core_store::{
    binding::{Row, Store},
    labels::LabelStore,
    schema::{RelationKey, Value},
};
use commonfabric_core_verify::verify_plan;
use serde_json::Value as Json;
use std::collections::BTreeMap;

fn fields(data: &Json, ids: &BTreeMap<String, [u8; 32]>, subject: &str) -> BTreeMap<u32, Value> {
    data.as_object()
        .unwrap()
        .iter()
        .map(|(key, v)| (key.parse().unwrap(), value(v, ids, subject)))
        .collect()
}

fn value(v: &Json, ids: &BTreeMap<String, [u8; 32]>, subject: &str) -> Value {
    match v {
        Json::String(s) => Value::text(&Text::from(s.as_str())),
        Json::Number(n) => Value::number(n.as_f64().unwrap()),
        Json::Bool(b) => Value::Bool(*b),
        Json::Array(a) => Value::Array(a.iter().map(|x| Some(value(x, ids, subject))).collect()),
        _ if v["principal"] == true => Value::Opaque(Text::from(subject).index_key().to_vec()),
        _ if v["ref"].is_string() => Value::Ref(ids[v["ref"].as_str().unwrap()]),
        _ if v["enum"].is_u64() => Value::Enum(v["enum"].as_u64().unwrap().try_into().unwrap()),
        _ if v["tag"].is_u64() => Value::Union(
            v["tag"].as_u64().unwrap().try_into().unwrap(),
            Some(Box::new(value(&v["payload"], ids, subject))),
        ),
        _ => Value::Record(fields(v, ids, subject)),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let request: Json = serde_json::from_reader(std::io::stdin())?;
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap();
    let plan = decode_executable(&std::fs::read(args.next().unwrap())?)?;
    verify_plan(&plan)?;
    for child in args {
        verify_plan(&decode_executable(&std::fs::read(child)?)?)?;
    }
    let mut db = Store::open(path)?;
    db.install_plan(&plan)?;
    let identity = db.space_identity()?;
    let lineage = plan.header.lineage;
    let owner = executable_hash(&plan)?.0;
    let subject = did(&random_key()?.verifying_key());
    let mut labels = LabelStore::open(&db)?;
    let private = labels.write(&mut db, |tx| {
        tx.intern_class(Label::default())?;
        tx.intern_class(Label {
            confidentiality: vec![vec![Atom::User(subject.clone())]],
            ..Default::default()
        })
    })?;
    let mut ids = BTreeMap::new();
    let mut rows = Vec::new();
    for (index, item) in request.as_array().unwrap().iter().enumerate() {
        let relation = RelationId(item["relation"].as_u64().unwrap().try_into()?);
        let key = RelationKey { lineage, relation };
        let mut site = lineage.0;
        site[..4].copy_from_slice(&relation.0.to_le_bytes());
        let state = mint(
            &identity,
            &Cause::State {
                owner: Id::from_bytes(owner),
                site: SiteId(site),
                partition: Partition::Space,
            },
        );
        let ordinal = index as u64;
        let mut id = state;
        let mut occurrence = None;
        if item["singleton"] != true {
            id = mint(
                &identity,
                &Cause::Occurrence {
                    collection: state,
                    ingress: 0,
                    ordinal,
                },
            );
            occurrence = Some(ordinal.to_be_bytes().to_vec());
        }
        if let Some(name) = item["id"].as_str() {
            assert!(ids.insert(name.to_owned(), *id.as_bytes()).is_none());
        }
        let class = if item["private"] == true { private } else { 0 };
        let fields = fields(&item["fields"], &ids, &subject);
        let mut row = Row {
            id: *id.as_bytes(),
            partition: 0,
            owner,
            issuer: None,
            expiry: None,
            version: 0,
            occurrence,
            labels: Default::default(),
            reference_labels: Default::default(),
            field_labels: fields.keys().map(|&f| (f, class)).collect(),
            fields,
            visibility: db.indexes(key)?.into_iter().map(|i| (i, class)).collect(),
        };
        row.labels.existence = class;
        rows.push((key, row));
    }
    labels.write(&mut db, |tx| {
        for (key, row) in &rows {
            tx.upsert_row(*key, row)?;
        }
        Ok(())
    })?;
    println!("{subject}");
    Ok(())
}
`;

/** Fixture values named by the source fields in the compiler lock. */
export interface SeedRow {
  /** A state scope or a collection path relative to the root pattern. */
  relation: string;
  /** A fixture-local handle for subsequent references. */
  id?: string;
  /** Whether membership and values carry the owner's user label. */
  private?: boolean;
  /** Payload using the compiled record and union layouts. */
  fields: Record<string, unknown>;
}

/** Runs a build step and propagates a failed exit status. */
async function run(cmd: string, args: string[], input?: string) {
  const child = new Deno.Command(cmd, {
    args,
    cwd: core,
    stdin: input === undefined ? "null" : "piped",
    stdout: "piped",
    stderr: "inherit",
  }).spawn();
  if (input !== undefined) {
    const writer = child.stdin.getWriter();
    await writer.write(new TextEncoder().encode(input));
    await writer.close();
  }
  const output = await child.output();
  if (!output.success) {
    throw new Error("Build or installation failed in " + cmd);
  }
  return new TextDecoder().decode(output.stdout).trim();
}

/** Builds the unchanged server and links the offline loader against the same crates. */
async function build(dir: string) {
  const output = await run("cargo", [
    "build",
    "--locked",
    "--message-format=json-render-diagnostics",
    "-p",
    "commonfabric-core-server",
  ]);
  const args = ["--edition=2024", "-o", join(dir, "seed"), "-"];
  let server = "";
  for (const line of output.split("\n")) {
    const artifact = JSON.parse(line);
    const name = artifact.target?.name;
    if (name === "commonfabric-row-server" && artifact.executable) {
      server = artifact.executable;
    }
    if (
      [
        "commonfabric_core_ir",
        "commonfabric_core_store",
        "commonfabric_core_server",
        "commonfabric_core_kernel",
        "commonfabric_core_verify",
        "serde_json",
      ].includes(name)
    ) {
      const lib = artifact.filenames.find((path: string) =>
        path.endsWith(".rlib")
      );
      if (lib) args.push("--extern", name + "=" + lib);
    }
  }
  if (!server) throw new Error("Missing row server.");
  args.push("-L", "dependency=" + join(server, "../deps"));
  await run("rustc", args, installer);
  const assets = join(dir, "public");
  await Deno.mkdir(assets);
  await run("bash", [
    "wasm/build-browser.sh",
    join(assets, "commonfabric_core_wasm.wasm"),
  ]);
  await run(Deno.execPath(), [
    "bundle",
    "--platform",
    "browser",
    join(root, "runtime/row-client/demo/main.ts"),
    "-o",
    join(assets, "main.js"),
  ]);
  await Deno.writeTextFile(
    join(assets, "index.html"),
    '<!doctype html><meta charset=utf-8><title>Row client</title><link rel="icon" href="data:,"><main id="app"></main><script type=module src="/main.js"></script>',
  );
  return { server, assets };
}

/** Resolves only the installed entry's singleton columns in a shared lock. */
export function bindings({ lock, name, plan }: CompiledPattern) {
  const inputs: number[][] = [];
  for (const [path, id] of Object.entries(lock.relations.active)) {
    const relation = plan.relations.get(id);
    if (!relation || path !== "entry#" + name + "/" + relation.scope.variant) {
      continue;
    }
    for (const [key, field] of Object.entries(lock.fields[id].active)) {
      for (const kind of ["state", "input"]) {
        const input = lock.exports.active[kind + ":entry#" + name + "." + key];
        if (plan.inputs.has(input)) inputs.push([input, id, field]);
      }
    }
  }
  return inputs;
}

/** Installs the verified entry and keeps fixture values out of public assets. */
async function install(
  dir: string,
  survey: string,
  rows: SeedRow[],
  port: number,
) {
  const entry = join(root, "base/pattern-language/survey", survey, "main.tsx");
  const compiled = compilePatternSource({
    [entry]: await Deno.readTextFile(entry),
  }, entry);
  if (!compiled.accepted) throw new Error(JSON.stringify(compiled.diagnostics));
  const { lock, name } = compiled;
  const plans = [];
  for (const artifact of [compiled, ...compiled.children.values()]) {
    const path = join(dir, artifact.planHash.toHex() + ".plan");
    await Deno.writeFile(path, artifact.planBytes);
    plans.push(path);
  }
  const data = rows.map((row) => {
    const singleton = row.relation.startsWith("/");
    const key = "entry#" + name + (singleton ? "" : ".") + row.relation;
    const relation = lock.relations.active[key];
    const fields: Record<number, unknown> = {};
    for (const [name, value] of Object.entries(row.fields)) {
      const field = lock.fields[relation].active[name];
      if (field === undefined) throw new Error("Unknown field " + name);
      fields[field] = value;
    }
    return {
      ...row,
      relation,
      singleton,
      fields,
    };
  });
  const { server, assets } = await build(dir);
  const database = join(dir, "space.sqlite");
  const owner = await run(
    join(dir, "seed"),
    [database, ...plans],
    JSON.stringify(data),
  );
  console.log(name, compiled.planHash.toHex(), {
    verified: plans.length,
    seeded: rows.length,
    handlers: compiled.plan.handlers.size,
    verbs: compiled.plan.interface.verbs.size,
  });
  const config = join(dir, "server.json");
  await Deno.writeTextFile(
    config,
    JSON.stringify({
      listen: "127.0.0.1:" + port,
      space: lock.lineage,
      database,
      static_dir: assets,
      principals: [owner],
      plans: [plans[0]],
      bootstrap: { inputs: bindings(compiled) },
    }),
  );
  return { server, config, owner, compiled };
}

/** Observations of two distinct authenticated browser sessions. */
export interface Sessions {
  /** Tabs in development signer order. */
  pages: Page[];
  /** Received socket frames in arrival order for each tab. */
  frames: Uint8Array[][];
  /** The subject of private fixture rows. */
  owner: string;
  /** Root plan and its child declarations. */
  compiled: CompiledPattern;
}

/** Checks a private string against the DOM, form values and binary deliveries. */
export async function absent(
  { pages, frames }: Sessions,
  index: number,
  secret: string,
) {
  const page = pages[index];
  expect(await page.locator("body").innerHTML()).not.toContain(secret);
  for (
    const value of await page.locator("input, textarea").evaluateAll((nodes) =>
      nodes.map((n) => Reflect.get(n, "value"))
    )
  ) {
    expect(value).not.toContain(secret);
  }
  const encodings = [
    new TextEncoder().encode(secret),
    new Uint8Array(Uint16Array.from(secret, (c) => c.charCodeAt(0)).buffer),
  ];
  for (const bytes of frames[index]) {
    for (const pattern of encodings) {
      for (
        let i = bytes.indexOf(pattern[0]);
        i >= 0;
        i = bytes.indexOf(pattern[0], i + 1)
      ) {
        if (pattern.every((byte, j) => byte === bytes[i + j])) {
          throw new Error("Private data in viewer " + index + " delivery.");
        }
      }
    }
  }
}

/** Requires a first delivery to each tab and propagates browser faults immediately. */
async function verify(
  origin: string,
  owner: string,
  compiled: CompiledPattern,
  exercise: (sessions: Sessions) => Promise<void>,
) {
  const browser = await chromium.launch({
    channel: "chrome",
    headless: true,
    args: ["--use-mock-keychain", "--password-store=basic"],
  });
  const frames: Uint8Array[][] = [[], []];
  const sockets = [0, 0];
  try {
    const pages = await Promise.all([browser.newPage(), browser.newPage()]);
    const failed = Promise.withResolvers<never>();
    const open = pages.map(async (page, i) => {
      page.setDefaultTimeout(12000);
      page.on("pageerror", failed.reject);
      page.on("console", (m) => {
        if (m.type() === "error") failed.reject(new Error(m.text()));
      });
      page.on("websocket", (socket) => {
        sockets[i]++;
        socket.on("socketerror", (e) => failed.reject(new Error(String(e))));
        socket.on(
          "close",
          () => failed.reject(new Error("Disconnected viewer " + i)),
        );
        socket.on("framereceived", ({ payload }) => {
          frames[i].push(
            typeof payload === "string"
              ? new TextEncoder().encode(payload)
              : payload,
          );
        });
      });
      await page.goto(origin + "/?viewer=" + i);
      await page.locator("#app > *").first().waitFor();
      return page.locator("select").inputValue();
    });
    const viewers = await Promise.race([Promise.all(open), failed.promise]);
    console.log({ viewers });
    expect(new Set(viewers).size).toBe(2);
    expect(sockets).toEqual([1, 1]);
    for (const received of frames) {
      expect(received.some((bytes) => bytes[5] === 4)).toBe(true);
    }
    await Promise.race([
      exercise({ pages, frames, owner, compiled }),
      failed.promise,
    ]);
    console.log("Chrome verification passed.");
  } finally {
    console.log({
      sockets,
      frames: frames.map((list) => list.map((b) => b.length)),
    });
    await browser.close();
  }
}

/** Runs either a persistent loopback demonstration or a disposable browser check. */
export async function launch(
  survey: string,
  defaultPort: number,
  rows: SeedRow[],
  exercise: (sessions: Sessions) => Promise<void>,
) {
  const args = parseArgs(Deno.args, {
    boolean: ["serve", "verify"],
    string: ["port"],
  });
  const port = Number(args.port ?? (args.serve ? defaultPort : 0));
  if (
    args.serve && args.verify || args._.length || !Number.isInteger(port) ||
    port < 0 || port > 65535
  ) {
    throw new Error("Choose --verify or --serve [--port PORT].");
  }
  const dir = await Deno.makeTempDir();
  try {
    const { server, config, owner, compiled } = await install(
      dir,
      survey,
      rows,
      port,
    );
    if (args.serve && rows.some((row) => row.private)) {
      console.log(
        "The fixture owner is a separate principal. Both generated development identities are visitors.",
      );
    }
    const child = new Deno.Command(server, {
      args: ["--dev-principals", "2", config],
      stderr: "piped",
    }).spawn();
    const ready = Promise.withResolvers<string>();
    let log = "";
    const drain = child.stderr.pipeThrough(new TextDecoderStream()).pipeTo(
      new WritableStream({
        write(chunk) {
          console.error(chunk.trimEnd());
          if (!log.includes("\n") || !log.includes("listening on")) {
            log += chunk;
          }
          const address = log.match(/listening on (127\.0\.0\.1:\d+)\n/);
          if (address) ready.resolve("http://" + address[1]);
        },
        close() {
          ready.reject(new Error(log || "No listener."));
        },
      }),
    );
    let exited = false;
    const status = child.status.then((result) => {
      exited = true;
      return result;
    });
    const stop = () => {
      if (exited) return;
      try {
        child.kill("SIGTERM");
      } catch (error) {
        if (!(error instanceof Deno.errors.NotFound)) throw error;
      }
    };
    Deno.addSignalListener("SIGINT", stop);
    Deno.addSignalListener("SIGTERM", stop);
    try {
      const origin = await ready.promise;
      console.log(origin + "/?viewer=0", origin + "/?viewer=1");
      if (args.serve) {
        const result = await status;
        if (
          !result.success && result.signal !== "SIGTERM" &&
          result.signal !== "SIGINT"
        ) {
          throw new Error("Row server exited.");
        }
      } else await verify(origin, owner, compiled, exercise);
    } finally {
      Deno.removeSignalListener("SIGINT", stop);
      Deno.removeSignalListener("SIGTERM", stop);
      stop();
      await Promise.all([status, drain]);
    }
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

const title = "Garden club";
const quote = "The first seedlings are ready.";
const reply = "Meet by the greenhouse.";
const thread = "Saturday planting";

/** Places the quoted message outside the first conversation window. */
function room(): SeedRow[] {
  const message = (
    id: string,
    text: string,
    sentAt: number,
    reply?: object,
  ) => ({
    relation: "messages",
    id,
    fields: {
      sentAt,
      body: { tag: 3, payload: { 0: "text", 1: text } },
      reactions: [],
      reply,
    },
  });
  return [
    { relation: "/PerSpace", fields: { title, kind: { enum: 1 } } },
    message("quote", quote, 1),
    ...Array.from(
      { length: 29 },
      (_, i) => message("m" + i, "Garden notes " + (i + 1), i + 2),
    ),
    message("root", "When do we plant?", 31, {
      tag: 1,
      payload: { 0: { ref: "quote" }, 1: "main" },
    }),
    message("reply", reply, 32, {
      tag: 0,
      payload: { 1: { ref: "root" }, 2: { enum: 1 } },
    }),
    { relation: "titles", fields: { root: { ref: "root" }, text: thread } },
  ];
}

/** Checks the conversation window, expansion and independent draft state. */
async function exercise(sessions: Sessions) {
  const [alice, bob] = sessions.pages;
  for (const page of sessions.pages) {
    await page.getByRole("heading", { name: title }).waitFor();
    expect(await page.getByText("Open thread", { exact: true }).count()).toBe(
      30,
    );
    expect(await page.getByText(reply).count()).toBe(0);
  }
  const button = (page: Page, name: string) =>
    page.getByRole("button", { name, exact: true });
  const articles = await Promise.all(
    sessions.pages.map((page) => page.locator("article").count()),
  );
  await button(alice, "Show earlier messages").click();
  await button(alice, "Open thread").nth(30).waitFor();
  const windows = await Promise.all(
    sessions.pages.map((page) => button(page, "Open thread").count()),
  );
  console.log({ initialWindows: [30, 30], windows, initialArticles: articles });
  expect(windows).toEqual([31, 30]);
  if (articles.some((count) => count !== 30)) {
    throw new Error(
      "Expected 30 rendered message articles per viewer. The application slots are empty.",
    );
  }
  const before = sessions.frames[1].length;
  await button(alice, "Show quote").click();
  await alice.locator("blockquote").getByText(quote).waitFor();
  await button(bob, "Show quote").waitFor();
  expect(await bob.locator("blockquote").count()).toBe(0);
  await button(alice, "Hide quote").click();
  await alice.locator("blockquote").waitFor({ state: "detached" });
  expect(sessions.frames[1].length).toBe(before);
  await absent(sessions, 1, quote);
  await button(alice, "Open thread").last().click();
  await alice.locator("aside").getByText(thread).waitFor();
  await alice.locator("aside").getByText(reply).waitFor();
  expect(await bob.locator("aside").count()).toBe(0);
  const draft = (page: Page) =>
    page.locator('cf-textarea[aria-label="Conversation draft"] textarea');
  for (const page of sessions.pages) await button(page, "Show draft").click();
  const secret = "Draft " + crypto.randomUUID();
  await draft(alice).fill(secret);
  await button(alice, "Hide draft").click();
  await button(alice, "Show draft").click();
  expect(await draft(alice).inputValue()).toBe(secret);
  expect(await draft(bob).inputValue()).toBe("");
  await absent(sessions, 1, secret);
  await alice.locator("article").filter({ hasText: quote }).first().waitFor();
  expect(await bob.locator("article").count()).toBe(30);
}
if (import.meta.main) await launch("fabrichat", 8092, room(), exercise);
