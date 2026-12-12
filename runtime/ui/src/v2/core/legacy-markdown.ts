/** Resolves display refusals and subscriptions for markdown supplied by cells. */

import { CFC_POLICY_PLACEHOLDER_TEXT } from "@commonfabric/html/client";
import { isCellHandle } from "@commonfabric/runtime-client";
export { matchLLMFriendlyLink } from "@commonfabric/runtime-client";

import type { FieldValue } from "./field.ts";

/** Returns the policy placeholder while delivery is refused. */
export function markdownValue(value: FieldValue<string>): string {
  if (!isCellHandle<string>(value)) return value ?? "";
  const read = value.lastRead();
  if ("refused" in read) return CFC_POLICY_PLACEHOLDER_TEXT;
  return "value" in read ? read.value ?? "" : "";
}

/** Follows both replacement content and loss of clearance. */
export function followMarkdown(value: FieldValue<string>, update: () => void) {
  if (!isCellHandle<string>(value)) return () => {};
  const cancel = value.subscribe(update, { onRefused: update });
  const read = value.lastRead();
  if ("unread" in read || ("value" in read && read.value === undefined)) {
    void value.sync().then(update).catch(() => {});
  }
  return cancel;
}
