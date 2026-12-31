/** Finds the open editors that a message about shared texts is for. */

import type { CollaborativeEditor } from "../bindings/collaborative.ts";
import type {
  EditorAddress,
  EditorDeliveries,
  EditorDelivery,
  EditorUpdate,
} from "../protocol/mod.ts";

/** What a message has for the editors with each mount. */
type Updates = ReadonlyMap<
  number | undefined,
  readonly (readonly [EditorAddress, EditorUpdate])[]
>;

/**
 * Sorts the updates of a message by when the page applies them: ends and carets
 * at once, and texts in turn with the other work of the page.
 */
export function sortUpdates(
  message: EditorDelivery | EditorDeliveries,
): { readonly now: Updates; readonly later: Updates } {
  const updates = message.kind === "editors"
    ? message.updates
    : [{ update: message, editors: [message] }];
  type Lists = Map<number | undefined, [EditorAddress, EditorUpdate][]>;
  const now: Lists = new Map(), later: Lists = new Map();
  for (const { update, editors } of updates) {
    // The text of a session with too many editors comes just before the end.
    const waits = update.kind === "snapshot" || update.kind === "edit" ||
      update.kind === "editorClosed" && update.reason === "limit";
    const list = waits ? later : now;
    for (const address of editors as readonly EditorAddress[]) {
      const mount = address.at?.mount;
      const same = list.get(mount);
      if (same) same.push([address, update]);
      else list.set(mount, [[address, update]]);
    }
  }
  return { now, later };
}

/** Pairs each open editor with its updates, which stay in their order. */
export function* updatesByEditor<
  E extends Pick<CollaborativeEditor, "matches">,
>(
  editors: Iterable<{ readonly editor: E; readonly mount: number }>,
  updates: Updates,
): Generator<[E, EditorUpdate]> {
  for (const { editor, mount } of editors) {
    // An address without `at` has no mount.
    for (const key of [undefined, mount]) {
      for (const [address, update] of updates.get(key) ?? []) {
        if (editor.matches(address)) yield [editor, update];
      }
    }
  }
}
