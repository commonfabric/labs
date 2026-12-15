/**
 * Fixture: the file declares a step, but the pattern supplies a value for an
 * argument field whose policy names a handler as its only writer. CFC denies
 * the setup commit, so the runner finds no steps.
 */

import {
  assert,
  handler,
  pattern,
  TESTS,
  Writable,
  type WriteAuthorizedBy,
} from "commonfabric";

const approve = handler<void, { value: Writable<string> }>((_, { value }) => {
  value.set("approved");
});

interface NoteInput {
  note: Writable<WriteAuthorizedBy<string, typeof approve>>;
}

const Note = pattern<NoteInput>(({ note }) => ({
  runApprove: approve({ value: note }),
}));

export default pattern(() => {
  const note = Note({ note: "supplied" });
  return { [TESTS]: [{ assertion: assert(() => true) }], note };
});
