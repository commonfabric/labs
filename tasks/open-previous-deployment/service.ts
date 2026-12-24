/**
 * The local web service that a pattern of the check asks, and the sink that
 * connects the pattern to it in `server.json`.
 */

import { sha256 } from "@commonfabric/content-hash";

/** Answers `/answered` at once, and `/held` only while `holding` is off. */
export class Service implements AsyncDisposable {
  readonly #server: Deno.HttpServer<Deno.NetAddr>;
  readonly #open = new Set<() => void>();
  readonly #asked = new Map<string, number>();
  #arrived = Promise.withResolvers<void>();

  #holding = true;

  constructor() {
    this.#server = Deno.serve(
      { hostname: "127.0.0.1", port: 0, onListen() {} },
      (request) => this.#handle(new URL(request.url).pathname),
    );
  }

  /** Whether a request for `/held` stays without an answer. */
  get holding(): boolean {
    return this.#holding;
  }

  set holding(holding: boolean) {
    this.#holding = holding;
  }

  /** The HTTP origin of the service. */
  get origin(): string {
    return `http://127.0.0.1:${this.#server.addr.port}`;
  }

  /** How often the server has asked for `path`. */
  asked(path: string): number {
    return this.#asked.get(path) ?? 0;
  }

  /** Waits until the server has asked for `path`. */
  async arrival(path: string): Promise<void> {
    while (!this.asked(path)) await this.#arrived.promise;
  }

  async [Symbol.asyncDispose]() {
    for (const end of this.#open) end();
    await this.#server.shutdown();
  }

  #handle(path: string): Response | Promise<Response> {
    this.#asked.set(path, this.asked(path) + 1);
    this.#arrived.resolve();
    this.#arrived = Promise.withResolvers();
    if (path !== "/held" || !this.#holding) {
      return new Response(Service.answer);
    }
    return new Promise((resolve) => {
      this.#open.add(() => resolve(new Response(null, { status: 503 })));
    });
  }

  /** The text of the answer. */
  static get answer(): string {
    return "Plum cake, 4 pieces";
  }
}

/** What a sink needs to know about an installed pattern and its request. */
export interface Requester {
  /** The DID of the space that holds the instance. */
  readonly space: string;
  readonly planHash: string;
  /** The lock that `cf save` returned for the pattern. */
  readonly lock: string;
  /** The DID of the person who saved the pattern. */
  readonly installer: string;
}

/**
 * The path of a request in the lock of its pattern. It names the variable that
 * holds the answer, or has a number in a lock that an earlier `cf` made.
 */
const REQUEST = /^entry#default\/(const:\w+\/fetchText|request\/\d+)$/;

/** The identifier of the sink. */
export const SINK = new Uint8Array(32).fill(7);

/** The identifier of the grant that lets a person send to the sink. */
export const GRANT = new Uint8Array(32).fill(8);

/** Returns the identifier that a plan gives to a call with the number `id`. */
function site(lineage: string, id: number): string {
  const name = JSON.stringify(["CRPL site v1", lineage, id]);
  return sha256(new TextEncoder().encode(name)).toHex();
}

/** Returns the `sinks` of a `server.json` that lead `requester` to `url`. */
export function sinks(
  { space, planHash, lock, installer }: Requester,
  url: string,
  credentials: string,
): unknown[] {
  const { lineage, relations, derivedSites } = JSON.parse(lock);
  const sites = Object.keys(derivedSites.active);
  const [request, ...others] = sites.filter((path) => REQUEST.test(path));
  if (request === undefined || others.length > 0) {
    throw new Error(`Expected one request among ${sites.join(", ")}`);
  }
  return [{
    space,
    credential_file: credentials,
    url: `${url}/`,
    sink_id: SINK.toHex(),
    connector: { http: { methods: ["GET"] } },
    timeout_ms: 3_600_000,
    max_response_bytes: 4096,
    idempotent: true,
    repeatable: true,
    bindings: [{
      plan_hash: planHash,
      effect: relations.active[request],
      name: "http",
      site: site(lineage, derivedSites.active[request]),
      grant: GRANT.toHex(),
      lifetime_ms: 3_600_000,
      demand_installer: installer,
    }],
  }];
}
