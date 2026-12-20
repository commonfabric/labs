/** Resolves files in the native signed directory for offline tools. */

import { join } from "@std/path";

/** Returns the sharded location, falling back to an existing flat entry. */
export function spacePath(
  directory: string,
  tree: "records" | "data" | "restore",
  space: string,
): string {
  if (!/^[0-9a-f]{64}$/.test(space)) throw new Error("Invalid space ID");
  const parent = join(directory, "spaces", tree);
  const path = join(parent, space.slice(0, 2), space.slice(2, 4), space);
  if (exists(path)) return path;
  const flat = join(parent, space);
  return exists(flat) ? flat : path;
}

/** Treats only a missing entry as a reason to try another location. */
function exists(path: string): boolean {
  try {
    Deno.statSync(path);
    return true;
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return false;
    throw error;
  }
}

/** Returns the space database used by the server. */
export function spaceDatabase(directory: string, space: string): string {
  return join(spacePath(directory, "data", space), "space.sqlite");
}
