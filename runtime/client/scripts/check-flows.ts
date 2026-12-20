/** Reports flow counts for each executable verified by the native compiler. */

import { fromFileUrl, join } from "@std/path";

const root = fromFileUrl(new URL("../../../", import.meta.url));
const entries = new Map([
  ["lunch-poll", ["base/pattern-language/survey/lunch-poll/main.tsx"]],
  ["topics", [
    "base/pattern-language/survey/topics/main.ts",
    "base/pattern-language/survey/topics/ui.tsx",
  ]],
  ["fabrichat", ["patterns/system/fabrichat/main.tsx"]],
  ["home", ["patterns/system/home/main.tsx"]],
]);

/** Compiles one entry with all imports and reads the verified manifest. */
async function checkFlows(entry: string) {
  const output = await Deno.makeTempDir();
  try {
    const result = await new Deno.Command("cargo", {
      cwd: join(root, "runtime/core"),
      args: [
        "run",
        "--quiet",
        "--locked",
        "--bin",
        "commonfabric-compiler",
        "--",
        "--compile",
        join(root, entry),
        "--root",
        root,
        "--out-dir",
        output,
      ],
      stderr: "inherit",
    }).output();
    if (!result.success) throw new Error("Native flow check failed");
    const manifest = JSON.parse(
      await Deno.readTextFile(join(output, "manifest.json")),
    );
    for (const plan of [...manifest.links, manifest.root]) {
      console.log(entry, plan.root, plan.flows, "flows", plan.planHash);
    }
  } finally {
    await Deno.remove(output, { recursive: true });
  }
}

for (const name of Deno.args.length ? Deno.args : entries.keys()) {
  const files = entries.get(name);
  if (!files) throw new Error("Expected lunch-poll, topics, fabrichat or home");
  for (const file of files) await checkFlows(file);
}
