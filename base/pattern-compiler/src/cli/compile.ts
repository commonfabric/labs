/** Compiles a local pattern module and writes its executable and optional attachments. */

import ts from "typescript";

import { basename, dirname, extname, resolve } from "@std/path";

import {
  compilePatternSource,
  parsePlanLock,
  serializePlanLock,
} from "../mod.ts";

const usage =
  "Usage: compile <entry.ts|entry.tsx> [--lock FILE] [--init-lock [FILE] | --update-lock [FILE]] [--out-plan FILE] [--out-debug FILE] [--out-lock FILE]";
const flags = new Set(["--lock", "--out-plan", "--out-debug", "--out-lock"]);

function parse(args: readonly string[]) {
  let entry: string | undefined;
  const options = new Map<string, string>();
  for (let i = 0; i < args.length; i++) {
    const argument = args[i];
    if (!argument.startsWith("-") && !entry) {
      entry = resolve(argument);
      continue;
    }
    if (argument === "--init-lock" || argument === "--update-lock") {
      if (options.has("--init-lock") || options.has("--update-lock")) {
        throw new Error(usage);
      }
      const path = args[i + 1];
      if (entry && path && !path.startsWith("-")) {
        if (options.has("--lock")) throw new Error(usage);
        options.set("--lock", resolve(path));
        i++;
      }
      options.set(argument, "true");
      continue;
    }
    const value = args[i + 1];
    if (
      !flags.has(argument) || options.has(argument) || !value ||
      value.startsWith("--")
    ) {
      throw new Error(usage);
    }
    options.set(argument, resolve(value));
    i++;
  }
  if (!entry || ![".ts", ".tsx"].includes(extname(entry))) {
    throw new Error(usage);
  }
  return { entry, options };
}

function readModules(entry: string): Readonly<Record<string, string>> {
  const files = new Map<string, string>();
  const visit = (path: string, source: string): void => {
    files.set(path, source);
    for (const { fileName } of ts.preProcessFile(source, true).importedFiles) {
      if (!fileName.startsWith(".")) continue;
      const base = resolve(dirname(path), fileName);
      for (
        const candidate of [
          base,
          base + ".ts",
          base + ".tsx",
          base + "/index.ts",
          base + "/index.tsx",
        ]
      ) {
        if (files.has(candidate)) break;
        try {
          if (!Deno.statSync(candidate).isFile) continue;
          visit(candidate, Deno.readTextFileSync(candidate));
          break;
        } catch (error) {
          if (!(error instanceof Deno.errors.NotFound)) throw error;
        }
      }
    }
  };
  visit(entry, Deno.readTextFileSync(entry));
  return Object.fromEntries(files);
}

/** Compiles a durable entry, publishing its manifest after the frames. */
export function main(args: readonly string[]): number {
  if (args.length === 1 && args[0] === "--help") {
    console.log(usage);
    return 0;
  }
  const { entry, options } = parse(args);
  const init = options.has("--init-lock");
  const update = options.has("--update-lock");
  const outLock = options.get("--out-lock");
  const lockPath = options.get("--lock") ?? outLock ?? entry + ".plan.lock";
  if (outLock && lockPath !== outLock) {
    throw new Error("Use a single durable lock path.");
  }
  const outPlan = options.get("--out-plan") ??
    entry.slice(0, -extname(entry).length) + ".plan";
  const outDebug = options.get("--out-debug");
  const files = readModules(entry);
  let lock;
  try {
    const previous = Deno.readTextFileSync(lockPath);
    if (init) {
      throw new Error(
        "Lock already exists. Use --update-lock to reconcile it.",
      );
    }
    lock = parsePlanLock(previous);
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
    if (!init) {
      throw new Error(
        "Missing lock " + lockPath + ". Create it with --init-lock.",
      );
    }
  }
  const result = compilePatternSource(files, entry, {
    lock,
    updateLock: init || update,
  });
  for (const { file, start, rule, severity, message } of result.diagnostics) {
    console.error(
      `${file}:${start.line}:${start.column} ${severity} ${rule}: ${message}`,
    );
  }
  if (!result.accepted) return 1;
  const frames = new Map<string, Uint8Array>();
  const plans = [...result.children.values(), result].map((artifact) => {
    const hash = artifact.planHash.toHex();
    const path = artifact === result
      ? outPlan
      : resolve(dirname(outPlan), hash + ".plan");
    if (frames.has(path)) throw new Error("Overlapping plan destinations.");
    frames.set(path, artifact.planBytes);
    const edges = Object.fromEntries(
      [...artifact.plan.subPlans].flatMap(([id, { target }]) =>
        target.variant === "Plan" ? [[id, target.hash.toHex()]] : []
      ),
    );
    return [hash, {
      filename: basename(path),
      name: artifact.name,
      path: artifact.path,
      lineage: artifact.plan.header.lineage.toHex(),
      edges,
    }];
  });
  const manifest = result.children.size
    ? outPlan + ".manifest.json"
    : undefined;
  const paths = [...frames.keys(), lockPath, outDebug, manifest].filter((p) =>
    p !== undefined
  );
  if (
    new Set(paths).size !== paths.length ||
    paths.some((path) => Object.hasOwn(files, path))
  ) {
    throw new Error(
      "Choose separate source, lock, plan, manifest and debug paths.",
    );
  }
  if (init) {
    Deno.writeTextFileSync(lockPath, serializePlanLock(result.lock), {
      createNew: true,
    });
  } else if (update && result.lockChanged) {
    // Keep the old reservations intact until the complete replacement exists.
    const staged = Deno.makeTempFileSync({ dir: dirname(lockPath) });
    try {
      Deno.writeTextFileSync(staged, serializePlanLock(result.lock));
      Deno.renameSync(staged, lockPath);
    } catch (error) {
      Deno.removeSync(staged);
      throw error;
    }
  }
  for (const [path, bytes] of frames) Deno.writeFileSync(path, bytes);
  if (outDebug) Deno.writeFileSync(outDebug, result.debugBytes);
  if (manifest) {
    Deno.writeTextFileSync(
      manifest,
      JSON.stringify(
        { root: result.planHash.toHex(), plans: Object.fromEntries(plans) },
        null,
        2,
      ) + "\n",
    );
  }
  return 0;
}

if (import.meta.main) {
  try {
    Deno.exitCode = main(Deno.args);
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    Deno.exitCode = 1;
  }
}
