/** Compiles a local pattern module and writes its executable and optional attachments. */

import ts from "typescript";

import { dirname, extname, resolve } from "@std/path";

import {
  compilePatternSource,
  parsePlanLock,
  serializePlanLock,
} from "../mod.ts";

const usage =
  "Usage: compile <entry.ts|entry.tsx> [--lock FILE] [--out-plan FILE] [--out-debug FILE] [--out-lock FILE]";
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

function main(args: readonly string[]): number {
  if (args.length === 1 && args[0] === "--help") {
    console.log(usage);
    return 0;
  }
  const { entry, options } = parse(args);
  const lockPath = options.get("--lock");
  const outLock = options.get("--out-lock");
  const outPlan = options.get("--out-plan") ??
    entry.slice(0, -extname(entry).length) + ".plan";
  const outDebug = options.get("--out-debug");
  const files = readModules(entry);
  const destinations = [outPlan, outDebug, outLock].filter((path) =>
    path !== undefined
  );
  if (
    new Set(destinations).size !== destinations.length ||
    destinations.some((path) => Object.hasOwn(files, path)) ||
    lockPath !== undefined && (outPlan === lockPath || outDebug === lockPath)
  ) {
    throw new Error(
      "Choose separate paths for the source modules, lock, plan, and debug frame.",
    );
  }
  const lock = lockPath && parsePlanLock(Deno.readTextFileSync(lockPath)) ||
    undefined;
  const result = compilePatternSource(files, entry, {
    lock,
    updateLock: !lock || outLock !== undefined,
  });
  for (const { file, start, rule, severity, message } of result.diagnostics) {
    console.error(
      `${file}:${start.line}:${start.column} ${severity} ${rule}: ${message}`,
    );
  }
  if (!result.accepted) return 1;
  Deno.writeFileSync(outPlan, result.planBytes);
  if (outDebug) Deno.writeFileSync(outDebug, result.debugBytes);
  if (outLock) Deno.writeTextFileSync(outLock, serializePlanLock(result.lock));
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
