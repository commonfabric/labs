/** Builds a browser bundle from a local entry with the native CLI. */

import { fromFileUrl, join, resolve } from "@std/path";

import { linkTool } from "./native-fixture.ts";

/** Numeric IDs indexed by their declaration names. */
type Namespace = { readonly active: Readonly<Record<string, number>> };

/** The native lock fields needed to bind bootstrap rows. */
export interface BrowserLock {
  /** Lineage shared by the root and its imports. */
  readonly lineage: string;

  /** Relation IDs for named bootstrap rows. */
  readonly relations: Namespace;

  /** Column IDs by relation. */
  readonly fields: Readonly<Record<string, Namespace>>;
}

/** An executable in the native compiler manifest. */
interface Artifact {
  /** Qualified declaration in the module lock. */
  root: string;
  /** Canonical executable digest. */
  planHash: string;
}

/** Per-executable bindings from the native verifier. */
interface Analysis {
  /** Templated view of the explicit UI export. */
  rootViewId: number | null;
  /** Import IDs paired with executable digests. */
  links: [number, number[]][];
  /** Input, relation and field IDs. */
  inputs: number[][];
  /** Singleton columns that require an explicit binding to override a wish. */
  wishes: [number, number][];
  /** Member input IDs paired with a default ordering field. */
  collections: [number, number][];
  /** Session fields eligible for local updates. */
  localEditors: number[][];
  /** Exact template endorsements for disposable deployments. */
  reviewedActions: {
    kind: "template";
    plan: string;
    verb: number;
    template: string;
    action: string;
    purpose: string;
    inputs: Record<string, string>;
  }[];
}

/** Writes the binary artifacts and canonical lock using the native codec. */
export async function compileRust(
  entry: string,
  output: string,
  sourceRoot?: string,
) {
  const dir = await Deno.makeTempDir();
  try {
    const adapter = join(dir, "editors");
    const compiler = await linkTool(
      fromFileUrl(new URL("./rust-compiler.rs", import.meta.url)),
      adapter,
      "commonfabric-compiler",
      [
        "--offline",
        "-p",
        "commonfabric-core-compiler",
        "--bin",
        "commonfabric-compiler",
      ],
    );
    // The CLI and the shell each own a manifest with a different schema.
    const result = await new Deno.Command(compiler, {
      args: [
        "--compile",
        resolve(entry),
        "--out-dir",
        dir,
        ...sourceRoot ? ["--root", resolve(sourceRoot)] : [],
      ],
      stderr: "inherit",
    }).output();
    if (!result.success) throw new Error("Native pattern compilation failed");
    const { root, links }: { root: Artifact; links: Artifact[] } = JSON.parse(
      await Deno.readTextFile(join(dir, "manifest.json")),
    );
    const artifacts = [...links, root];
    const names = new Map(
      artifacts.map((
        { planHash, root },
      ) => [planHash, root.replace(/^entry#/, "")]),
    );
    const child = new Deno.Command(adapter, {
      cwd: dir,
      args: [resolve(entry), ...sourceRoot ? [resolve(sourceRoot)] : []],
      stdin: "piped",
      stdout: "piped",
      stderr: "inherit",
    }).spawn();
    const writer = child.stdin.getWriter();
    const expected = artifacts.map((
      { root, planHash },
    ) => [root, Array.from(Uint8Array.fromHex(planHash))]);
    await writer.write(new TextEncoder().encode(JSON.stringify(expected)));
    await writer.close();
    const analysis = await child.output();
    if (!analysis.success) throw new Error("Native plan verification failed");
    const { metadata, source }: {
      metadata: Analysis[];
      source: { entry: string; modules: Record<string, string> };
    } = JSON.parse(
      new TextDecoder().decode(analysis.stdout),
    );
    if (links.length) {
      await Deno.mkdir(join(output, "plans"), { recursive: true });
    }
    // The CLI also compiles independent exports. Only the entry's import
    // graph belongs in the server descriptor for this installation.
    const reachable = new Set([root.planHash]);
    for (let i = artifacts.length - 1; i >= 0; i--) {
      if (!reachable.has(artifacts[i].planHash)) continue;
      for (const [, bytes] of metadata[i].links) {
        reachable.add(Uint8Array.from(bytes).toHex());
      }
    }
    const plans = [];
    const reviewedActions = [];
    for (const [index, artifact] of artifacts.entries()) {
      const hash = artifact.planHash;
      if (!reachable.has(hash)) continue;
      const source = artifact === root ? "root" : "link-" + index;
      const stem = artifact === root ? "instance" : "plans/" + hash;
      for (const suffix of [".plan", ".debug"]) {
        await Deno.copyFile(
          join(dir, source + suffix),
          join(output, stem + suffix),
        );
      }
      const { links, reviewedActions: actions, ...details } = metadata[index];
      for (const action of actions) reviewedActions.push(action);
      plans.push({
        name: names.get(hash)!,
        hash,
        file: stem + ".plan",
        ...details,
        links: links.map(([id, bytes]) => {
          const hash = Uint8Array.from(bytes).toHex();
          const target = names.get(hash);
          if (!target) throw new Error("Missing compiled dependency " + hash);
          return { id, target, hash };
        }),
      });
    }
    // The shell lists the root first and preserves library dependency order.
    plans.unshift(plans.pop()!);
    const lock: BrowserLock = JSON.parse(
      await Deno.readTextFile(join(dir, "root.lock")),
    );
    await Deno.copyFile(join(dir, "root.lock"), join(output, "instance.lock"));
    return { lock, plans, source, reviewedActions };
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}
