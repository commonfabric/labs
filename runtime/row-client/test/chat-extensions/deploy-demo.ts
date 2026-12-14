/** Installs the Module 16 catalog and reports whether a Chat root can start. */

import { parseArgs } from "@std/cli/parse-args";

import { RowDriver } from "../../src/driver/mod.ts";
import { parseDid, SigningKey } from "../../src/identity/mod.ts";
import {
  bindings,
  extensions,
  install,
  provision,
  spaceAddress,
} from "./catalog.ts";
import { instantiatePlan } from "./instantiate.ts";

/** Accepts the same raw seed or hex file as the native client. */
async function owner(path: string) {
  const bytes = await Deno.readFile(path);
  const seed = bytes.length === 32
    ? bytes
    : Uint8Array.fromHex(new TextDecoder().decode(bytes).trim());
  return new SigningKey(seed);
}

/** Creates a new owner-only space, keeping the signing key on the caller's machine. */
async function deploy(server: string, path: string) {
  const url = new URL(server);
  if (url.protocol === "ws:") url.protocol = "http:";
  if (url.protocol === "wss:") url.protocol = "https:";
  if (
    !["https:", "http:"].includes(url.protocol) || url.username ||
    url.password || url.search || url.hash || url.pathname !== "/"
  ) throw new Error("Expected a deployment origin");
  const response = await fetch(new URL("/.well-known/cf-server", url), {
    redirect: "error",
  });
  if (!response.ok) throw new Error("Deployment discovery failed");
  const { identity } = await response.json();
  const pin = Deno.env.get("CF_ROW_DEPLOYMENT");
  if (!parseDid(identity) || (pin && pin !== identity)) {
    throw new Error("Unexpected deployment identity");
  }
  const key = await owner(path);
  const { space, driver, plan } = await provision(url.origin, identity, key);
  try {
    const address = spaceAddress(url, space);
    console.log(JSON.stringify({ address, identity, owner: key.did }));
    const plans = [plan];
    for (const entry of extensions) plans.push(await install(driver, entry));
    const catalog = plans.map(({ name, hash, lock }) => ({
      name,
      hash,
      lineage: lock.lineage,
    }));
    const room = await instantiatePlan(
      driver,
      plan.lock.lineage,
      bindings(plan, "Chat", {
        participants: [key.did],
        installers: [key.did],
      }),
      true,
    );
    if (room.status !== "committed") {
      console.log(JSON.stringify({ address, catalog, room, playable: false }));
      console.error(
        "Chat creation " + room.status + " (" + room.reason +
          "). The catalog remains installed. Check the destinations collection binding before retrying.",
      );
      Deno.exitCode = 1;
      return;
    }
    const root = await RowDriver.connect(
      url.origin + "/spaces/" + space,
      key,
      identity,
      plan.hash,
    );
    try {
      if (root.root.instanceId !== room.instance) {
        throw new Error("Unexpected Chat root");
      }
      const view = await root.subscribe(1);
      console.log(
        JSON.stringify({
          address,
          catalog,
          room,
          view: view.kind,
          playable: false,
        }),
      );
      console.error(
        "The Chat root exists. Provider and reaction bindings are still missing.",
      );
      Deno.exitCode = 1;
    } finally {
      await root.close();
    }
  } finally {
    await driver.close();
  }
}

if (import.meta.main) {
  const { server, key } = parseArgs(Deno.args, { string: ["server", "key"] });
  if (!server || !key) {
    throw new Error("Usage: deploy-demo.ts --server <url> --key <owner.key>");
  }
  await deploy(server, key);
}
