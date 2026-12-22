/** Validates a read-only capture before it can drive a shell benchmark. */

import { z } from "zod";

import { sha256 } from "@commonfabric/content-hash";

import { parseAddressStrict } from "../src/address/mod.ts";

/** Server environment overrides take precedence over the disposable configuration. */
export function checkEnvironment(names: string[]) {
  const setting = names.find((name) => name.startsWith("CF_"));
  if (setting) {
    throw new Error("Unset " + setting + " for isolated measurements");
  }
}

const digest = z.string().regex(/^[a-f0-9]{64}$/);
const description = z.object({
  address: z.string(),
  plan_hash: digest,
  lineage: digest,
  everyone: z.literal("writer"),
});
const source = z.object({
  status: z.literal("found"),
  address: z.string(),
  plan_hash: digest,
  entry: z.string(),
  revision: z.int().positive(),
  modules: z.record(
    z.string().regex(/^(?:[\w-]+\/)*[\w-]+\.tsx?$/),
    z.string(),
  ),
  lock: z.string(),
});

/** A replacement instance requires an explicit change even when it runs the same plan. */
export function installed(
  target: { app: string; entry: string; addressHash: string },
  read: (name: string) => string,
) {
  const { app, entry, addressHash } = target;
  const address = read(app + ".addr");
  const parsed = parseAddressStrict(address);
  const desc = description.parse(JSON.parse(read(app + ".desc")));
  const src = source.parse(JSON.parse(read(app + ".source")));
  if (
    parsed.authority.host !== "watershed.saga-castor.ts.net" ||
    parsed.authority.port !== null || !parsed.space ||
    parsed.entity?.kind !== "row" || parsed.tokens.length ||
    sha256(new TextEncoder().encode(address)).toHex() !== addressHash ||
    address !== desc.address ||
    src.address !== address.slice(0, address.lastIndexOf("/")) ||
    src.plan_hash !== desc.plan_hash || src.entry !== entry ||
    !Object.hasOwn(src.modules, entry) ||
    JSON.parse(src.lock).lineage !== desc.lineage
  ) throw new Error("Check the deployed address, source and lock for " + app);
  return {
    ...target,
    modules: src.modules,
    lock: src.lock,
    lineage: desc.lineage,
    plan: desc.plan_hash,
    revision: src.revision,
    everyone: desc.everyone,
  };
}
