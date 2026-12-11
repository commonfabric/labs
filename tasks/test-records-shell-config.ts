/**
 * Repointing and removing the export of an environment variable that
 * earlier versions of the key tool wrote into a person's shell profiles.
 * Those lines carry a marker comment, which is how a line this tool
 * wrote is told from a person's own: only a marked line, word for word
 * as the tool writes it, is ever changed, and any other line setting the
 * variable is reported and left alone.
 */

import { join } from "@std/path";
import { replaceFile } from "./test-records-atomic-write.ts";
import { type Environment, readEnv } from "@commonfabric/test-support/records";

/** The comment that marks the lines this tool wrote. */
export const MARKER = "# common-fabric test-records reporting key";

/** Shell families with their own profile paths and assignment syntax. */
export type ShellKind = "zsh" | "bash" | "fish" | "posix";

/** The login shell's family, read from SHELL. */
export function shellKind(env: Environment = Deno.env.get): ShellKind {
  const shell = readEnv("SHELL", env) ?? "";
  const name = shell.split("/").pop() ?? "";
  if (name.includes("zsh")) return "zsh";
  if (name.includes("fish")) return "fish";
  if (name.includes("bash")) return "bash";
  return "posix";
}

/**
 * The profile files the key tool wrote its export to, the one a login
 * shell reads first at the head: both of bash's, since bash splits its
 * startup between them differently on macOS than on Linux, and for zsh
 * .zshenv, the file every zsh reads.
 */
export function profileCandidates(
  env: Environment = Deno.env.get,
  os: string = Deno.build.os,
): string[] {
  const home = readEnv("HOME", env) ?? readEnv("USERPROFILE", env);
  if (home === undefined || home.length === 0) return [];
  switch (shellKind(env)) {
    case "zsh":
      return [join(zshDir(env, home), ".zshenv")];
    case "bash":
      return os === "darwin"
        ? [join(home, ".bash_profile"), join(home, ".bashrc")]
        : [join(home, ".bashrc"), join(home, ".bash_profile")];
    case "fish": {
      const xdg = readEnv("XDG_CONFIG_HOME", env);
      const dir = xdg !== undefined && xdg.length > 0
        ? xdg
        : join(home, ".config");
      return [join(dir, "fish", "config.fish")];
    }
    case "posix":
      return [join(home, ".profile")];
  }
}

function zshDir(env: Environment, home: string): string {
  const zdotdir = readEnv("ZDOTDIR", env);
  return zdotdir !== undefined && zdotdir.length > 0 ? zdotdir : home;
}

/**
 * The other profiles a zsh reads, after .zshenv and depending on how the
 * shell was started, where a setting of the variable can also be.
 */
export function profilesToInspect(
  env: Environment = Deno.env.get,
): string[] {
  const home = readEnv("HOME", env) ?? readEnv("USERPROFILE", env);
  if (home === undefined || home.length === 0) return [];
  if (shellKind(env) !== "zsh") return [];
  const dir = zshDir(env, home);
  return [".zprofile", ".zshrc", ".zlogin"].map((name) => join(dir, name));
}

/** A path split at the home directory, when it sits under one. */
function splitHome(
  path: string,
  home: string | undefined,
): { underHome: boolean; rest: string } {
  if (home === undefined || home.length === 0) {
    return { underHome: false, rest: path };
  }
  const separators = /[\\/]/g;
  const root = home.replace(/[\\/]+$/, "");
  const normalized = path.replace(separators, "/");
  const normalizedRoot = root.replace(separators, "/");
  if (normalized === normalizedRoot) return { underHome: true, rest: "" };
  return normalized.startsWith(`${normalizedRoot}/`)
    ? { underHome: true, rest: path.slice(root.length) }
    : { underHome: false, rest: path };
}

/**
 * A value inside double quotes, with everything the shell would still
 * act on there escaped, so a path holding a dollar sign, a quote, a
 * backslash, or a backtick names the file it says.
 */
function escapeInDoubleQuotes(kind: ShellKind, text: string): string {
  // Backticks open a command substitution in every shell here except
  // fish, which has none.
  const special = kind === "fish" ? /[\\"$]/g : /[\\"$`]/g;
  return text.replace(special, (character) => `\\${character}`);
}

/**
 * The line that exports one variable in a shell's own syntax, writing
 * the home directory as $HOME so the line survives a move between
 * machines.
 */
export function exportLine(
  kind: ShellKind,
  name: string,
  value: string,
  home?: string,
): string {
  const split = splitHome(value, home);
  const escaped = escapeInDoubleQuotes(kind, split.rest);
  const quoted = split.underHome ? `"$HOME${escaped}"` : `"${escaped}"`;
  return kind === "fish"
    ? `set -gx ${name} ${quoted}`
    : `export ${name}=${quoted}`;
}

/**
 * The line of a profile that sets a variable, in any of the shells'
 * syntaxes, if one does.
 */
export function settingLine(text: string, name: string): string | undefined {
  const assignment = new RegExp(`^(?:export\\s+)?${name}=`);
  const set = new RegExp(`^set\\s+(?:-\\S+\\s+)*${name}\\s`);
  return text.split("\n").map((line) => line.trim()).find((line) =>
    assignment.test(line) || set.test(line)
  );
}

/** What a profile holds, if it exists and can be read. */
type ProfileRead =
  | { kind: "missing" }
  | { kind: "unreadable" }
  | { kind: "text"; text: string };

async function readProfile(path: string): Promise<ProfileRead> {
  try {
    return { kind: "text", text: await Deno.readTextFile(path) };
  } catch (error) {
    return error instanceof Deno.errors.NotFound
      ? { kind: "missing" }
      : { kind: "unreadable" };
  }
}

/** What one profile file's removal did. */
export type RemovalOutcome =

  /** The line this tool wrote was taken out. */
  | "removed"
  /** The variable is set by a line this tool did not write. */
  | "kept"
  /** The file cannot be read or rewritten, so it was left as it is. */
  | "inaccessible";

export interface ProfileRemoval {
  path: string;
  outcome: RemovalOutcome;

  /** The line left in place, for one this tool did not write. */
  existing?: string;
}

/**
 * Takes the marked block out of a profile's text. Only a block whose
 * line is word for word the one this tool writes comes out: a marker
 * over something a person has since edited names their line now,
 * whatever the comment above it says. The blank line this tool put in
 * front of the marker goes with it, so removing what was added leaves
 * the file as it stood.
 */
export function stripMarkedBlock(
  text: string,
  written: string,
): { text: string; removed: boolean } {
  const lines = text.split("\n");
  const kept: string[] = [];
  let removed = false;
  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index]!;
    const next = lines[index + 1];
    if (
      line.trim() === MARKER && next !== undefined && next.trim() === written
    ) {
      if (kept.length > 0 && kept[kept.length - 1]!.trim() === "") kept.pop();
      index += 1;
      removed = true;
      continue;
    }
    kept.push(line);
  }
  return { text: kept.join("\n"), removed };
}

/**
 * Takes this tool's export back out of every profile it writes or
 * reads, returning what each file's removal did. A line setting the
 * variable that this tool did not write is reported and left alone: it
 * is a person's own, whatever it says.
 */
export async function unexportFromProfiles(
  name: string,
  values: readonly string[],
  env: Environment = Deno.env.get,
  os: string = Deno.build.os,
): Promise<ProfileRemoval[]> {
  const removals: ProfileRemoval[] = [];
  const home = readEnv("HOME", env) ?? readEnv("USERPROFILE", env);
  const kind = shellKind(env);
  const lines = values.map((value) => exportLine(kind, name, value, home));
  const paths = [...profileCandidates(env, os), ...profilesToInspect(env)];
  for (const path of paths) {
    const read = await readProfile(path);
    if (read.kind === "missing") continue;
    if (read.kind === "unreadable") {
      removals.push({ path, outcome: "inaccessible" });
      continue;
    }
    const { text } = read;
    let stripped = { text, removed: false };
    for (const written of lines) {
      const next = stripMarkedBlock(stripped.text, written);
      stripped = { text: next.text, removed: stripped.removed || next.removed };
    }
    if (stripped.removed) {
      const replaced = await replaceFile(path, stripped.text).then(
        () => true,
        () => false,
      );
      removals.push({ path, outcome: replaced ? "removed" : "inaccessible" });
      continue;
    }
    const existing = settingLine(text, name);
    if (existing !== undefined) {
      removals.push({ path, outcome: "kept", existing });
    }
  }
  return removals;
}

/**
 * Points this tool's export of a variable at a new value in every
 * profile it writes or reads, saying which profiles it changed and which
 * hold the old line but could not be rewritten. Only a marked line that
 * is word for word the one this tool writes for the old value changes;
 * any other line is a person's own. A profile that cannot be read is
 * passed over here and named by uninstall.
 */
export async function reexportFromProfiles(
  name: string,
  from: string,
  to: string,
  env: Environment = Deno.env.get,
  os: string = Deno.build.os,
): Promise<{ repointed: string[]; stuck: string[] }> {
  const home = readEnv("HOME", env) ?? readEnv("USERPROFILE", env);
  const kind = shellKind(env);
  const written = exportLine(kind, name, from, home);
  const replacement = exportLine(kind, name, to, home);
  const result: { repointed: string[]; stuck: string[] } = {
    repointed: [],
    stuck: [],
  };
  for (
    const path of [...profileCandidates(env, os), ...profilesToInspect(env)]
  ) {
    const read = await readProfile(path);
    if (read.kind !== "text") continue;
    const lines = read.text.split("\n");
    let found = false;
    for (let index = 1; index < lines.length; index += 1) {
      if (
        lines[index - 1]!.trim() === MARKER && lines[index]!.trim() === written
      ) {
        lines[index] = lines[index]!.replace(written, replacement);
        found = true;
      }
    }
    if (!found) continue;
    const replaced = await replaceFile(path, lines.join("\n")).then(
      () => true,
      () => false,
    );
    (replaced ? result.repointed : result.stuck).push(path);
  }
  return result;
}
