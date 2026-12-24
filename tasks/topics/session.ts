/** Shares one signed cf session across independent requests and subscriptions. */

import { z } from "zod";

import { FrameWriter } from "@commonfabric/client/protocol";

import { type Board, launcher, mismatch, understand } from "./board.ts";

export type Parameter = string | number | { number: number; start: number };

/** Encodes one positional query argument. The detail record uses lexical field IDs. */
export function parameters(value: Parameter) {
  const w = new FrameWriter("payload");
  w.u32(1);
  function number(n: number) {
    w.u8(3);
    w.f64(n);
  }
  if (typeof value === "string") {
    w.u8(4);
    w.text(value);
  } else if (typeof value === "number") number(value);
  else {
    w.u8(9);
    w.u32(2);
    w.u32(0);
    number(value.number);
    w.u32(1);
    number(value.start);
  }
  return w.finish().toHex();
}

const failed = z.looseObject({ status: z.string() });
const envelope = z.object({ id: z.int(), reply: failed });
type Reply = z.infer<typeof failed>;

/** `value` as text with its terminal controls escaped, for an error message. */
function printable(value: unknown) {
  return (typeof value === "string" ? value : String(JSON.stringify(value)))
    .replace(
      /\p{Cc}/gu,
      (c) => "\\u" + c.charCodeAt(0).toString(16).padStart(4, "0"),
    );
}

/** A reply from cf that reports an error rather than a result. */
export class CfFailure extends Error {
  #reply: Reply;
  constructor(reply: Reply) {
    const detail = printable(reply.message ?? reply);
    super(
      reply.status === "closing"
        ? "The board's server closed the connection (" +
          printable(reply.reason) + ")."
        : reply.status === "unreachable"
        ? "Cannot reach the board's server (" + detail + ")."
        : "cf request failed (" + printable(reply.status) + "): " + detail,
    );
    this.#reply = reply;
  }

  /** The reply as cf gave it. */
  get reply() {
    return this.#reply;
  }
}

/**
 * The error for a failure reply. A missing export, or a server that requires
 * a newer client, means that this client and the board are other versions.
 */
export function failure(reply: Reply) {
  if (reply.status === "refused" && reply.reason === "update-required") {
    return mismatch("the board's server requires a newer client");
  }
  return reply.status === "not-found" &&
      reply.message === "No such visible export"
    ? mismatch("the board has no export " + printable(reply.address))
    : new CfFailure(reply);
}

// Ranked replies and links can repeat a Topic. Merge the runtime's entire
// search window by parent before applying the 50-Topic display limit.
function windowSize(view: string) {
  return view === "replies" || view === "resources" ? 1000 : 50;
}

/** A request owns its queue until completion, cancellation or connection loss. */
export class Session implements AsyncDisposable {
  readonly board: Board;
  readonly #child: Deno.ChildProcess;
  readonly #input: WritableStreamDefaultWriter<Uint8Array>;
  readonly #queues = new Map<number, ReadableStreamDefaultController<Reply>>();
  readonly #done: Promise<void>;
  #error?: Error;

  /** Whether cf has answered a request, and so has had a connection. */
  #answered = false;
  #id = 0;
  constructor(board: Board) {
    this.board = board;
    this.#child = new Deno.Command(launcher, {
      args: ["session"],
      env: board.env,
      stdin: "piped",
      stdout: "piped",
    }).spawn();
    this.#input = this.#child.stdin.getWriter();
    this.#done = this.#receive().catch((error) => this.#fail(error));
  }

  #fail(error: Error) {
    this.#error = error;
    for (const queue of this.#queues.values()) queue.error(error);
    this.#queues.clear();
  }

  async #receive() {
    let pending = "";
    for await (
      const chunk of this.#child.stdout.pipeThrough(new TextDecoderStream())
    ) {
      const lines = (pending + chunk).split("\n");
      pending = lines.pop()!;
      for (const line of lines) {
        const value = JSON.parse(line);
        if (!value.id) throw failure(understand(failed, value));
        const { id, reply } = understand(envelope, value);
        this.#answered = true;
        const queue = this.#queues.get(id);
        if (!queue) continue;
        if (
          !["connected", "first", "delta", "committed"].includes(reply.status)
        ) {
          queue.error(failure(reply));
          this.#queues.delete(id);
        } else queue.enqueue(reply);
      }
    }
    throw new CfFailure({
      status: "unreachable",
      message: "The cf session ended",
    });
  }

  async #send(value: unknown) {
    try {
      await this.#input.write(
        new TextEncoder().encode(JSON.stringify(value) + "\n"),
      );
    } catch (error) {
      // cf reads no more input because it is ending. `#receive()` fails the
      // requests with its reason once its output ends.
      if (!(error instanceof Deno.errors.BrokenPipe)) {
        this.#fail(error as Error);
      }
    }
  }

  #stream(request: Record<string, unknown>, signal?: AbortSignal) {
    const id = ++this.#id;
    const cancel = () => {
      signal?.removeEventListener("abort", abort);
      if (this.#queues.delete(id) && request.op === "follow") {
        this.#send({ op: "cancel", id });
      }
    };
    const abort = () => {
      this.#queues.get(id)?.close();
      cancel();
    };
    return new ReadableStream<Reply>({
      start: (controller) => {
        if (this.#error) throw this.#error;
        if (signal?.aborted) return controller.close();
        this.#queues.set(id, controller);
        signal?.addEventListener("abort", abort, { once: true });
        this.#send({ ...request, id });
      },
      cancel,
    });
  }

  async request(request: Record<string, unknown>) {
    for await (const reply of this.#stream(request)) return reply;
    throw new Error("Missing cf reply.");
  }

  /**
   * Returns once cf says that it has a connection. It takes requests before
   * then, and fails them all if it cannot connect.
   */
  async connected() {
    await this.request({ op: "connect" });
  }

  read(view: string, value?: Parameter) {
    return this.request({
      op: "read",
      count: windowSize(view),
      address: this.board.address + "/" + view,
      parameters: value === undefined ? undefined : parameters(value),
    });
  }

  follow(
    view: string,
    value?: Parameter,
    signal?: AbortSignal,
    after?: string,
  ) {
    return this.#stream({
      op: "follow",
      count: windowSize(view),
      after,
      address: this.board.address + "/" + view,
      parameters: value === undefined ? undefined : parameters(value),
    }, signal);
  }

  async [Symbol.asyncDispose]() {
    // Until cf has a connection it reads no input, so closing its input would
    // not end it before it gives up connecting.
    if (!this.#answered && !this.#error) {
      try {
        this.#child.kill();
      } catch (error) {
        // It has already ended.
        if (!(error instanceof TypeError)) throw error;
      }
    }
    try {
      await this.#input.close();
    } catch (error) {
      if (!(error instanceof Deno.errors.BrokenPipe) && !this.#error) {
        throw error;
      }
    } finally {
      await this.#done;
      await this.#child.status;
    }
  }
}
