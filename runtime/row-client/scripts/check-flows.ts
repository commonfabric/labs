/** Compiles survey modules with the WebAssembly flow decision and native plan verifier. */
import {
  compilePatternSource,
  loadFlowDecider,
} from "@commonfabric/pattern-compiler";

const core = new URL("../../core/", import.meta.url);

async function run(args: string[]) {
  const target = await Deno.makeTempDir();
  try {
    const build = await new Deno.Command("cargo", {
      cwd: core,
      args: [
        "build",
        "--quiet",
        "--locked",
        "--release",
        "--target-dir",
        target,
        "--target",
        "wasm32-unknown-unknown",
        "-p",
        "commonfabric-core-wasm",
      ],
      stderr: "inherit",
    }).output();
    if (!build.success) throw new Error("Kernel build failed.");
    const flowDecider = await loadFlowDecider(
      await Deno.readFile(
        target + "/wasm32-unknown-unknown/release/commonfabric_core_wasm.wasm",
      ),
    );
    for (
      const name of args.length
        ? args
        : ["lunch-poll", "topics", "fabrichat", "home"]
    ) {
      if (!["lunch-poll", "topics", "fabrichat", "home"].includes(name)) {
        throw new Error("Unknown survey " + name);
      }
      const entries = name === "topics" ? ["main.ts", "ui.tsx"] : ["main.tsx"];
      const counts = { Allowed: 0, Notice: 0, Refused: 0, DecideAtRuntime: 0 };
      for (const entry of entries) {
        const file = "/survey/" + name + "/" + entry;
        const source = await Deno.readTextFile(
          new URL("../../../base/pattern-language" + file, import.meta.url),
        );
        const result = compilePatternSource({ [file]: source }, file, {
          flowDecider,
        });
        if (!result.accepted) {
          throw new Error(JSON.stringify(result.diagnostics));
        }
        for (const artifact of [result, ...result.children.values()]) {
          const child = new Deno.Command("cargo", {
            cwd: core,
            args: [
              "run",
              "--quiet",
              "--locked",
              "--target-dir",
              target,
              "-p",
              "commonfabric-core-reference",
              "--example",
              "compiler-query-fixture",
            ],
            stdin: "piped",
            stdout: "null",
            stderr: "inherit",
          }).spawn();
          const writer = child.stdin.getWriter();
          await writer.write(
            new TextEncoder().encode(
              JSON.stringify({ plan: artifact.planBytes.toHex(), runs: [] }),
            ),
          );
          await writer.close();
          if (!(await child.status).success) {
            throw new Error("Verification failed for " + file);
          }
          for (const site of artifact.flows) counts[site.verdict]++;
          console.log(
            file,
            artifact.name,
            "verify_plan PASS",
            artifact.planHash.toHex(),
          );
        }
      }
      console.log(name, "accepted", counts);
    }
  } finally {
    await Deno.remove(target, { recursive: true });
  }
}
if (import.meta.main) await run(Deno.args);
