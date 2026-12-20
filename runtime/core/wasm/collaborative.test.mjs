/** Compares the production submit ABI with CodeMirror's mapping in both directions. */

// deno-lint-ignore no-external-import -- Use the workspace CodeMirror pin as an independent oracle.
import { ChangeSet, Text } from "npm:@codemirror/state@6.7.1";
import { assertEquals as deepStrictEqual } from "@std/assert";

const { instance: { exports: wasm } } = await WebAssembly.instantiate(
  await Deno.readFile(Deno.args[0]),
);

function map(length, a, b, offsets) {
  const bytes = [67, 82, 65, 66, 1, ...Array(8).fill(255)];
  const word = (n) =>
    bytes.push(n & 255, (n >>> 8) & 255, (n >>> 16) & 255, n >>> 24);
  word(length);
  for (const edits of [a, b]) {
    word(edits.length);
    for (const { from, to, insert } of edits) {
      word(from);
      word(to);
      word(insert.length);
      for (let i = 0; i < insert.length; i++) {
        const unit = insert.charCodeAt(i);
        bytes.push(unit & 255, unit >>> 8);
      }
    }
  }
  word(offsets.length);
  for (const n of offsets) {
    word(n);
    bytes.push(0);
  }
  const ptr = wasm.alloc(bytes.length);
  new Uint8Array(wasm.memory.buffer, ptr, bytes.length).set(bytes);
  const reply = wasm.submit(ptr, bytes.length);
  const start = Number(reply >> 32n), size = Number(reply & 0xffffffffn);
  const data = new DataView(wasm.memory.buffer, start, size);
  deepStrictEqual(data.getUint8(5), 0);
  let i = 6;
  const read = () => {
    i += 4;
    return data.getUint32(i - 4, true);
  };
  const list = (f) => Array.from({ length: read() }, f);
  const change = () => {
    const from = read(), to = read();
    const insert = list(() => {
      i += 2;
      return String.fromCharCode(data.getUint16(i - 2, true));
    }).join("");
    return { from, to, insert };
  };
  const result = [list(change), list(change), list(read)];
  deepStrictEqual(i, size);
  wasm.dealloc(start, size);
  return result;
}

let seed = 23;
const rand = (n) => ((seed = Math.imul(1664525, seed) + 1013904223 >>> 8) % n);
function edits(n) {
  const changes = [];
  for (let i = 0; i < 3; i++) {
    const from = rand(n + 1);
    const to = from + rand(n - from + 1);
    if (!changes.some((c) => c.from < to && c.to > from)) {
      changes.push({ from, to, insert: ["", "az", "😀", "b"][rand(4)] });
    }
  }
  return changes.sort((x, y) => x.from - y.from || x.to - y.to);
}
for (let i = 0; i < 50000; i++) {
  const n = rand(16);
  const a = edits(n), b = edits(n);
  const doc = Text.of(["0123456789abcde".slice(0, n)]);
  const left = ChangeSet.of(a, n), right = ChangeSet.of(b, n);
  const [remote, local] = map(n, a, b, []);
  const expected = left.map(right, true).apply(right.apply(doc)).toString();
  deepStrictEqual(
    ChangeSet.of(remote, right.newLength).apply(right.apply(doc)).toString(),
    expected,
    JSON.stringify({ a, b, remote }),
  );
  deepStrictEqual(
    ChangeSet.of(local, left.newLength).apply(left.apply(doc)).toString(),
    expected,
    JSON.stringify({ a, b, local }),
  );
}
deepStrictEqual(
  map(5, [{ from: 1, to: 3, insert: "!" }], [], [0, 1, 2, 3, 5])[2],
  [0, 1, 1, 2, 4],
);

// Each author sees a different prefix. Rebase the submitted changes across
// every missed commit, keeping the reference history independent of WASM.
for (let round = 0; round < 500; round++) {
  const documents = [Text.of(["abcdef"])];
  const clients = Array(3).fill(documents[0]);
  const heads = [0, 0, 0], history = [];
  for (let i = 0; i < 40; i++) {
    const author = rand(3);
    const base = heads[author] + rand(i - heads[author] + 1);
    const n = documents[base].length;
    let submitted = edits(n), reference = ChangeSet.of(submitted, n);
    for (let v = base; v < i; v++) {
      submitted =
        map(documents[v].length, history[v].changes, submitted, [])[1];
      reference = reference.map(history[v].reference);
    }
    history.push({ changes: submitted, reference });
    heads[author] = i + 1;
    const doc = reference.apply(documents[i]);
    documents.push(doc);
    for (let j = 0; j < 3; j++) {
      clients[j] = ChangeSet.of(submitted, clients[j].length).apply(clients[j]);
      deepStrictEqual(
        clients[j].toString(),
        doc.toString(),
        JSON.stringify({ round, i, base }),
      );
    }
  }
}
