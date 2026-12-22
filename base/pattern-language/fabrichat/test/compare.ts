/** Checks native compiler output and installs each emitted bundle in dependency order. */

import { expect } from "@std/expect";
import { dirname, join } from "@std/path";

import type { PlanLock } from "../../test/plan/lock.ts";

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

type Facts = {
  handlers: Record<string, { bound: boolean }>;
  memberSends: number;
  memberViews: number;

  /** Each policy's writers as clauses of alternatives of parameters. */
  policies: Record<string, { authorizedWriters: unknown[][] | null }>;

  verbs: number[];
};

/** Reads one plan with the compiler's `plan_facts` example. */
async function readFacts(path: string): Promise<Facts> {
  const { success, stdout, stderr } = await new Deno.Command("cargo", {
    args: [
      "run",
      "--quiet",
      "--locked",
      "--offline",
      "-p",
      "commonfabric-core-compiler",
      "--example",
      "plan_facts",
      "--",
      path,
    ],
    cwd: join(here, "../../../runtime/core"),
  }).output();
  if (!success) throw new Error(decoder.decode(stderr));
  return JSON.parse(decoder.decode(stdout))[0];
}

// A verified text hole can still be the wrong lowering for a member view.
async function inspect(entry: string, path: string, dir: string) {
  const plan = await readFacts(path);
  console.log({ views: plan.memberViews, sends: plan.memberSends });
  if (entry === "main.tsx") {
    expect(plan.memberViews).toBe(3);
    expect(plan.memberSends).toBe(1);
    expect(plan.verbs).toEqual([]);
    const handlers = Object.values(plan.handlers);
    expect(handlers.every((h) => h.bound)).toBe(true);
    const lock: PlanLock = JSON.parse(
      await Deno.readTextFile(join(dir, "root.lock")),
    );
    const text = "entry#FabriChat.bodies.text:";
    const policy = plan.policies[
      lock.policies.active[text + "authorizedWriters"]
    ];
    const clauses = policy.authorizedWriters!;
    expect(clauses).toHaveLength(1);
    const [writers] = clauses;
    expect(writers).toHaveLength(2);
    for (const name of ["submit", "obliterate"]) {
      expect(writers).toContainEqual([
        lock.handlers.active["rows.tsx#" + name],
      ]);
    }
    expect(plan.policies).toHaveProperty(
      String(lock.policies.active[text + "authorship"]),
    );
    console.log("Bound handlers", handlers.length, "body writers", writers);
  }
}

const refusals = new Map([
  [
    "probes/availability.tsx",
    "[PLAN-14] Unsupported value type `Available`",
  ],
  ["probes/flow.tsx", "[D18] write to publicCount"],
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
      await inspect(entry, join(dir, manifest.root.plan), dir);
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
