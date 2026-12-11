/** Compare the authored fixture handlers with the portable evaluator and stored effects. */
import { assert, assertEquals } from "@std/assert";
import ts from "typescript";

type Mark = { liked: boolean; issuer: string };
type Put = (id: string, mark: Pick<Mark, "liked">) => void;
type Handler = (state: { marks: { putKey: Put } }) => (
  event: { id: string },
) => void;
type Case = {
  request: { actor: { id: string }; args: { id: string } };
  declaration: string;
  expected: Mark;
  native: string;
};

const [wasmPath] = Deno.args;
assert(wasmPath);
const url = new URL(
  "../../../row-patterns/samples/poll-option-controls.child.tsx",
  import.meta.url,
);
const source = ts.transpileModule(await Deno.readTextFile(url), {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    jsx: ts.JsxEmit.React,
    target: ts.ScriptTarget.ESNext,
  },
}).outputText;
const handlers: Record<string, Handler> = {};
// Evaluate only the checked-in fixture, with authoring callbacks supplied by
// the oracle. The child renderer stays unmounted for this state comparison.
new Function("require", "exports", source)((specifier: string) => {
  if (specifier === "@commonfabric/pattern-language") {
    return {
      handler:
        (callback: (event: { id: string }, state: unknown) => void) =>
        (state: unknown) =>
        (event: { id: string }) => callback(event, state),
    };
  }
  assertEquals(specifier, "@commonfabric/pattern-language/prototype");
  return { childPattern: () => undefined };
}, handlers);

const { instance } = await WebAssembly.instantiate(
  await Deno.readFile(wasmPath),
);
const { alloc, dealloc, evaluate, memory } = instance.exports as unknown as {
  alloc(length: number): number;
  dealloc(pointer: number, length: number): void;
  evaluate(pointer: number, length: number): bigint;
  memory: WebAssembly.Memory;
};
const encoder = new TextEncoder();
const decoder = new TextDecoder();
const cases = await new Response(Deno.stdin.readable).json() as Case[];
for (const { request, declaration, expected, native } of cases) {
  const writes: [string, Mark][] = [];
  handlers[declaration]({
    marks: {
      putKey: (key, mark) =>
        writes.push([
          key,
          { ...mark, issuer: request.actor.id },
        ]),
    },
  })(request.args);
  assertEquals(writes, [[request.args.id, expected]]);
  const input = encoder.encode(JSON.stringify(request));
  const pointer = alloc(input.length);
  assert(pointer);
  new Uint8Array(memory.buffer, pointer, input.length).set(input);
  const packed = evaluate(pointer, input.length);
  assert(packed);
  const start = Number(BigInt.asUintN(32, packed >> 32n));
  const length = Number(BigInt.asUintN(32, packed));
  const output = decoder.decode(new Uint8Array(memory.buffer, start, length));
  dealloc(start, length);
  assertEquals(output, native);
}
console.log("Authored handlers, native/Wasm replies and persisted marks agree");
