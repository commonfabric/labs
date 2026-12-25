/** One start of a server and what the people of the check do on it. */

import { sha256 } from "@commonfabric/content-hash";
import { SigningKey } from "@commonfabric/identity/principal";

import {
  type Access,
  type Binary,
  CfError,
  command,
  PATIENCE_MS,
  patiently,
  type Reply,
  Server,
  Session,
  updates,
} from "./cf.ts";
import { type Owner, spaceOf } from "./spaces.ts";

/** The people of the check: an owner, a member and an agent. */
export const PEOPLE = ["ada", "bob", "bot"] as const;
export type Person = typeof PEOPLE[number];

/** The exports that change with the clock alone. */
const CLOCKS = new Set(["today"]);

/** An installed pattern and one instance of it. */
export interface App {
  readonly space: string;
  readonly lineage: string;
  readonly planHash: string;
  /** The compiler lock that the save returned. */
  readonly lock: string;
  readonly instance: string;
}

/** The text of `error` that the report shows. */
export function reason(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** The folder that a check copies: a deployment and the people's folders. */
export class Folder {
  readonly #path: string;
  readonly #names: Map<string, string>;

  /** Constructs the folder at `path`. A copy takes the `names` of the first. */
  constructor(path: string, names: Map<string, string> = new Map()) {
    this.#path = path;
    this.#names = names;
  }

  /** What the report calls the spaces, by their identifiers in hex. */
  get names(): Map<string, string> {
    return this.#names;
  }

  get path(): string {
    return this.#path;
  }

  /** The folder that the server runs on. */
  get deployment(): string {
    return `${this.path}/deployment`;
  }

  /** The private folder of `person`. */
  of(person: Person): string {
    return `${this.path}/${person}`;
  }

  /** The folder that holds the store of the space with the identifier `id`. */
  store(id: string): string {
    const levels = `${id.slice(0, 2)}/${id.slice(2, 4)}/${id}`;
    return `${this.deployment}/data/spaces/data/${levels}`;
  }

  /** The key file of `person`. */
  seed(person: Person): Promise<Uint8Array<ArrayBuffer>> {
    return Deno.readFile(`${this.of(person)}/key`);
  }

  /** The DID of `person`. */
  async did(person: Person): Promise<string> {
    return new SigningKey(await this.seed(person)).did;
  }
}

/** A server that runs on a folder, with a session for each person. */
export class Run implements AsyncDisposable {
  readonly #folder: Folder;
  readonly #server: Server;
  readonly #name: string;
  readonly #sessions = new Map<Person, Session>();
  #events = 0;

  private constructor(folder: Folder, server: Server, name: string) {
    this.#folder = folder;
    this.#server = server;
    this.#name = name;
  }

  /** The folder that holds the deployment and the people's folders. */
  get folder(): Folder {
    return this.#folder;
  }

  get server(): Server {
    return this.#server;
  }

  /** Where the requests of `person` go and what signs them. */
  access(person: Person): Access {
    return {
      folder: this.folder.of(person),
      server: `ws://127.0.0.1:${this.server.port}`,
    };
  }

  /** The session of `person`, which stays open until the run ends. */
  session(person: Person): Session {
    let session = this.#sessions.get(person);
    if (!session) {
      session = new Session(this.server.binary, this.access(person));
      this.#sessions.set(person, session);
    }
    return session;
  }

  /** Runs one command of `person` that replies with a JSON record. */
  cf(person: Person, ...args: string[]): Promise<Reply> {
    const access = this.access(person);
    return patiently(() => command(this.server.binary, args, access));
  }

  /** What `person` needs to act with the client of the browser. */
  async owner(person: Person): Promise<Owner> {
    const config = `${this.folder.deployment}/server.json`;
    return {
      origin: `http://127.0.0.1:${this.server.port}`,
      deployment: JSON.parse(await Deno.readTextFile(config)).server,
      seed: await this.folder.seed(person),
    };
  }

  /** Returns the identifier of the next event of this run. */
  event(): string {
    const name = `${this.#name} ${++this.#events}`;
    return sha256(new TextEncoder().encode(name)).toHex();
  }

  /** Calls the verb at `address` as `person`. */
  call(
    person: Person,
    address: string,
    args: unknown = {},
  ): Promise<Reply> {
    return this.session(person).call(address, args, this.event());
  }

  /** Creates a space that `person` owns and returns its address. */
  async create(person: Person): Promise<string> {
    return String((await this.cf(person, "create")).address);
  }

  /**
   * Saves the module at `entry` in `space`. A pattern keeps its lock in the
   * folder of `person` under `name`, and a later save of it updates that lock.
   */
  async save(
    person: Person,
    space: string,
    name: string,
    entry: string,
    root?: string,
  ): Promise<Omit<App, "instance">> {
    const lock = `${this.folder.of(person)}/${name}.lock`;
    const saved = await Deno.stat(lock).then(() => true, () => false);
    const reply = await this.cf(
      person,
      ...["save", space, entry, "--lock", lock],
      ...(saved ? ["--update-lock"] : ["--first"]),
      ...(root ? ["--root", root] : []),
    );
    return {
      space,
      lineage: String(reply.lineage),
      planHash: String(reply.plan_hash),
      lock: String(reply.lock),
    };
  }

  /** Returns the lineage of the instance at `address`. */
  async lineage(person: Person, address: string): Promise<string> {
    return String((await this.cf(person, "describe", address)).lineage);
  }

  /** Makes an instance of `saved` and returns its address. */
  async instantiate(
    person: Person,
    { space, lineage }: Pick<App, "space" | "lineage">,
    inputs: Record<string, unknown> = {},
  ): Promise<string> {
    const bindings = JSON.stringify(inputs);
    const args = ["instantiate", space, lineage, "--bindings", bindings];
    return String((await this.cf(person, ...args)).instance);
  }

  /** Saves a pattern in a new space and makes an instance of it. */
  async install(
    person: Person,
    name: string,
    entry: string,
    root?: string,
  ): Promise<App> {
    const space = await this.create(person);
    this.folder.names.set(spaceOf(space), name);
    const saved = await this.save(person, space, name, entry, root);
    return { ...saved, instance: await this.instantiate(person, saved) };
  }

  /** The rows of the export `name` of `instance`, as `person` reads them. */
  async rows(
    person: Person,
    instance: string,
    name: string,
  ): Promise<unknown[]> {
    const address = `${instance}/${encodeURIComponent(name)}`;
    const request = { op: "read", address, named: true };
    const reply = await this.session(person).request(request);
    return updates(reply).map((fields) => fields[name] ?? fields);
  }

  /** The value of the export `name` of `instance`, for an export of one row. */
  async value(
    person: Person,
    instance: string,
    name: string,
  ): Promise<unknown> {
    return (await this.rows(person, instance, name))[0];
  }

  /** Waits until the export `name` of `instance` has the value `value`. */
  async reaches(
    person: Person,
    instance: string,
    name: string,
    value: unknown,
  ): Promise<void> {
    await this.session(person).until(
      `${instance}/${name}`,
      (rows) => rows.some((fields) => fields[name] === value),
      PATIENCE_MS,
    );
  }

  /**
   * What `person` reads of `instance`: its plan and each of its exports, or
   * why `cf` could not read them.
   */
  async page(person: Person, instance: string): Promise<Map<string, string>> {
    const page = new Map<string, string>();
    const add = async (name: string, read: () => Promise<string>) => {
      const text = await read().catch((error) => {
        if (error instanceof CfError) return reason(error);
        throw error;
      });
      page.set(name, text);
    };
    let found: { kind: string; name: string }[] = [];
    await add("plan", async () => {
      const described = await this.cf(person, "describe", instance);
      found = described.exports as typeof found;
      return String(described.plan_hash);
    });
    for (const { kind, name } of found) {
      if (kind === "verb" || CLOCKS.has(name)) continue;
      const rows = () => this.rows(person, instance, name);
      await add(name, async () => JSON.stringify(await rows()));
    }
    return page;
  }

  async [Symbol.asyncDispose]() {
    for (const session of this.#sessions.values()) {
      await session[Symbol.asyncDispose]();
    }
    await this.server[Symbol.asyncDispose]();
  }

  /**
   * Starts `binary` on `folder`. Runs with the same `name` give their events
   * the same identifiers, so that what they add has the same addresses.
   */
  static async start(
    binary: Binary,
    folder: Folder,
    name: string,
  ): Promise<Run> {
    const { deployment } = folder;
    const server = await Server.start(binary, deployment, folder.of("ada"));
    return new Run(folder, server, name);
  }
}
