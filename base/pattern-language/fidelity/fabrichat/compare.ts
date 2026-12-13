/** Runs both front ends and installs each emitted bundle in dependency order. */

import { basename, dirname, join } from "@std/path";
import {
  compilePatternSource,
  decodeExecutablePlan,
  loadFlowDecider,
} from "@commonfabric/pattern-compiler";

const here = import.meta.dirname!;
const work = join(here, ".work");
const decoder = new TextDecoder();
const kernel = join(
  work,
  "target/wasm32-unknown-unknown/release/commonfabric_core_wasm.wasm",
);

const flowDecider = await loadFlowDecider(await Deno.readFile(kernel));

async function verify(frames: string[]) {
  const child = new Deno.Command(
    join(work, "verify"),
    { stdout: "piped", stdin: "piped", stderr: "piped" },
  ).spawn();
  const input = child.stdin.getWriter();
  await input.write(new TextEncoder().encode(frames.join("\n") + "\n"));
  await input.close();
  const result = await child.output();
  if (result.success && result.stderr.length) {
    console.log(decoder.decode(result.stderr).trim());
  }
  console.log(
    "verify_plan",
    result.success
      ? "PASS " + decoder.decode(result.stdout).trim()
      : decoder.decode(result.stderr).trim(),
  );
  return result.success;
}

// A verified text hole can still be the wrong lowering for a member view.
function occurrences(value: unknown, variant: string): number {
  if (!value || typeof value !== "object" || value instanceof Uint8Array) {
    return 0;
  }
  const children = value instanceof Map
    ? [...value.values()]
    : Object.values(value);
  return Number(Reflect.get(value, "variant") === variant) +
    children.reduce(
      (sum: number, child: unknown) => sum + occurrences(child, variant),
      0,
    );
}

function inspect(entry: string, bytes: Uint8Array, native: boolean) {
  const plan = decodeExecutablePlan(bytes);
  const views = occurrences(plan.templates, "MemberView");
  const sends = occurrences(plan.functions, "SendMember");
  console.log({ views, sends });
  if (native && entry === "main.tsx") {
    const policies = [...plan.policies.values()].filter((p) =>
      p.authorizedWriters !== undefined
    );
    const writers = new Set(
      policies.flatMap((p) =>
        Array.from(p.authorizedWriters!.clauses).flatMap((c) =>
          Array.from(c.alternatives).flatMap((a) =>
            a.parameters.map((v) => v.variant === "Int" ? v.value : undefined)
          )
        )
      ),
    );
    console.log("Writer policies", policies.length, writers);
    if (
      views !== 3 || sends !== 1 || policies.length !== 4 ||
      writers.size !== 2 || writers.has(undefined)
    ) {
      throw new Error("Missing chat contract");
    }
  }
}

async function compare(entry: string) {
  console.log("\n" + entry);
  const path = join(here, entry);
  const dir = await Deno.makeTempDir({ dir: work });
  try {
    const rust = await new Deno.Command(
      join(work, "target/debug/commonfabric-compiler"),
      { args: ["--compile", path, "--out-dir", dir] },
    ).output();
    if (!rust.success) console.log(decoder.decode(rust.stderr).trim());
    else {
      const manifest = JSON.parse(
        await Deno.readTextFile(join(dir, "manifest.json")),
      );
      const plans = [...manifest.links, manifest.root];
      console.log("Rust", plans.map((p) => [p.root, p.flows, p.planHash]));
      inspect(entry, Deno.readFileSync(join(dir, manifest.root.plan)), true);
      const verified = await verify(
        plans.map((p) =>
          p.planHash + Deno.readFileSync(join(dir, p.plan)).toHex()
        ),
      );
      if (entry === "main.tsx" && !verified) {
        throw new Error("Chat verification failed");
      }
    }
    if (entry === "main.tsx" && !rust.success) {
      throw new Error("Chat compilation failed");
    }
    const files: Record<string, string> = {};
    const collect = (name: string) => {
      if (name in files) return;
      const source = Deno.readTextFileSync(join(dirname(path), name));
      files[name] = source;
      for (const match of source.matchAll(/from ["']\.\/([\w-]+\.tsx?)["']/g)) {
        collect(match[1]);
      }
    };
    collect(basename(path));
    for (const checked of [false, true]) {
      const result = compilePatternSource(
        files,
        basename(path),
        checked ? { flowDecider } : {},
      );
      console.log(checked ? "TS + D18" : "TS", result.accepted);
      for (const d of result.diagnostics.slice(0, 6)) {
        console.log(d.file, d.start.line, d.start.column, d.rule, d.message);
      }
      if (!result.accepted) {
        if (!checked) continue;
        return;
      }
      const plans = [...result.children.values(), result];
      console.log(
        plans.map(
          (p) => [
            p.name,
            p.planHash.toHex(),
            Object.fromEntries(
              Object.entries(Object.groupBy(p.flows, (f) => f.verdict)).map((
                [name, rows],
              ) => [name, rows.length]),
            ),
          ],
        ),
      );
      inspect(entry, result.planBytes, false);
      await verify(plans.map((p) => p.planHash.toHex() + p.planBytes.toHex()));
    }
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}
for (const entry of Deno.args) await compare(entry);
