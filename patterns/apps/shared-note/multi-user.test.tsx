/**
 * Tests that a comment is its author's to delete: two people on one note,
 * each with a profile of their own, and the one who did not write a comment
 * is refused deleting it, leaving it and its anchors as they were. That each
 * activity row is labeled with the person whose action wrote it. And that the
 * comments drawer narrows to the threads a picked person wrote in, lets that
 * pick go once they wrote in none, opens a thread from its row, and says so
 * when every thread is resolved and hidden.
 */

import {
  action,
  assert,
  multiUserTest,
  pattern,
  principalOf,
  TESTS,
  UI,
  Writable,
} from "commonfabric";
import {
  findElement,
  findNodeById,
  findNodeByProp,
  fireClick,
  hasText,
  setBound,
  styleOf,
} from "../../tools/test-support/vnode-helpers.ts";
import {
  type ActivityRow,
  SharedNoteCore,
  type StoredComment,
} from "./main.tsx";
import {
  profileGesture,
  type TestProfile,
  writeOwnProfile,
} from "./test-profile.ts";

const BODY = "# Plan\n\nShip it\n";

interface Setup {
  /** The note's body. */
  content: Writable<string>;

  /** The note's comments. */
  comments: Writable<StoredComment[]>;

  /** The note's title. */
  title: Writable<string>;

  /** The note's activity rows. */
  activity: Writable<ActivityRow[]>;
}

export const setup = pattern<Record<string, never>, Setup>(() => ({
  content: Writable.of<string>(BODY),
  comments: Writable.of<StoredComment[]>([]),
  title: Writable.of<string>("Plan"),
  activity: Writable.of<ActivityRow[]>([]),
}));

/** The posted comments among `comments`. */
const posted = (
  comments: readonly (StoredComment | undefined)[],
): StoredComment[] =>
  comments.filter((c): c is StoredComment => c?.status === "posted");

/** The principal the activity row at `index` is labeled as written by. */
const rowAuthor = (setup: Setup, index: number): string | undefined =>
  principalOf(setup.activity.key(index), "authored-by");

/** The posted comment among `comments` whose body is `body`. */
const postedWith = (
  comments: readonly (StoredComment | undefined)[],
  body: string,
): StoredComment | undefined =>
  posted(comments).find((comment) => comment.body === body);

/** The ids of the threads the drawer under `root` lists. */
const drawerRowIds = (
  root: unknown,
  comments: readonly (StoredComment | undefined)[],
): string[] =>
  posted(comments)
    .map((comment) => comment.id)
    .filter((id) =>
      findNodeByProp(root, "data-drawer-comment-id", id) !== undefined
    );

/** Whether the drawer under `root` lists no thread and says `text` instead. */
const drawerSaysOnly = (
  root: unknown,
  comments: readonly (StoredComment | undefined)[],
  text: string,
): boolean =>
  drawerRowIds(root, comments).length === 0 &&
  styleOf(findNodeById(root, "shared-note-drawer-empty"), "display") ===
    "block" &&
  hasText(findNodeById(root, "shared-note-drawer-empty"), text);

/** The principal the first comment is labeled as written by: Ada. */
const commentAuthor = (setup: Setup): string | undefined =>
  principalOf(setup.comments.key(0), "authored-by");

export const ada = pattern<{ setup: Setup }>(({ setup }) => {
  const profile = Writable.of<TestProfile>();
  const note = SharedNoteCore({
    content: setup.content,
    comments: setup.comments,
    title: setup.title,
    activity: setup.activity,
    myProfile: profile,
    participantName: "Ada",
  });
  const action_comment = action(() =>
    note.addComment.send({ quote: "Ship it", body: "Friday" })
  );
  const action_open_drawer = action(() =>
    fireClick(findNodeById(note.commentsToggle, "shared-note-comments-toggle"))
  );
  const action_pick_grace = action(() =>
    fireClick(
      findNodeByProp(note[UI], "aria-label", "Show threads Grace wrote in"),
      "Grace's face",
    )
  );
  const action_open_from_row = action(() =>
    fireClick(
      findNodeByProp(
        findNodeByProp(
          note[UI],
          "data-drawer-comment-id",
          postedWith(setup.comments.get(), "Friday")?.id,
        ),
        "aria-label",
        "Open this comment beside its text",
      ),
      "the row's Open button",
    )
  );
  const action_resolve_friday = action(() =>
    note.resolveComment.send({
      id: postedWith(setup.comments.get(), "Friday")?.id ?? "",
    })
  );
  const action_show_resolved = action(() =>
    setBound(findElement(note[UI], "cf-checkbox"), "$checked", true)
  );
  return {
    [TESTS]: [
      {
        action: writeOwnProfile({ profile, name: "Ada" }),
        event: {},
        trustedUi: profileGesture,
      },
      { action: action_comment },
      {
        assertion: assert(() =>
          posted(setup.comments.get()).length === 1 &&
          posted(setup.comments.get())[0]?.body === "Friday"
        ),
      },
      {
        // Ada's comment is reported as hers: the row's author is the
        // comment's.
        assertion: assert(() =>
          setup.activity.get().length === 1 &&
          setup.activity.get()[0]?.body === 'commented on "Plan"' &&
          rowAuthor(setup, 0) !== undefined &&
          rowAuthor(setup, 0) === commentAuthor(setup)
        ),
      },
      { label: "ada-commented" },
      { await: "grace-commented" },
      { action: action_open_drawer },
      {
        assertion: assert(() =>
          drawerRowIds(note[UI], setup.comments.get()).length === 2
        ),
      },
      { action: action_pick_grace },
      {
        // Only the thread Grace wrote in is listed.
        assertion: assert(() => {
          const rows = drawerRowIds(note[UI], setup.comments.get());
          return rows.length === 1 &&
            rows[0] === postedWith(setup.comments.get(), "Title?")?.id;
        }),
      },
      { label: "ada-picked-grace" },
      { await: "grace-deleted" },
      {
        // Grace wrote in no thread now, so her pick narrows nothing.
        assertion: assert(() => {
          const rows = drawerRowIds(note[UI], setup.comments.get());
          return rows.length === 1 &&
            rows[0] === postedWith(setup.comments.get(), "Friday")?.id;
        }),
      },
      { action: action_open_from_row },
      {
        // The row's Open button selects its comment, whose actions show.
        assertion: assert(() =>
          styleOf(
            findNodeById(note[UI], "shared-note-comment-actions"),
            "display",
          ) === "flex"
        ),
      },
      { action: action_resolve_friday },
      {
        // The only thread is resolved and hidden, so the drawer says so
        // rather than that the note has no comments.
        assertion: assert(() =>
          drawerSaysOnly(
            note[UI],
            setup.comments.get(),
            "No open comments. Check Show resolved to see the resolved ones.",
          )
        ),
      },
      { action: action_show_resolved },
      {
        assertion: assert(() => {
          const rows = drawerRowIds(note[UI], setup.comments.get());
          return rows.length === 1 &&
            rows[0] === postedWith(setup.comments.get(), "Friday")?.id &&
            styleOf(
                findNodeById(note[UI], "shared-note-drawer-empty"),
                "display",
              ) === "none";
        }),
      },
    ],
  };
});

export const grace = pattern<{ setup: Setup }>(({ setup }) => {
  const profile = Writable.of<TestProfile>();
  const note = SharedNoteCore({
    content: setup.content,
    comments: setup.comments,
    title: setup.title,
    activity: setup.activity,
    myProfile: profile,
    participantName: "Grace",
  });
  const action_delete_adas_comment = action(() =>
    note.deleteComment.send({ id: posted(setup.comments.get())[0]?.id ?? "" })
  );
  const action_append = action(() =>
    note.appendLine.send({ text: "- [ ] Tell Ada" })
  );
  const action_comment = action(() =>
    note.addComment.send({ quote: "# Plan", body: "Title?" })
  );
  const action_delete_own_comment = action(() =>
    note.deleteComment.send({
      id: posted(setup.comments.get()).find((c) => c.body === "Title?")?.id ??
        "",
    })
  );
  return {
    // The refused verb throws inside its handler, which the runner reports
    // as a runtime error; it is expected.
    expectRuntimeErrors: ["Only its author can delete a comment."],
    [TESTS]: [
      {
        action: writeOwnProfile({ profile, name: "Grace" }),
        event: {},
        trustedUi: profileGesture,
      },
      { await: "ada-commented" },
      {
        assertion: assert(() =>
          posted(setup.comments.get())[0]?.body === "Friday"
        ),
      },
      { action: action_delete_adas_comment },
      {
        // Ada's comment stays, and so do the two anchors that hold it on
        // its text, which a delete would have removed.
        assertion: assert(() => {
          const [comment] = posted(setup.comments.get());
          const anchors = note.commentAnchors ?? {};
          return posted(setup.comments.get()).length === 1 &&
            comment?.body === "Friday" &&
            anchors[`${comment.id}:from`] === BODY.indexOf("Ship it") &&
            anchors[`${comment.id}:to`] ===
              BODY.indexOf("Ship it") + "Ship it".length;
        }),
      },
      {
        // Grace's refused delete reported nothing.
        assertion: assert(() => setup.activity.get().length === 1),
      },
      { action: action_append },
      {
        // Grace's edit is reported under an author of its own.
        assertion: assert(() =>
          setup.activity.get()[1]?.body === 'edited "Plan"' &&
          rowAuthor(setup, 1) !== undefined &&
          rowAuthor(setup, 1) !== rowAuthor(setup, 0)
        ),
      },
      { label: "grace-edited" },
      { action: action_comment },
      {
        assertion: assert(() => posted(setup.comments.get()).length === 2),
      },
      { label: "grace-commented" },
      { await: "ada-picked-grace" },
      { action: action_delete_own_comment },
      {
        assertion: assert(() => posted(setup.comments.get()).length === 1),
      },
      { label: "grace-deleted" },
    ],
  };
});

export default multiUserTest({ setup, participants: { ada, grace } });
