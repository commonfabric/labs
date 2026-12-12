/** Creates a session-bound, single-use confirmation surface. */

import { utf8Compare } from "@commonfabric/text/utf8";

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
  readonly nonce: string;
}

/** UTF-8 JSON is signed as transmitted, with a separate signature. */
export interface SignedGesture {
  readonly payload: string;
  readonly signature: number[];
}

/** Hashes the ordered, displayed string pairs using the browser's native API. */
async function digest(bindings: Record<string, string>) {
  const pairs = Object.entries(bindings).sort(([a], [b]) => utf8Compare(a, b));
  const bytes = new TextEncoder().encode(JSON.stringify(pairs));
  return new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)).toHex();
}

/**
 * Displays the server's review in the shell document's top layer. The caller
 * retains the nonextractable signing key in the shell's authenticated session.
 * The pattern can supply neither markup nor an event to the signing operation.
 */
export function confirmAction(
  review: Review,
  key: CryptoKey,
): Promise<SignedGesture> {
  if (
    document.defaultView !== globalThis.top || key.extractable ||
    key.type !== "private" ||
    key.algorithm.name !== "Ed25519"
  ) {
    throw new Error("Expected the shell's session key and top-level document");
  }
  const {
    disclosed_bindings,
    inputs,
    plan_hash,
    template_hash,
    action_node,
    instance,
    owning_row,
    positions,
    nonce,
  } = structuredClone(review);
  const dialog = document.createElement("dialog");
  const heading = document.createElement("h2");
  heading.textContent = action_node;
  const content = document.createElement("pre");
  content.textContent = JSON.stringify(disclosed_bindings, null, 2);
  dialog.append(heading, content);
  const fields = inputs.map((name) => {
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
    const gesture_time = Date.now();
    const user_inputs = Object.fromEntries(
      fields.map(({ name, input }) => [name, input.value]),
    );
    dialog.onclose = null;
    close();
    result.resolve(
      digest(disclosed_bindings).then(async (disclosed_digest) => {
        const payload = JSON.stringify({
          plan_hash,
          template_hash,
          action_node,
          instance,
          owning_row,
          positions,
          disclosed_digest,
          user_inputs,
          nonce,
          gesture_time,
        });
        const bytes = new TextEncoder().encode("cf-gesture\n" + payload);
        const signature = await crypto.subtle.sign("Ed25519", key, bytes);
        return { payload, signature: Array.from(new Uint8Array(signature)) };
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
