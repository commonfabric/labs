/**
 * Exchanges bounded frames with one offline service. A completed frame becomes
 * observable only after the native control channel certifies this guest.
 */
import type { IFCLabel } from "@commonfabric/runner/cfc";

import { isCaveatClause } from "../cfc-browsing.ts";
import { disposeCfcSandboxResult } from "../cfc-observation-policy.ts";
import { mergeConfidentialityOnlyLabels } from "../contracts/cfc-model-context.ts";
import { cfcResultFromRunscSidecar } from "./runsc-cfc-result.ts";

const limit = 64 * 1024 * 1024;

/** A complete reply is copied out before the host asks the sentry about its lifetime observations. */
export function publicServiceObservation(json: string, id: string): boolean {
  try {
    const { sandboxId, observation } = JSON.parse(json);
    if (
      sandboxId !== id || observation?.tracked !== true ||
      observation.public !== true
    ) return false;
    // The sentry certifies the guest's own reads. The host accounts for
    // requests sent over the pipe separately, for the worker's lifetime.
    return disposeCfcSandboxResult(
      cfcResultFromRunscSidecar(
        {
          version: 1,
          containerId: sandboxId,
          cfcTaint: observation.label,
        },
        id,
        { stdout: "", stderr: "", exitCode: 0 },
      ),
      [],
    ).stdout.policy === "observed";
  } catch {
    return false;
  }
}

/** Each yield owns one bounded immutable frame, irrespective of how the pipe split its bytes. */
async function* frames(stream: ReadableStream<Uint8Array>) {
  let parts: Uint8Array[] = [];
  let length = 0;
  for await (const bytes of stream) {
    let start = 0;
    while (start < bytes.length) {
      const end = bytes.indexOf(10, start);
      const part = bytes.subarray(start, end < 0 ? bytes.length : end);
      length += part.length;
      if (length > limit) throw new Error("oversized preview frame");
      parts.push(part);
      if (end < 0) break;
      const frame = new Uint8Array(length);
      let offset = 0;
      for (const p of parts) {
        frame.set(p, offset);
        offset += p.length;
      }
      parts = [];
      length = 0;
      yield new TextDecoder("utf-8", { fatal: true }).decode(frame);
      start = end + 1;
    }
  }
}

/** A frame and the confidentiality of the inputs that shaped it. */
interface PreviewFrame {
  /** One line of the worker protocol. */
  text: string;

  /** Absent for a public frame. */
  label?: IFCLabel;
}

/** A single background worker and its authenticated control channel, owned by one run. */
export class PreviewService {
  readonly #attest: () => Promise<boolean>;
  readonly #stop: () => Promise<void>;
  readonly #writer;
  readonly #frames;
  readonly #ready;
  #requestLabel?: IFCLabel;
  #queue = Promise.resolve();
  #failed = false;
  #closing?: Promise<void>;

  constructor(
    stdin: WritableStream<Uint8Array>,
    stdout: ReadableStream<Uint8Array>,
    attest: () => Promise<boolean>,
    stop: () => Promise<void>,
  ) {
    this.#attest = attest;
    this.#stop = stop;
    this.#writer = stdin.getWriter();
    this.#frames = frames(stdout);
    this.#ready = this.#read().then((frame) => JSON.parse(frame).ready === true)
      .catch(() => false);
  }

  async #read() {
    const frame = await this.#frames.next();
    if (frame.done || !await this.#attest()) {
      throw new Error("preview unavailable");
    }
    return frame.value;
  }

  get ready(): Promise<boolean> {
    return this.#ready;
  }

  /** Include transfer and publication in the same critical section as the browser actions. */
  run<T>(
    work: (
      exchange: (input: PreviewFrame) => Promise<PreviewFrame>,
    ) => Promise<T>,
  ): Promise<T> {
    const task = this.#queue.then(() => {
      if (this.#failed) throw new Error("preview unavailable");
      return work(async ({ text, label }) => {
        if (this.#failed || !await this.#ready) {
          throw new Error("preview unavailable");
        }
        if (!(label?.confidentiality ?? []).every(isCaveatClause)) {
          throw new Error("preview unavailable");
        }
        const bytes = new TextEncoder().encode(text + "\n");
        if (bytes.length > limit || text.includes("\n")) {
          throw new Error("invalid preview request");
        }
        try {
          // Both browsers retain state even if the caller discards a reply.
          this.#requestLabel = mergeConfidentialityOnlyLabels([
            this.#requestLabel,
            label,
          ]);
          await this.#writer.write(bytes);
          return { text: await this.#read(), label: this.#requestLabel };
        } catch (error) {
          this.#failed = true;
          throw error;
        }
      });
    });
    this.#queue = task.then(() => {}, () => {});
    return task;
  }

  close() {
    return this.#closing ??= this.#close();
  }

  async #close() {
    this.#failed = true;
    const closed = this.#writer.close().catch(() => {});
    try {
      await this.#stop();
    } finally {
      await closed;
      await this.#frames.return(undefined);
    }
  }
}
