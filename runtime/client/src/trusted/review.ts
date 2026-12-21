/** Creates a session-bound, single-use confirmation surface. */

import { sha256 } from "@commonfabric/content-hash";
import { utf8Compare } from "@commonfabric/text/utf8";

import { PRINCIPAL_SIGNATURE_LENGTH, SigningKey } from "../identity/mod.ts";
import { type Bytes, MAX_FRAME_BYTES } from "../protocol/binary.ts";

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
  /** Shell-owned decisions show the exact fixed inputs and the selected row. */
  readonly decision?: {
    readonly title?: string;
    readonly values: Record<string, string>;
    readonly proposal: Record<string, string>;
  };
  readonly nonce: string;
}

/** UTF-8 JSON is signed as transmitted, with a separate signature. */
export interface SignedGesture {
  readonly payload: string;
  readonly signature: Uint8Array;
}

/**
 * Frames the exact signed UTF-8 bytes and raw principal proof for the kernel.
 * Throws a `RangeError` for lengths outside the gesture envelope.
 */
export function encodeSignedGestureEvidence(gesture: SignedGesture): Bytes {
  const header = 5;
  const payload = new TextEncoder().encode(gesture.payload);
  const { signature } = gesture;
  const length = header + payload.length + signature.length;
  if (
    !payload.length || signature.length !== PRINCIPAL_SIGNATURE_LENGTH ||
    length > MAX_FRAME_BYTES
  ) {
    throw new RangeError("Invalid signed gesture length");
  }
  const bytes = new Uint8Array(length);
  bytes[0] = 1;
  new DataView(bytes.buffer).setUint32(1, payload.length, false);
  bytes.set(payload, header);
  bytes.set(signature, header + payload.length);
  return bytes;
}

/** Hashes the ordered, displayed string pairs. */
function digest(bindings: Record<string, string>) {
  const pairs = Object.entries(bindings).sort(([a], [b]) => utf8Compare(a, b));
  const bytes = new TextEncoder().encode(JSON.stringify(pairs));
  return sha256(bytes).toHex();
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
  content.textContent = JSON.stringify(disclosed_bindings, null, 2);
  dialog.append(heading, content);
  if (decision) {
    const details = document.createElement("pre");
    details.style.whiteSpace = "pre-wrap";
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
          get signature() {
            return signature ??= key.sign(
              new TextEncoder().encode("cf-gesture\n" + payload),
            );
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
