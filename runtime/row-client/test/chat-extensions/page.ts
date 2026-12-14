/** Runs signed requests inside each Chrome context using its own session key. */

import { browserSupport } from "../../src/boot/manifest.ts";
import { RowDriver } from "../../src/driver/mod.ts";
import { authenticateSocket, sessionSocket } from "../../src/host/transport.ts";
import { SigningKey } from "../../src/identity/mod.ts";
import {
  decodeRows,
  type ResultValue,
  spaceArguments,
} from "../../src/protocol/mod.ts";
import { confirmAction, type Review } from "../../src/trusted/mod.ts";

import { instantiatePlan } from "./instantiate.ts";

let driver: RowDriver;
let engine: RowDriver;
let key: SigningKey;
let sub = 0;
let token: string;

const probe = {
  async connect(seed: string, identity: string, space: string) {
    key = new SigningKey(Uint8Array.fromHex(seed));
    driver = await RowDriver.connectDirectory(
      location.origin,
      key,
      identity,
      space,
    );
    const socket = await sessionSocket(location.origin, identity);
    const welcome = await authenticateSocket(socket, {
      key,
      identity,
      core: browserSupport,
    });
    if (welcome.principal !== driver.principal) {
      throw new Error("Wrong engine identity");
    }
    token = welcome.token.toHex();
    engine = RowDriver.directory(socket, space, key);
    return driver.principal;
  },
  async bootstrap(space: string) {
    const response = await fetch("/spaces/" + space + "/api/bootstrap", {
      headers: { authorization: "Bearer " + token },
      cache: "no-store",
    });
    return {
      status: response.status,
      bytes: (await response.arrayBuffer()).byteLength,
    };
  },
  async create(
    lineage: string,
    fields: [number, ResultValue][],
    root: boolean,
  ) {
    return await instantiatePlan(driver, lineage, new Map(fields), root);
  },
  async catalog(view: number) {
    const instance = await driver.spaceInstance();
    const rows = await driver.read(view, { instance });
    if (rows.hasMore) throw new Error("Incomplete catalog");
    return rows.edits.flatMap((item) => {
      if (item.kind !== "update") return [];
      const id = item.fields.get(1)?.value;
      const value = item.fields.get(2)?.value;
      if (id?.kind !== "bytes" || value?.kind !== "bytes") {
        throw new Error("Invalid catalog");
      }
      return [[id.value.toHex(), value.value.toHex()] as const];
    });
  },
  async read(instance: string, name: string) {
    const desc = await driver.describe(instance);
    const declaration = desc.exports.find((e) => e.name === name);
    if (!declaration) throw new Error("Missing export " + name);
    const session = name === "[UI]" ? engine : driver;
    const result = declaration.kind === "verb"
      ? await driver.call(declaration.id, spaceArguments(new Map()), {
        instance,
        planHash: desc.planHash,
      })
      : await session.subscribe(++sub, undefined, {
        instance,
        view: declaration.id,
      });
    if (result.kind === "first") {
      const rows = decodeRows(result, sub, desc);
      return {
        hash: desc.planHash,
        kind: result.kind,
        values: rows.edits.flatMap((e) =>
          e.kind === "update" ? [...e.fields.values()].map((v) => v?.value) : []
        ),
      };
    }
    return {
      hash: desc.planHash,
      kind: result.kind,
      reason: "code" in result
        ? result.code
        : "reason" in result
        ? result.reason
        : undefined,
    };
  },
  async rename(instance: string, title: string) {
    const desc = await driver.describe(instance);
    const rename = desc.exports.find((e) => e.name === "rename");
    if (rename?.kind !== "verb" || rename.event.kind !== "record") {
      throw new Error("Expected Document.rename");
    }
    const args = spaceArguments(
      new Map([[rename.event.fields[0].id, { kind: "text", value: title }]]),
    );
    const reply = await driver.call(rename.id, args, {
      instance,
      planHash: desc.planHash,
    });
    return reply.kind;
  },
  confirm(review: Review) {
    return confirmAction(review, key).catch((error) => {
      if (error.message !== "Review canceled or changed") throw error;
      return null;
    });
  },
  close() {
    return Promise.all([driver.close(), engine.close()]);
  },
};
declare global {
  interface Document {
    /** Browser-side directory and review controls. */
    chatProbe: typeof probe;
  }
}
document.chatProbe = probe;
