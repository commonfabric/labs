/**
 * Compiles patterns with a newer compiler and lists the plans that an older
 * verifier refuses. A tab that stays open while the program changes has the
 * older verifier in its browser module, and refuses a page whose plan has a
 * form that it does not know.
 *
 *   deno run -A older_verifier.ts OLD NEW BASE OUT
 *
 * OLD and NEW are the programs `commonfabric-compiler` of the two versions.
 * The current folder is the checkout of the newer version. It compiles the
 * entries of the pattern tree, and each source with a pattern in the files
 * that the checkout changes since BASE, also where a Rust test holds it as a
 * raw string. OUT is a folder for the plans. Ends with status 1 if the older
 * verifier refuses a plan that the newer one accepts.
 */

import { dirname, join } from "node:path";

const [older, newer, base, out] = Deno.args;
if (!older || !newer || !base || !out) {
  throw new Error("older_verifier.ts OLD NEW BASE OUT");
}
const root = Deno.cwd();
const { rowEntries } = await import(
  `file://${root}/tasks/check-row-patterns.ts`
);

interface Entry {
  file: string;
  args: string[];
  lock?: string;
}

async function run(command: string, args: string[]) {
  const { success, stdout, stderr } = await new Deno.Command(command, {
    args,
    stdin: "null",
  }).output();
  const text = (bytes: Uint8Array) => new TextDecoder().decode(bytes);
  return { success, stdout: text(stdout), stderr: text(stderr).trim() };
}

async function lines(args: string[]) {
  const result = await run("git", args);
  return result.stdout.split("\n").filter(Boolean);
}

/** What the verifier of this compiler refuses about the plans in `dir`. */
async function refusals(compiler: string, dir: string): Promise<string[]> {
  const result = await run(compiler, ["--compare", dir, dir]);
  if (!result.success) return [result.stderr.slice(0, 600)];
  const { refused } = JSON.parse(result.stdout);
  return refused.map((it: { plan: string; reason: string }) =>
    `${it.plan}: ${it.reason}`
  );
}

/** The names that a module can import from the pattern language. */
const exported = new Set<string>();
for (
  const file of await lines([
    "ls-files",
    "base/pattern-language/*.ts",
    ":!*.test.ts",
  ])
) {
  const text = await Deno.readTextFile(file);
  for (
    const [, name] of text.matchAll(
      /export (?:declare )?(?:abstract )?(?:function|const|type|interface|class|namespace) (\w+)/g,
    )
  ) exported.add(name);
}

/** Adds the import of the names that the source uses, if it has none. */
function withImports(source: string): string {
  if (source.includes("@commonfabric/pattern-language")) return source;
  const used = [...exported].filter((name) =>
    new RegExp(`(?<![\\w.])${name}\\b`).test(source) &&
    !new RegExp(`(?:const|function|interface|type) ${name}\\b`).test(source)
  );
  const names = used.join(", ");
  return `import { ${names} } from "@commonfabric/pattern-language";\n${source}`;
}

const entries: Entry[] = (await rowEntries(root)).entries;
const own = new Set<string>();
const found: Entry[] = [];
for (
  const file of await lines([
    "diff",
    "--name-only",
    "--diff-filter=d",
    `${base}...HEAD`,
  ])
) {
  if (!/\.(rs|tsx?)$/.test(file)) continue;
  const text = await Deno.readTextFile(file);
  const sources = file.endsWith(".rs")
    ? [...text.matchAll(/r(#*)"([^]*?)"\1/g)].map(([, , source]) => source)
    : [text];
  for (const source of sources) {
    if (!/export default pattern\b/.test(source) || own.has(source)) continue;
    own.add(source);
    const path = join(out, "sources", `${own.size}`, "main.tsx");
    await Deno.mkdir(dirname(path), { recursive: true });
    await Deno.writeTextFile(path, withImports(source));
    found.push({
      file: `${file} (source ${own.size})`,
      args: ["--compile", path],
    });
  }
}

let checked = 0;
let count = 0;
const refused: string[] = [];
const failures: string[] = [];
async function check(entry: Entry) {
  const dir = join(out, "plans", `${count++}`);
  const args = [...entry.args, "--out-dir", dir];
  if (entry.lock !== undefined) args.push("--check-lock", entry.lock);
  const compiled = await run(newer, args);
  if (!compiled.success) {
    failures.push(`${entry.file}: ${compiled.stderr.split("\n")[0]}`);
    return;
  }
  checked++;
  const reasons = await refusals(older, dir);
  if (reasons.length === 0) return;
  if ((await refusals(newer, dir)).length > 0) {
    failures.push(`${entry.file}: the newer verifier refuses it too`);
    return;
  }
  for (const reason of reasons) refused.push(`${entry.file}: ${reason}`);
}
const pending = [...entries, ...found].values();
await Promise.all(Array.from({ length: 4 }, async () => {
  for (const entry of pending) await check(entry);
}));

console.log(
  `${entries.length} entries of the pattern tree and ${found.length} sources ` +
    `of changed files. ${checked} compiled, and the older verifier refuses ` +
    `${refused.length} plans.`,
);
for (const line of refused.sort()) console.log(`REFUSED ${line}`);
const isOwn = (line: string) => line.includes("(source ");
for (const line of failures) {
  if (!isOwn(line)) console.log(`NOT CHECKED ${line}`);
}
const alone = failures.filter(isOwn);
if (alone.length > 0) {
  console.log(
    `NOT CHECKED ${alone.length} sources that do not compile alone, such as:`,
  );
  for (const line of alone.slice(0, 8)) console.log(`  ${line.slice(0, 260)}`);
}
Deno.exit(refused.length > 0 ? 1 : 0);
