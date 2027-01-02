/** Signed-in people who keep a page open without a browser. */

import { delay } from "@std/async/delay";

import { maxOf } from "@commonfabric/collections/math";

import { browserSupport } from "../src/boot/manifest.ts";
import { RowDriver } from "../src/driver/mod.ts";
import { authenticateSocket, sessionSocket } from "../src/host/transport.ts";
import { parseDid, type SigningKey } from "../src/identity/mod.ts";
import {
  interfaceExport,
  type ResultValue,
  spaceArguments,
  spaceVerbs,
} from "../src/protocol/mod.ts";

/** A page on a local server. */
interface Target {
  /** The server's address, such as `http://127.0.0.1:8000`. */
  url: string;

  /** The DID of the deployment. */
  identity: string;

  /** The ID of the page's space, in hex. */
  space: string;

  /** The ID of the page's instance, in hex. */
  instance: string;
}

/** The value of the grant's role argument that stands for a writer. */
const writer = 2;

/** Lets people, or everyone, write to a page's space, as its owner. */
export async function admit(
  { url, identity, space }: Target,
  owner: SigningKey,
  people: (SigningKey | "everyone")[],
) {
  const driver = await RowDriver.connectDirectory(url, owner, identity, space);
  try {
    for (const person of people) {
      const subject = person === "everyone"
        ? new Uint8Array()
        : parseDid(person.did)!;
      const outcome = await driver.invokeReviewed({
        space,
        handler: spaceVerbs.grant,
        arguments: spaceArguments(
          new Map<number, ResultValue>([
            [1, { kind: "bytes", value: subject }],
            [2, { kind: "enum", value: writer }],
          ]),
        ),
        createdAtMs: Date.now(),
        dispose() {},
      });
      if (outcome.kind !== "committed") throw new Error("A grant failed");
    }
  } finally {
    await driver.close();
  }
}

/** The open connections of the visitors of one page. */
export class Visitors implements AsyncDisposable {
  readonly #drivers: RowDriver[] = [];

  /** For each visitor, when the last message arrived, on the system's clock. */
  readonly #last: number[] = [];

  /**
   * Returns when the last visitor received its last message, once every visitor
   * has received one since `since`. Returns `undefined` if one receives none
   * within five seconds. Both are milliseconds of the system's clock.
   */
  async receivedAt(since: number): Promise<number | undefined> {
    const missing = () => this.#last.some((at) => at < since);
    for (let attempt = 0; missing() && attempt < 100; attempt++) {
      await delay(50);
    }
    return missing() ? undefined : maxOf(this.#last);
  }

  /** Closes the connections. */
  async [Symbol.asyncDispose]() {
    await Promise.all(this.#drivers.map((driver) => driver.close()));
  }

  async #add({ url, identity, space, instance }: Target, key: SigningKey) {
    const socket = await sessionSocket(url, identity);
    const index = this.#last.push(0) - 1;
    try {
      await authenticateSocket(socket, { identity, key, core: browserSupport });
    } catch (error) {
      socket.close();
      throw error;
    }
    const driver = RowDriver.directory(socket, space, key);
    this.#drivers.push(driver);
    socket.addEventListener("message", () => {
      this.#last[index] = performance.timeOrigin + performance.now();
    });
    const description = await driver.describe(instance);
    const designation = { kind: "row", instance } as const;
    const ui = interfaceExport(designation, description);
    if (!ui) throw new Error("The page has no user interface");
    const reply = await driver.subscribe(1, undefined, {
      instance,
      view: ui.id,
      // The window that the web shell asks for.
      window: { cursor: new Uint8Array(), count: 65536 },
    });
    if (reply.kind !== "first") {
      throw new Error("A visitor cannot see the page");
    }
  }

  /**
   * Connects each person as a browser does and subscribes to the page. Returns
   * once all of them have received it.
   */
  static async open(target: Target, people: SigningKey[]): Promise<Visitors> {
    const visitors = new Visitors();
    try {
      for (const person of people) await visitors.#add(target, person);
    } catch (error) {
      await visitors[Symbol.asyncDispose]();
      throw error;
    }
    return visitors;
  }
}
