/** Compares compiled fixtures with their own JavaScript under plain evaluation. */

import { assert, assertEquals } from "@std/assert";
import { fromFileUrl } from "@std/path";
import ts from "typescript";
import { compilePattern } from "../src/compile.ts";

const [executable, wasmPath] = Deno.args;
assert(
  executable && Deno.args.length <= 2,
  "Pass the native engine executable and optionally the WebAssembly build",
);

type CoreExports = {
  memory: WebAssembly.Memory;
  alloc(length: number): number;
  evaluate(pointer: number, length: number): bigint;
  dealloc(pointer: number, length: number): void;
};
const wasm = wasmPath
  ? (await WebAssembly.instantiate(await Deno.readFile(wasmPath))).instance
    .exports as unknown as CoreExports
  : undefined;

function wasmEvaluate(input: Uint8Array) {
  assert(wasm);
  const pointer = wasm.alloc(input.length);
  assert(pointer);
  new Uint8Array(wasm.memory.buffer, pointer, input.length).set(input);
  const packed = wasm.evaluate(pointer, input.length);
  assert(packed);
  const start = Number(BigInt.asUintN(32, packed >> 32n));
  const length = Number(BigInt.asUintN(32, packed));
  const result = new TextDecoder().decode(
    new Uint8Array(wasm.memory.buffer, start, length),
  );
  wasm.dealloc(start, length);
  return result;
}

type Row = { text: string; issuer: string };
type Rows = Record<string, Row>;
type Snapshot = Record<string, Rows>;
type Patch = { table: string; key: string; row: Row | null };
type Event = { text: string };
type PlainView = Record<string, number | ((event: Event) => void)>;
type PlainPattern = (
  state: Record<string, Row[]>,
  context: { viewer: string },
) => PlainView;
type Request = {
  op: "initialize" | "event" | "read";
  actor: { id: string; role: "owner" | "writer" };
  id?: string;
  event?: string;
  args?: Event;
};

async function plainPattern(fixture: URL) {
  const javascript = ts.transpileModule(await Deno.readTextFile(fixture), {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ESNext,
    },
    fileName: fromFileUrl(fixture),
  }).outputText;
  const authoring = {
    pattern: (body: PlainPattern) => body,
    handler:
      <Input, State>(body: (event: Input, state: State) => void) =>
      (state: State) =>
      (event: Input) => body(event, state),
  };
  const exports: { default?: PlainPattern } = {};
  // The test runs only its fixed, trusted fixtures. The compiler evaluates no source code.
  const load = new Function("require", "exports", javascript);
  load((specifier: string) => {
    assertEquals(specifier, "@commonfabric/pattern-language");
    return authoring;
  }, exports);
  assert(exports.default);
  return exports.default;
}

async function check(
  file: string,
  table: string,
  verb: string,
  scoped: boolean,
) {
  const fixture = new URL(`./fixtures/${file}.ts`, import.meta.url);
  const result = compilePattern(fromFileUrl(fixture));
  assert(result.ok, JSON.stringify(result));
  const plan = result.plan;
  const pattern = await plainPattern(fixture);
  const snapshot: Snapshot = {};

  async function native(request: Request) {
    const child = new Deno.Command(executable, {
      stdin: "piped",
      stdout: "piped",
    }).spawn();
    const finished = child.output();
    const stdin = child.stdin.getWriter();
    const payload = JSON.stringify({ plan, snapshot, ...request });
    const encoder = new TextEncoder();
    try {
      await stdin.write(encoder.encode(payload + "\n"));
    } finally {
      await stdin.close();
    }
    const output = await finished;
    assertEquals(output.code, 0);
    const serialized = new TextDecoder().decode(output.stdout).trimEnd();
    if (wasm) assertEquals(wasmEvaluate(encoder.encode(payload)), serialized);
    const reply = JSON.parse(serialized) as {
      ok: boolean;
      patches: Patch[];
      snapshot: Snapshot;
      view: Record<string, number>;
    };
    assert(reply.ok === true, JSON.stringify(reply));
    for (const { table, key, row } of reply.patches) {
      const rows = snapshot[table] ??= {};
      if (row === null) delete rows[key];
      else rows[key] = row;
    }
    return reply;
  }

  const plain: Row[] = [];
  const ordered = (rows: Row[]) =>
    rows.sort((a, b) => a.text.localeCompare(b.text));
  const visible = (viewer: string) =>
    plain.filter(({ issuer }) => !scoped || issuer === viewer);
  await native({
    op: "initialize",
    actor: { id: "fixture-owner", role: "owner" },
  });
  for (
    const [index, [id, text]] of [
      ["ada", "First message"],
      ["bea", "Second"],
      ["ada", ""],
      ["ada", "Third"],
    ].entries()
  ) {
    const rows = visible(id);
    rows.push = (...drafts) => {
      for (const { text } of drafts) plain.push({ text, issuer: id });
      return plain.length;
    };
    const handler = pattern({ [table]: rows }, { viewer: id })[verb];
    assert(typeof handler === "function");
    handler({ text });
    await native({
      op: "event",
      actor: { id, role: "writer" },
      id: `fixture-request-${index}`,
      event: verb,
      args: { text },
    });
    assertEquals(
      ordered(Object.values(snapshot[table] ?? {})),
      ordered([...plain]),
    );
    for (const viewer of ["ada", "bea", "cy"]) {
      const expected = pattern({ [table]: visible(viewer) }, { viewer });
      const reply = await native({
        op: "read",
        actor: { id: viewer, role: "writer" },
      });
      assertEquals(
        reply.view,
        Object.fromEntries(
          Object.entries(expected).filter(([, field]) =>
            typeof field !== "function"
          ),
        ),
      );
      assertEquals(
        ordered(Object.values(reply.snapshot[table] ?? {})),
        ordered(visible(viewer)),
      );
    }
  }
  console.log(`${file}: compiled and plain evaluation agree for three viewers`);
}

await check("public-message-count", "messages", "send", false);
await check("private-drafts", "drafts", "save", true);
