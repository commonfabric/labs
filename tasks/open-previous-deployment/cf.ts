/** Runs one published `cf`: its commands, its server and its signed sessions. */

import { sleep } from "@commonfabric/async/sleep";

/** A reply of `cf`, in the JSON form that its commands and sessions share. */
export type Reply = Record<string, unknown> & { status?: string };

/** One published binary and the commit it was built from. */
export interface Binary {
  readonly path: string;
  readonly commit: string;
}

/** Where a person's requests go and what they sign them with. */
export interface Access {
  /** The person's folder, which holds the key, the journal and a home. */
  readonly folder: string;
  /** The WebSocket origin of the deployment. */
  readonly server?: string;
}

/** A command or request that `cf` did not carry out. */
export class CfError extends Error {
  constructor(action: string, detail: string) {
    super(`${action}: ${detail}`);
    this.name = "CfError";
  }
}

/** A request that a server does not take now, as while it parks the space. */
export class Busy extends CfError {
  constructor(action: string) {
    super(action, "the server stays unavailable");
    this.name = "Busy";
  }
}

/** How long the check waits for something that a server does by itself. */
export const PATIENCE_MS = 30_000;

/**
 * How long a command or the reply to a request may take. The report of the
 * check then names the request, which it could not do if it waited forever.
 */
const REPLY_MS = 120_000;

/** Repeats `act` as long as the server is busy and there is time. */
export async function patiently<T>(act: () => Promise<T>): Promise<T> {
  const end = Date.now() + PATIENCE_MS;
  while (true) {
    try {
      return await act();
    } catch (error) {
      if (!(error instanceof Busy) || Date.now() > end) throw error;
      // The server does not say when it takes requests again.
      await sleep(100);
    }
  }
}

/** The replies of a session that say a request was carried out. */
const DONE = new Set(["committed", "first", "delta"]);

/** The fields of a reply that say why a request was not carried out. */
function refusal({ status, class: kind, message, diagnostics }: Reply): string {
  return JSON.stringify({ status, class: kind, message, diagnostics });
}

/** The exit code of a command whose server was unavailable. */
const BUSY_CODE = 29;

/**
 * The options that start `binary` with its own environment. A key, a journal
 * or a server that the caller's shell selects must not reach it.
 */
function isolated({ folder, server }: Access) {
  return {
    clearEnv: true,
    env: {
      HOME: folder,
      PATH: "/usr/bin:/bin",
      CF_KEY_FILE: `${folder}/key`,
      CF_JOURNAL: `${folder}/journal`,
      ...(server && { CF_SERVER: server }),
    },
  };
}

/** The complete lines of `stream`, as they arrive. */
async function* lines(stream: ReadableStream<Uint8Array<ArrayBuffer>>) {
  let rest = "";
  for await (const chunk of stream.pipeThrough(new TextDecoderStream())) {
    const found = (rest + chunk).split("\n");
    rest = found.pop()!;
    yield* found;
  }
  if (rest) yield rest;
}

/** The error of an action without a result after `limit` milliseconds. */
function late(action: string, limit: number, detail = ""): CfError {
  return new CfError(action, `gave no result in ${limit / 1000} s${detail}`);
}

/** Runs one command and returns what it printed. */
export async function output(
  binary: Binary,
  args: string[],
  access: Access,
): Promise<string> {
  const signal = AbortSignal.timeout(REPLY_MS);
  const { code, stdout, stderr } = await new Deno.Command(binary.path, {
    ...isolated(access),
    args,
    signal,
  }).output();
  if (signal.aborted) throw late(`cf ${args[0]}`, REPLY_MS);
  const [out, err] = [stdout, stderr].map((b) => new TextDecoder().decode(b));
  if (code === BUSY_CODE) throw new Busy(`cf ${args[0]}`);
  if (code !== 0) {
    const reply = out.trim().split("\n").at(-1)!;
    const said = reply.startsWith("{") ? refusal(JSON.parse(reply)) : reply;
    throw new CfError(`cf ${args[0]}`, `exit code ${code}\n${said}\n${err}`);
  }
  return out;
}

/** Runs one command that replies with a JSON record. */
export async function command(
  binary: Binary,
  args: string[],
  access: Access,
): Promise<Reply> {
  return JSON.parse(await output(binary, args, access));
}

/** One `cf session`: concurrent requests of a person over one connection. */
export class Session implements AsyncDisposable {
  readonly #child: Deno.ChildProcess;
  readonly #input: WritableStreamDefaultWriter<Uint8Array>;
  readonly #waiting = new Map<
    number,
    { reply: (reply: Reply) => void; fail: (error: Error) => void }
  >();
  readonly #ended: Promise<void>;
  #failure?: Error;
  #id = 0;

  constructor(binary: Binary, access: Access) {
    this.#child = new Deno.Command(binary.path, {
      ...isolated(access),
      args: ["session"],
      stdin: "piped",
      stdout: "piped",
      stderr: "null",
    }).spawn();
    this.#input = this.#child.stdin.getWriter();
    this.#ended = this.#receive().then(
      () => this.#end(new Error("The cf session ended")),
      (error) => this.#end(error),
    );
  }

  #end(error: Error) {
    this.#failure ??= error;
    for (const { fail } of this.#waiting.values()) fail(this.#failure);
    this.#waiting.clear();
  }

  async #receive() {
    for await (const line of lines(this.#child.stdout)) {
      const { id, reply, ...rest } = JSON.parse(line);
      if (reply) this.#waiting.get(id)?.reply(reply);
      else throw new CfError("cf session", JSON.stringify({ id, ...rest }));
    }
  }

  async #send(value: unknown) {
    await this.#input.write(
      new TextEncoder().encode(JSON.stringify(value) + "\n"),
    );
  }

  /**
   * Sends a request and returns its number without waiting for the write. `cf`
   * can end during the write and so fail the request, and the caller has to
   * await the reply by then.
   */
  #open(
    request: Reply,
    waiting: { reply: (reply: Reply) => void; fail: (error: Error) => void },
  ): number {
    if (this.#failure) throw this.#failure;
    const id = ++this.#id;
    this.#waiting.set(id, waiting);
    this.#send({ ...request, id }).catch((error) => {
      // `cf` reads no more because it is ending. `#end()` fails the request
      // with the reason once the output of `cf` ends.
      if (!(error instanceof Deno.errors.BrokenPipe)) waiting.fail(error);
    });
    return id;
  }

  /**
   * Sends a request and returns its reply, whatever its status is. A request
   * that the server is too busy for is sent again.
   */
  ask(request: Reply): Promise<Reply> {
    return patiently(async () => {
      const answer = Promise.withResolvers<Reply>();
      const id = this.#open(request, {
        reply: answer.resolve,
        fail: answer.reject,
      });
      const action = `${request.op} ${request.address}`;
      const timer = setTimeout(
        () => answer.reject(late(action, REPLY_MS)),
        REPLY_MS,
      );
      try {
        const reply = await answer.promise;
        if (reply.class !== "unavailable") return reply;
        throw new Busy(action);
      } finally {
        clearTimeout(timer);
        this.#waiting.delete(id);
      }
    });
  }

  /** Sends a request and throws unless it was carried out. */
  async request(request: Reply): Promise<Reply> {
    const reply = await this.ask(request);
    if (reply.status !== undefined && !DONE.has(reply.status)) {
      throw new CfError(`${request.op} ${request.address}`, refusal(reply));
    }
    return reply;
  }

  /** Calls the verb at `address` as the event with the identifier `event`. */
  call(address: string, args: unknown, event: string): Promise<Reply> {
    return this.request({ op: "call", address, args, event });
  }

  /**
   * Follows the view at `address` until `accept` returns `true` for one of
   * its deliveries. Fails after `limit` milliseconds with the last delivery.
   */
  async until(
    address: string,
    accept: (fields: Reply[]) => boolean,
    limit: number,
  ): Promise<void> {
    const met = Promise.withResolvers<void>();
    let last: Reply[] | undefined;
    const id = this.#open({ op: "follow", address, named: true }, {
      reply(reply) {
        if (reply.status !== "first" && reply.status !== "delta") {
          met.reject(new CfError(`follow ${address}`, refusal(reply)));
        } else {
          last = updates(reply);
          if (accept(last)) met.resolve();
        }
      },
      fail: met.reject,
    });
    const timer = setTimeout(() => {
      const shown = last ? JSON.stringify(last) : "nothing";
      met.reject(late(`follow ${address}`, limit, `, last ${shown}`));
    }, limit);
    try {
      await met.promise;
    } finally {
      clearTimeout(timer);
      this.#waiting.delete(id);
      // The result does not depend on it, and a `cf` that has ended takes none.
      this.#send({ op: "cancel", id }).catch(() => {});
    }
  }

  async [Symbol.asyncDispose]() {
    this.#failure ??= new Error("The cf session is closed");
    await this.#input.close().catch(() => {});
    await this.#ended;
    await this.#child.status;
  }
}

/** The fields of the rows that a read or a delivery updates, in its order. */
export function updates(reply: Reply): Reply[] {
  const edits = (reply.edits ?? []) as { op: string; fields: Reply }[];
  return edits.filter((edit) => edit.op === "update").map((edit) =>
    edit.fields
  );
}

/** Sends `signal` to a program, unless it has ended already. */
export function end(program: Deno.ChildProcess, signal: Deno.Signal): void {
  try {
    program.kill(signal);
  } catch (error) {
    if (!(error instanceof TypeError)) throw error;
  }
}

/** A line of a server's log and the time at which the check read it. */
export interface Line {
  /** Milliseconds since the epoch. */
  readonly at: number;
  readonly text: string;
}

/** A running server of one deployment folder. */
export class Server implements AsyncDisposable {
  readonly #binary: Binary;
  readonly #port: number;
  readonly #child: Deno.ChildProcess;
  readonly #log: Line[];
  readonly #ended: Promise<void>;

  private constructor(
    binary: Binary,
    port: number,
    child: Deno.ChildProcess,
    log: Line[],
    ended: Promise<void>,
  ) {
    this.#binary = binary;
    this.#port = port;
    this.#child = child;
    this.#log = log;
    this.#ended = ended;
  }

  /** The `cf` that runs the server. */
  get binary(): Binary {
    return this.#binary;
  }

  /** The port of the loopback address on which the server listens. */
  get port(): number {
    return this.#port;
  }

  /** The lines that the server has written to its log. */
  get log(): readonly Line[] {
    return this.#log;
  }

  async [Symbol.asyncDispose]() {
    end(this.#child, "SIGTERM");
    await this.#child.status;
    await this.#ended;
  }

  /**
   * Starts `binary` on the deployment in `folder` and waits until it listens,
   * for at most `patience` ms.
   */
  static async start(
    binary: Binary,
    folder: string,
    home: string,
    patience: number = REPLY_MS,
  ): Promise<Server> {
    const child = new Deno.Command(binary.path, {
      ...isolated({ folder: home }),
      args: ["serve", folder],
      stdin: "null",
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    const log: Line[] = [];
    const listening = Promise.withResolvers<number>();
    const read = async (stream: ReadableStream<Uint8Array<ArrayBuffer>>) => {
      for await (const line of lines(stream)) {
        log.push({ at: Date.now(), text: line });
        const port = /^Compiled-row server listening on .*:(\d+)$/.exec(line);
        if (port) listening.resolve(Number(port[1]));
      }
    };
    const ended = (async () => {
      // A server that cannot start gives its reason on the standard output.
      await Promise.all([read(child.stdout), read(child.stderr)]);
      const { code } = await child.status;
      const written = log.map(({ text }) => text).join("\n");
      listening.reject(
        new CfError("cf serve", `exit code ${code}\n${written}`),
      );
    })();
    const late = setTimeout(() => {
      const seconds = patience / 1000;
      listening.reject(
        new CfError("cf serve", `did not listen within ${seconds} s`),
      );
      end(child, "SIGKILL");
    }, patience);
    try {
      return new Server(binary, await listening.promise, child, log, ended);
    } catch (error) {
      await child.status;
      throw error;
    } finally {
      clearTimeout(late);
    }
  }
}
