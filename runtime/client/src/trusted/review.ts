/** Creates a session-bound, single-use confirmation surface. */

import { sha256 } from "@commonfabric/content-hash";
import { utf8Compare } from "@commonfabric/text/utf8";

import { SigningKey } from "../identity/mod.ts";
import { type Bytes, MAX_FRAME_BYTES } from "../protocol/binary.ts";
import {
  coseRecord,
  coseRecordLength,
  coseToBeSigned,
} from "@commonfabric/identity/cose";

/** A label of the shell with the texts it names, which others can have written. */
export interface ReviewEntry {
  readonly label: string;
  readonly values: readonly string[];
}

/** A server-issued challenge with the exact disclosure tree for this row. */
export interface Review {
  readonly plan_hash: string;
  readonly template_hash: string;
  readonly action_node: string;
  readonly instance: string;
  readonly owning_row: string;
  readonly positions: Record<string, number>;
  readonly disclosed_bindings: Record<string, string>;
  readonly inputs: readonly string[];
  /**
   * Shell-owned decisions show `details`, or else the exact fixed inputs and
   * the selected row.
   */
  readonly decision?: {
    readonly title?: string;
    readonly details?: readonly ReviewEntry[];
    readonly values: Record<string, string>;
    readonly proposal?: Record<string, string>;
  };
  readonly nonce: string;
}

/**
 * UTF-8 JSON is signed as transmitted. The signature and the signer's public
 * key are separate fields, and the signature does not cover the key.
 */
export interface SignedGesture {
  readonly payload: string;
  readonly key: Uint8Array;
  readonly signature: Uint8Array;
}

/** The purpose that opens the signed statement, ahead of the payload. */
const gesturePurpose = "cf-gesture\n";

/**
 * Returns what the signature of a gesture with `payload` covers: the
 * `Sig_structure` of the `COSE_Sign1` whose payload is the purpose and then
 * `payload`.
 */
export function gestureToBeSigned(payload: string): Bytes {
  return coseToBeSigned(gestureStatement(payload));
}

/** Returns the statement of a gesture: the purpose, and then `payload`. */
function gestureStatement(payload: string): Bytes {
  return new TextEncoder().encode(gesturePurpose + payload);
}

/**
 * Writes the evidence for the kernel: a `COSE_Sign1` that carries the purpose
 * and the exact UTF-8 payload, and then the signer's public key.
 *
 * @throws {RangeError} For lengths outside the gesture envelope.
 */
export function encodeSignedGestureEvidence(gesture: SignedGesture): Bytes {
  const statement = gestureStatement(gesture.payload);
  if (
    !gesture.payload.length ||
    coseRecordLength(statement.length) > MAX_FRAME_BYTES
  ) {
    throw new RangeError("Invalid signed gesture length");
  }
  return coseRecord(statement, gesture.signature, gesture.key);
}

/** Hashes the ordered, displayed string pairs. */
function digest(bindings: Record<string, string>) {
  const pairs = Object.entries(bindings).sort(([a], [b]) => utf8Compare(a, b));
  const bytes = new TextEncoder().encode(JSON.stringify(pairs));
  return sha256(bytes).toHex();
}

/** Keeps a long value inside the dialog, also one without spaces. */
const wrapped = "white-space:pre-wrap; overflow-wrap:anywhere";

/**
 * Draws each value in an element of its own. All its lines are indented, so a
 * long value cannot show a line that looks like a label.
 */
export function reviewList(entries: readonly ReviewEntry[]) {
  const list = document.createElement("dl");
  for (const { label, values } of entries) {
    const term = document.createElement("dt");
    term.textContent = label;
    list.append(term);
    for (const value of values) {
      const item = document.createElement("dd");
      item.style.cssText = "margin:0 0 0 2em; padding-left:1em; " +
        "text-indent:-1em; " + wrapped;
      item.textContent = value;
      list.append(item);
    }
  }
  return list;
}

/** Encodes the same frozen action for direct and separately confirmed gestures. */
export function gesturePayload(
  review: Review,
  user_inputs: Record<string, string>,
  gesture_time: number,
) {
  return JSON.stringify({
    plan_hash: review.plan_hash,
    template_hash: review.template_hash,
    action_node: review.action_node,
    instance: review.instance,
    owning_row: review.owning_row,
    positions: review.positions,
    disclosed_digest: digest(review.disclosed_bindings),
    user_inputs,
    nonce: review.nonce,
    gesture_time,
  });
}

/**
 * Displays the server's review in the shell document's top layer. The caller
 * retains the signing key in the shell's authenticated session.
 * The pattern can supply neither markup nor an event to the signing operation.
 */
export function confirmAction(
  review: Review,
  key: SigningKey,
  now = Date.now,
): Promise<SignedGesture> {
  if (
    document.defaultView !== globalThis.top || !(key instanceof SigningKey)
  ) {
    throw new Error("Expected the shell's session key and top-level document");
  }
  const frozen = structuredClone(review);
  const { disclosed_bindings, inputs, decision, action_node } = frozen;
  const dialog = document.createElement("dialog");
  const heading = document.createElement("h2");
  heading.textContent = decision?.title ?? action_node;
  const content = document.createElement("pre");
  content.style.cssText = wrapped;
  content.textContent = JSON.stringify(disclosed_bindings, null, 2);
  dialog.append(heading, content);
  if (decision?.details) dialog.append(reviewList(decision.details));
  else if (decision) {
    const details = document.createElement("pre");
    details.style.cssText = wrapped;
    details.textContent = JSON.stringify(decision, null, 2);
    dialog.append(details);
  }
  const fields = (decision ? [] : inputs).map((name) => {
    const label = document.createElement("label");
    label.textContent = name;
    const input = document.createElement("input");
    label.append(input);
    dialog.append(label);
    return { name, input };
  });
  const approve = document.createElement("button");
  approve.textContent = "Confirm";
  const cancel = document.createElement("button");
  cancel.textContent = "Cancel";
  dialog.append(approve, cancel);
  const result = Promise.withResolvers<SignedGesture>();
  const observer = new MutationObserver(abort);
  function close() {
    observer.disconnect();
    dialog.close();
    dialog.remove();
  }
  function abort() {
    close();
    result.reject(new Error("Review canceled or changed"));
  }
  cancel.onclick = abort;
  dialog.oncancel = abort;
  dialog.onclose = abort;
  approve.onclick = (event) => {
    if (!event.isTrusted || !navigator.userActivation.isActive) return;
    if (
      !dialog.open || dialog.parentNode !== document.body ||
      observer.takeRecords().length || dialog.querySelector("cf-iframe,iframe")
    ) return abort();
    const gesture_time = now();
    const user_inputs = decision?.values ?? Object.fromEntries(
      fields.map(({ name, input }) => [name, input.value]),
    );
    dialog.onclose = null;
    close();
    result.resolve(
      Promise.resolve().then(() => {
        const payload = gesturePayload(frozen, user_inputs, gesture_time);
        // CLIENT-65 signs the payload in the invocation. Only a standalone
        // challenge needs the detached signature over these frozen bytes.
        let signature: Uint8Array | undefined;
        return {
          payload,
          key: key.publicKey,
          get signature() {
            return signature ??= key.sign(gestureToBeSigned(payload));
          },
        };
      }),
    );
  };
  document.body.append(dialog);
  dialog.showModal();
  observer.observe(dialog, {
    subtree: true,
    childList: true,
    characterData: true,
    attributes: true,
  });
  return result.promise;
}
