/** Checks native compiler output and installs each emitted bundle in dependency order. */

import { expect } from "@std/expect";
import { dirname, join } from "@std/path";

import { decodeExecutablePlan } from "@commonfabric/pattern-compiler/plan";

const here = dirname(import.meta.dirname!);
const work = join(here, ".work");
const decoder = new TextDecoder();
async function verify(frames: string[], args: string[]) {
  const child = new Deno.Command(
    join(work, "verify"),
    { args, stdout: "piped", stdin: "piped", stderr: "piped" },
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

function inspect(entry: string, bytes: Uint8Array, dir: string) {
  const plan = decodeExecutablePlan(bytes);
  const views = occurrences(plan.templates, "MemberView");
  const sends = occurrences(plan.functions, "SendMember");
  console.log({ views, sends });
  if (entry === "main.tsx") {
    expect(views).toBe(3);
    expect(sends).toBe(1);
    expect(plan.interface.verbs.size).toBe(0);
    expect([...plan.handlers.values()].every((h) => h.bound)).toBe(true);
    const lock = JSON.parse(Deno.readTextFileSync(join(dir, "root.lock")));
    const text = "entry#FabriChat.bodies.text:";
    const policy = plan.policies.get(
      lock.policies.active[text + "authorizedWriters"],
    );
    const clauses = Array.from(policy!.authorizedWriters!.clauses);
    expect(clauses).toHaveLength(1);
    const writers = Array.from(
      clauses[0].alternatives,
      (a) =>
        a.parameters.map((v) =>
          v.variant === "Int" ? Number(v.value) : undefined
        ),
    );
    expect(writers).toHaveLength(2);
    for (const name of ["submit", "obliterate"]) {
      expect(writers).toContainEqual([
        lock.handlers.active["rows.tsx#" + name],
      ]);
    }
    expect(plan.policies.has(lock.policies.active[text + "authorship"])).toBe(
      true,
    );
    console.log("Bound handlers", plan.handlers.size, "body writers", writers);
  }
}

const refusals = new Map([
  [
    "probes/availability.tsx",
    "[PLAN-14] unsupported value type Available(String)",
  ],
  ["probes/flow.tsx", "[D18] write to publicCount"],
  [
    "../../survey/fabrichat/main.tsx",
    "[Unresolved type] intersection requires records or rows",
  ],
]);

async function compare(entry: string) {
  console.log("\n" + entry);
  const path = join(here, entry);
  const dir = await Deno.makeTempDir({ dir: work });
  try {
    const rust = await new Deno.Command(
      join(work, "target/debug/commonfabric-compiler"),
      { args: ["--compile", path, "--out-dir", dir] },
    ).output();
    if (!rust.success) {
      const message = decoder.decode(rust.stderr).trim();
      console.log(message);
      const refusal = refusals.get(entry);
      if (!refusal || !message.includes(refusal)) throw new Error(message);
    } else {
      const manifest = JSON.parse(
        await Deno.readTextFile(join(dir, "manifest.json")),
      );
      const plans = [...manifest.links, manifest.root];
      console.log("Rust", plans.map((p) => [p.root, p.flows, p.planHash]));
      inspect(entry, Deno.readFileSync(join(dir, manifest.root.plan)), dir);
      const verified = await verify(
        plans.map((p) =>
          p.planHash + Deno.readFileSync(join(dir, p.plan)).toHex()
        ),
        plans.map((p) => p.root),
      );
      if (!verified) throw new Error("Verification failed for " + entry);
      if (entry === "probes/flow.tsx") throw new Error("Missing D18 refusal");
    }
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}
for (const entry of Deno.args) await compare(entry);
