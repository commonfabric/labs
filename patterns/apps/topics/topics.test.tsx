/**
 * Single-runtime pattern tests for Topics (CT-1878).
 *
 * Complements multi-user.test.tsx (cross-runtime isolation and merge
 * behavior) and topics-rejections.test.tsx (thrown rejections on the mutating
 * verbs — those runs expect runtime errors): this file drives the happy paths
 * in one runtime — atomic agent signatures, body-at-create, label defaulting,
 * body updates, activity-based sorting, the board's bounded discovery index,
 * and the exported pure helpers. UI composer wrappers keep silent guards,
 * exercised here.
 */
import {
  action,
  assert,
  type Cell,
  Default,
  equals,
  FabricBytes,
  indexedCollections,
  NAME,
  pattern,
  Stream,
  TESTS,
  UI,
  Writable,
} from "commonfabric";
import {
  type MentionableRow,
  mentionableRowsOf,
} from "../../product/collection-naming/mentionable.ts";
import Topics, {
  activityOrderOf,
  submitProfileTopic,
  type TopicNames,
  type TopicPiece,
} from "./main.tsx";
import Topic, {
  type AddCommentResult,
  type AddLinkResult,
  dropMention,
  isSafeLinkUrl,
  type MentionEvent,
  saveProfileBody,
  saveProfileTitle,
  type SetBodyResult,
  snippet,
  submitProfileComment,
  submitProfileLink,
  TOPIC_STATE_VERSION,
  type TopicAuthor,
  topicAuthorFromPerson,
  topicAuthorLabel,
  type TopicComment,
  type TopicLink,
  type TopicLinkKind,
  type TopicMentionRefMap,
  type TopicMirrored,
  type TopicOutput,
  type TopicSummary,
  type UnmentionEvent,
  whenLabel,
} from "./topic.tsx";

/** Whether `value` is a cell, which is what a listing row's `topic` holds. */
const isTopicCell = (value: unknown): value is Cell<TopicOutput> =>
  typeof value === "object" && value !== null && "resolveAsCell" in value;

/**
 * The topic a listing row refers to, as the cell its outputs are read from
 * and its verbs are sent to, or `undefined` for a row that is not there.
 */
const topicOf = (row?: { topic: unknown }): Cell<TopicOutput> | undefined =>
  isTopicCell(row?.topic) ? row.topic.resolveAsCell() : undefined;

interface TestVNode {
  type: "vnode";
  name: string;
  // deno-lint-ignore no-explicit-any
  props: Record<string, any>;
  children: unknown[];
}

const isVNode = (node: unknown): node is TestVNode =>
  typeof node === "object" && node !== null &&
  (node as { type?: unknown }).type === "vnode";

function findAllByTag(
  node: unknown,
  tag: string,
  found: TestVNode[] = [],
): TestVNode[] {
  // Resolved before either test. A compiled reactive child arrives cell-backed,
  // and asking `Array.isArray` or `isVNode` of the cell rather than its value
  // stops the walk one level above what it was looking for — a guard that reds
  // on a correct render, which is no more use than one that misses a wrong one.
  // `propValue` returns a non-cell unchanged, so the plain path pays nothing.
  const resolved = propValue(node);
  if (Array.isArray(resolved)) {
    resolved.forEach((child) => findAllByTag(child, tag, found));
    return found;
  }
  if (!isVNode(resolved)) return found;
  if (resolved.name === tag) found.push(resolved);
  for (const child of resolved.children ?? []) findAllByTag(child, tag, found);
  return found;
}

// Compiled JSX props can be cell-backed even when the source expression was
// a plain string or boolean.
// deno-lint-ignore no-explicit-any
const propValue = (value: any): unknown =>
  value && typeof value.get === "function" ? value.get() : value;

// A faithful pre-authorship Topic projection: the legacy schema has no
// `createdBy` path at all, and its verbs declare no results. Pushing one into
// a current Topic's retained mentionable list exercises the mixed-version
// boundary that production migration must preserve.
//
// Its verbs carry the current declared arity because `Stream<E, R>`
// deliberately does not satisfy `Stream<E>` and the sibling projection is one
// contract for the whole list — verb arity is not the legacy dimension under
// test here, the absent `createdBy` path is. A genuinely older deployed
// sibling, whose verbs return nothing, stays valid against this same list at
// runtime: a declared result adds nothing to the generated schema (C3
// withdrawn — results flow schema-free through receipts), so the stored
// schema a legacy piece is validated against is unchanged.

/**
 * What a topic pattern deployed before the current paths existed publishes.
 *
 * Declared explicitly rather than inferred, because the shim returns undefined
 * for the paths it predates and an inferred `unknown` there would make the
 * output schema carry `{ type: "unknown" }` — which a consumer reads back as
 * undefined for reasons that have nothing to do with this test. Spelling the
 * shape out says the real thing: these paths are absent from a legacy sibling,
 * and `TopicPiece` — where they now carry a default and no `| undefined` — has
 * to survive being handed one.
 */
interface LegacyUnsignedTopicOutput {
  [NAME]?: string;
  title: string;
  body: string;
  comments: TopicComment[];
  links: TopicLink[];
  createdAt: number;
  createdBy: TopicAuthor | undefined;
  mentions: unknown[] | undefined;
  references: TopicMentionRefMap | undefined;
  mentioned: unknown[] | undefined;
  referencedBy: TopicSummary[] | undefined;
  commentCount: number | undefined;
  lastActivityAt: number | undefined;
  addComment: Stream<{ body: string }, AddCommentResult>;
  addLink: Stream<
    { kind: TopicLinkKind; url: string; label: string },
    AddLinkResult
  >;
  setBody: Stream<{ body: string }, SetBodyResult>;
  mention: Stream<MentionEvent>;
  unmention: Stream<UnmentionEvent>;
}

const LegacyUnsignedTopic = pattern<
  Record<PropertyKey, never>,
  LegacyUnsignedTopicOutput
>(() => {
  const addComment = action<{ body: string }, AddCommentResult>((event) => ({
    comment: {
      author: { kind: "person", name: "" },
      body: event.body,
      sentAt: 0,
    },
  }));
  const addLink = action<
    { kind: TopicLinkKind; url: string; label: string },
    AddLinkResult
  >((event) => ({
    link: { kind: event.kind, url: event.url, label: event.label },
  }));
  const setBody = action<{ body: string }, SetBodyResult>((event) => ({
    body: event.body,
  }));
  const mention = action<MentionEvent>(() => {});
  const unmention = action<UnmentionEvent>(() => {});
  return {
    title: "Legacy unsigned sibling",
    body: "",
    comments: [],
    links: [],
    createdAt: 1,
    // The retained mixed-version link materializes the legacy missing path as
    // a present undefined value, which must survive current list validation.
    createdBy: undefined,
    // Absent for the same reason `createdBy` is: this sibling predates these
    // paths, and the current projection has to accept that.
    //
    // These two now declare a default and no `| undefined` on `TopicPiece`,
    // which is exactly what this sibling is here to exercise: a retained
    // mixed-version link materializes a missing path as a present undefined,
    // and current list validation has to survive it.
    mentions: undefined,
    references: undefined,
    mentioned: undefined,
    referencedBy: undefined,
    commentCount: undefined,
    lastActivityAt: undefined,
    addComment,
    addLink,
    setBody,
    mention,
    unmention,
  };
});

// Stands in for Ada's profile picture; attribution copies the bytes without
// decoding them.
const ADA_PICTURE = [0x89, 0x50, 0x4e, 0x47];

const isAdaPicture = (picture: FabricBytes | undefined) =>
  picture?.slice().join() === ADA_PICTURE.join();

export default pattern(() => {
  const adaPicture = new FabricBytes(new Uint8Array(ADA_PICTURE));

  const board = Topics({});
  // The session-local UI controls are exercised on a topic this file
  // composes, whose outputs it reads directly.
  const directTopic = Topic({
    title: "Direct topic",
    body: "line one\nline two",
  });
  // A retained mixed-version list link can project the absent optional
  // createdBy path as an explicit undefined. Keep that sibling in a live
  // mentionable universe: the consumer must validate it without weakening
  // non-empty authorship away from TopicAuthor.
  const mixedMentionable = new Writable<
    TopicPiece[] | Default<[]>
  >([]);
  const mixedMentionConsumer = Topic({
    title: "Mixed mention consumer",
    mentionable: mixedMentionable,
  });

  // Deterministic bindings for the exact handlers used by Profile-backed UI
  // controls. Pattern tests do not provide a #profile wish result, so bind the
  // resolved snapshot values directly here rather than inventing a production
  // fallback identity.
  // Standalone: no board built this, so the composer is handed a collection
  // of its own to add the topic to, and a mention universe holding nothing.
  const profileBoard = indexedCollections<{ topics: TopicMirrored }>({
    topics: {
      columns: {
        title: "text",
        number: { type: "integer", path: ["shortName"] },
        authorKind: { type: "text", path: ["filedBy", "kind"] },
        authorName: { type: "text", path: ["filedBy", "name"] },
      },
      relations: ["mentioned", "mentions"],
    },
  });
  const profileFiled = profileBoard.query<{
    topic: Cell<{ createdBy?: TopicAuthor }>;
    title: string;
    number: number;
    authorKind: string;
    authorName: string;
  }>(`
    SELECT member_cf_link AS topic, title, number, authorKind, authorName
    FROM topics`);
  const profileMentionable = new Writable<TopicPiece[] | Default<[]>>([]);
  // The counter the composer is handed, standalone for the same reason: the
  // composer takes the next number from it and passes that number into the
  // topic it files, so a browser create is numbered as a headless one is.
  const profileLastNumber = new Writable<number>(0);
  // The map the composer writes the topic it files into, under its number.
  const profileNames = new Writable<TopicNames>({});
  // The count of topics filed that the composer adds one to.
  const profileTopicCount = new Writable<number>(0);
  const profileTitleDraft = new Writable("Profile topic");
  const profileComments = new Writable<TopicComment[] | Default<[]>>([]);
  const profileCommentDraft = new Writable("via the profile composer");
  const profileBody = new Writable<string | Default<"">>("old body");
  const profileBodyDraft = new Writable("profile-edited body");
  const profileEditingBody = new Writable(true);
  const profileBodyUpdatedBy = new Writable<
    TopicAuthor | Default<{ kind: "person"; name: "" }>
  >({ kind: "person", name: "" });
  const profileBodyUpdatedAt = new Writable<number | Default<0>>(0);
  const profileLinks = new Writable<TopicLink[] | Default<[]>>([]);
  const profileLinkUrlDraft = new Writable("https://example.com/profile-link");
  const profileLinkLabelDraft = new Writable("profile link");
  const profileLinkKindDraft = new Writable<TopicLinkKind>("session");
  // The durable map starts holding an entry the edit never touches, so a save
  // that published a stale or empty map would be visible as its loss.
  // deno-lint-ignore ban-types
  const profileReferences = new Writable<TopicMentionRefMap | Default<{}>>({
    kept: { destination: undefined, modifiedTitle: false },
  });
  const profileReferencesDraft = new Writable<TopicMentionRefMap>({
    kept: { destination: undefined, modifiedTitle: false },
    minted: { destination: undefined, modifiedTitle: true },
  });
  const profileUpgrade = {
    topicStateVersion: new Writable(TOPIC_STATE_VERSION),
    createdByName: new Writable<unknown>(),
    createdBy: new Writable<TopicAuthor | undefined>(),
    comments: profileComments,
    commentCount: new Writable(0),
    lastActivityAt: new Writable(0),
    links: profileLinks,
    createdAt: 0,
    bodyUpdatedAt: profileBodyUpdatedAt,
    titleUpdatedAt: new Writable(0),
  };
  // Render the same cells the deterministic Profile handlers mutate. This
  // keeps their behavior and the detail UI in one end-to-end test path without
  // inventing a fallback identity for the pattern-test runtime.
  const profileTopic = Topic({
    ...profileUpgrade,
    title: "Profile-authored topic",
    body: profileBody,
    comments: profileComments,
    links: profileLinks,
    bodyUpdatedBy: profileBodyUpdatedBy,
    bodyUpdatedAt: profileBodyUpdatedAt,
  });

  const profileSubmitTopic = submitProfileTopic({
    board: profileBoard,
    mentionable: profileMentionable,
    lastNumber: profileLastNumber,
    names: profileNames,
    topicCount: profileTopicCount,
    newTitle: profileTitleDraft,
    profileName: " Ada ",
  });

  const profileSubmitComment = submitProfileComment({
    upgrade: profileUpgrade,
    comments: profileComments,
    commentDraft: profileCommentDraft,
    profileName: "Ada",
    profileFace: { picture: adaPicture },
  });
  // A profile with avatar text and no picture: its comments carry the text.
  const textComments = new Writable<TopicComment[] | Default<[]>>([]);
  const textCommentDraft = new Writable("from a profile with no picture");
  const textSubmitComment = submitProfileComment({
    upgrade: {
      ...profileUpgrade,
      comments: textComments,
      commentCount: new Writable(0),
      lastActivityAt: new Writable(0),
    },
    comments: textComments,
    commentDraft: textCommentDraft,
    profileName: "Grace",
    profileFace: { avatar: "🦊" },
  });
  // A composer click carries its text, and the composer's draft holds the
  // edit it sent; the headless draft holds other text. The comment is the
  // click's text, the composer's draft is cleared keeping its revision, and
  // the headless draft is left as is.
  const carriedComments = new Writable<TopicComment[] | Default<[]>>([]);
  const carriedCommentDraft = new Writable("not what the click sent");
  const carriedComposer = new Writable({
    value: "carried by the click",
    revision: "sent",
  });
  const carriedSubmitComment = submitProfileComment({
    upgrade: {
      ...profileUpgrade,
      comments: carriedComments,
      commentCount: new Writable(0),
      lastActivityAt: new Writable(0),
    },
    comments: carriedComments,
    commentDraft: carriedCommentDraft,
    commentComposer: carriedComposer,
    profileName: "Ada",
  });
  // The same click after the composer was edited again: that newer edit was
  // not sent, so it stays.
  const editedComments = new Writable<TopicComment[] | Default<[]>>([]);
  const editedComposer = new Writable({
    value: "typed after the send",
    revision: "newer",
  });
  const editedSubmitComment = submitProfileComment({
    upgrade: {
      ...profileUpgrade,
      comments: editedComments,
      commentCount: new Writable(0),
      lastActivityAt: new Writable(0),
    },
    comments: editedComments,
    commentDraft: new Writable(""),
    commentComposer: editedComposer,
    profileName: "Ada",
  });
  const profileSaveBody = saveProfileBody({
    upgrade: profileUpgrade,
    body: profileBody,
    bodyDraft: profileBodyDraft,
    references: profileReferences,
    referencesDraft: profileReferencesDraft,
    editingBody: profileEditingBody,
    bodyUpdatedBy: profileBodyUpdatedBy,
    bodyUpdatedAt: profileBodyUpdatedAt,
    profileName: "Ada",
  });
  const profileSubmitLink = submitProfileLink({
    upgrade: profileUpgrade,
    links: profileLinks,
    linkUrlDraft: profileLinkUrlDraft,
    linkLabelDraft: profileLinkLabelDraft,
    linkKindDraft: profileLinkKindDraft,
    profileName: "Ada",
  });

  // --- actions ---

  // The verbs, and every read of what they write, are exercised on a topic
  // this file composes. What `addTopic` creates is asserted through the
  // board's rows below.
  const boardVerbTopic = Topic({
    title: "Board verb target",
    createdBy: { kind: "agent", name: "Sol" },
  });

  const action_add_first_topic = action(() => {
    board.addTopic.send({ title: "  First topic  ", agentName: "  Sol  " });
  });
  const action_add_second_topic = action(() => {
    board.addTopic.send({ title: "Second topic", agentName: "Fable" });
  });
  // Body at create: the create's atomic unit — no reader observes a
  // title-only halfway state, and created-with is not an update (the
  // bodyUpdatedBy/At stamps stay unset; createdBy covers authorship).
  const action_add_third_topic = action(() => {
    board.addTopic.send({
      title: "Composed topic",
      body: "    indented code\nline two\n",
      agentName: "Sol",
    });
  });
  const action_link_unsigned_mixed_version_sibling = action(() => {
    mixedMentionable.push(
      LegacyUnsignedTopic({}) as TopicPiece,
    );
  });

  // The unsigned caller is gone. `agentName` is required on every verb, so
  // there is no legacy board, no hidden name cell, and no unsigned mutation to
  // exercise — a call without a signature now rejects, which
  // `topics-rejections.test.tsx` is where it is proven. What that retires with
  // it: the `myName` fallback, the `createdByName` and `authorName` mirrors it
  // filled, and the `setBody` path that wrote a body while leaving the
  // PREVIOUS author's stamps on it.
  const action_comment_signed = action(() => {
    boardVerbTopic.addComment.send({
      body: "hello thread",
      agentName: "Sol",
    });
  });
  const action_set_body = action(() => {
    boardVerbTopic.setBody.send({
      body: "line one\nline two",
      agentName: "Sol",
    });
  });
  const action_link_valid_unlabeled = action(() => {
    boardVerbTopic.addLink.send({
      kind: "pr",
      url: "https://github.com/commonfabric/labs/pull/4643",
      label: "  ",
      agentName: "Sol",
    });
  });
  const action_comment_first_again = action(() => {
    boardVerbTopic.addComment.send({
      body: "bumping the first topic",
      agentName: "Sol",
    });
  });

  const action_submit_profile_topic = action(() => {
    profileSubmitTopic.send();
  });
  const action_submit_profile_comment = action(() => {
    profileSubmitComment.send();
  });
  const action_submit_text_comment = action(() => {
    textSubmitComment.send();
  });
  const action_submit_carried_comment = action(() => {
    // The stream is published as `Stream<void>`; a click sends it more.
    carriedSubmitComment.send(
      {
        target: {
          value: "carried by the click",
          dataset: { draftRevision: "sent" },
        },
      } as never,
    );
    editedSubmitComment.send(
      {
        target: {
          value: "carried by the click",
          dataset: { draftRevision: "sent" },
        },
      } as never,
    );
  });
  const action_save_profile_body = action(() => {
    profileSaveBody.send();
  });
  const action_submit_profile_link = action(() => {
    profileSubmitLink.send();
  });
  const action_start_profile_body_edit = action(() => {
    profileTopic.startEditBody.send();
  });

  // --- UI-affordance flows (the same paths the rendered controls drive) ---

  const action_submit_blank_comment_draft = action(() => {
    directTopic.commentDraft.set("   ");
    directTopic.submitComment.send();
  });
  // Edit flows are split across test steps: startEditBody's handler runs in
  // the scheduler AFTER this action body, so a same-action draft-set would be
  // overwritten by the handler's own body→draft copy.
  const action_start_edit = action(() => {
    directTopic.startEditBody.send();
  });
  const action_cancel_edit = action(() => {
    directTopic.bodyDraft.set("abandoned draft");
    directTopic.cancelEditBody.send();
  });
  const action_submit_blank_link_draft = action(() => {
    directTopic.linkUrlDraft.set("   ");
    directTopic.submitLink.send();
  });
  // --- assertions ---

  const assert_initial = assert(() =>
    board.topicCount === 0 &&
    (board.topics ?? []).length === 0 &&
    (board.mentionable ?? []).length === 0
  );
  const assert_explicit_undefined_author_projection = assert(() =>
    mixedMentionable.get().length === 1 &&
    // The explicit undefined was accepted, then shaped through the declared
    // compatibility default for downstream readers.
    mixedMentionable.get()[0]?.createdBy?.name === "" &&
    mixedMentionable.get()[0]?.commentCount === 0 &&
    mixedMentionable.get()[0]?.lastActivityAt === 0 &&
    mixedMentionable.get()[0]?.[NAME] === "" &&
    // The consumer holding that list materialized rather than failing argument
    // validation on the mixed-version link.
    mixedMentionConsumer[NAME] === "Mixed mention consumer"
  );

  const assert_first_topic = assert(() =>
    board.topicCount === 1 &&
    board.topics?.[0]?.title === "First topic" &&
    topicOf(board.topics?.[0])?.key("body").get() === "" &&
    board.topics?.[0]?.authorKind === "agent" &&
    board.topics?.[0]?.authorName === "Sol" &&
    (board.topics?.[0]?.createdAt ?? 0) > 0 &&
    board.topics?.[0]?.commentCount === 0 &&
    board.topics?.[0]?.lastActivityAt === board.topics?.[0]?.createdAt &&
    board.topics?.[0]?.[NAME] === "First topic"
  );

  const assert_comment_landed = assert(() =>
    boardVerbTopic.commentCount === 1 &&
    boardVerbTopic.comments?.[0]?.author?.kind === "agent" &&
    boardVerbTopic.comments?.[0]?.author?.name === "Sol" &&
    boardVerbTopic.comments?.[0]?.body === "hello thread" &&
    (boardVerbTopic.comments?.[0]?.sentAt ?? 0) > 0 &&
    (boardVerbTopic.lastActivityAt ?? 0) >= (boardVerbTopic.createdAt ?? 0)
  );

  const assert_body_set = assert(() =>
    boardVerbTopic.body === "line one\nline two" &&
    boardVerbTopic.bodyUpdatedBy?.kind === "agent" &&
    boardVerbTopic.bodyUpdatedBy?.name === "Sol" &&
    (boardVerbTopic.bodyUpdatedAt ?? 0) > 0
  );

  // A valid https link with a blank label defaults its label to the URL.
  const assert_link_added = assert(() =>
    (boardVerbTopic.links ?? []).length === 1 &&
    boardVerbTopic.links?.[0]?.kind === "pr" &&
    boardVerbTopic.links?.[0]?.label ===
      "https://github.com/commonfabric/labs/pull/4643" &&
    boardVerbTopic.links?.[0]?.addedBy?.name === "Sol" &&
    (boardVerbTopic.links?.[0]?.addedAt ?? 0) > 0
  );

  const assert_second_topic = assert(() =>
    board.topicCount === 2 &&
    board.topics?.[1]?.title === "Second topic" &&
    board.topics?.[1]?.authorKind === "agent" &&
    board.topics?.[1]?.authorName === "Fable" &&
    board[NAME] === "Topics (2)"
  );

  const assert_third_topic = assert(() =>
    board.topicCount === 3 &&
    board.topics?.[2]?.title === "Composed topic" &&
    board.topics?.[2]?.authorName === "Sol" &&
    // The body given at create is stored verbatim, as `setBody` stores one:
    // whitespace-sensitive Markdown has to survive. It is read off the topic
    // the row refers to, since a row carries no body. That the create is not
    // recorded as a body update is asserted in
    // `integration/topic-board-child-contract.test.ts`.
    topicOf(board.topics?.[2])?.key("body").get() ===
      "    indented code\nline two\n"
  );

  const assert_blank_draft_rejected = assert(() =>
    directTopic.commentCount === 0
  );

  // startEditBody copied the current body into the draft and opened the editor.
  const assert_editing = assert(() =>
    directTopic.editingBody === true &&
    directTopic.bodyDraft.get() === "line one\nline two"
  );

  const assert_edit_cancelled = assert(() =>
    directTopic.editingBody === false &&
    directTopic.body === "line one\nline two"
  );

  const assert_profile_topic_submitted = assert(() => {
    const list = profileFiled.result ?? [];
    return list.length === 1 &&
      list[0]?.title === "Profile topic" &&
      list[0]?.authorKind === "person" &&
      list[0]?.authorName === "Ada" &&
      // Only a comment's author carries the picture, being the one shown.
      list[0]?.topic.get()?.createdBy?.picture === undefined &&
      profileTitleDraft.get() === "";
  });

  // The browser composer takes its number from the counter it is handed, in
  // the transaction that files the topic, and passes it into the topic: the
  // counter holds `1` and the collection mirrors `1` as the topic's number.
  // It adds one to the count of topics filed in that transaction too.
  const assert_profile_topic_numbered = assert(() =>
    profileLastNumber.get() === 1 &&
    profileTopicCount.get() === 1 &&
    profileFiled.result?.[0]?.number === 1
  );

  // A comment's author carries the face the Profile gives, a picture blob,
  // picture bytes or avatar text, and none when it gives none.
  const assert_author_carries_face = assert(() => {
    const text = topicAuthorFromPerson("Ada", { avatar: "🦊" });
    const picture = topicAuthorFromPerson("Ada", {
      picture: new FabricBytes(new Uint8Array(ADA_PICTURE)),
    });
    const blob = topicAuthorFromPerson("Ada", {
      pictureBlob: { space: "did:key:z6MkAdaSpace", id: "ada-picture" },
    });
    const none = topicAuthorFromPerson("Ada");
    return text?.avatar === "🦊" && text.picture === undefined &&
      text.pictureBlob === undefined &&
      isAdaPicture(picture?.picture) && picture?.avatar === undefined &&
      picture?.pictureBlob === undefined &&
      blob?.pictureBlob?.space === "did:key:z6MkAdaSpace" &&
      blob.pictureBlob.id === "ada-picture" && blob.picture === undefined &&
      blob.avatar === undefined &&
      none?.avatar === undefined && none?.picture === undefined &&
      none?.pictureBlob === undefined;
  });

  const assert_profile_comment_submitted = assert(() => {
    const list = profileComments.get() ?? [];
    return list.length === 1 &&
      list[0]?.body === "via the profile composer" &&
      list[0]?.author?.kind === "person" &&
      list[0]?.author?.name === "Ada" &&
      isAdaPicture(list[0]?.author?.picture) &&
      list[0]?.author?.avatar === undefined &&
      (list[0]?.sentAt ?? 0) > 0 &&
      profileCommentDraft.get() === "";
  });
  const assert_text_comment_carries_avatar = assert(() => {
    const author = (textComments.get() ?? [])[0]?.author;
    return author?.name === "Grace" && author.avatar === "🦊" &&
      author.picture === undefined;
  });

  const assert_carried_comment_submitted = assert(() => {
    const list = carriedComments.get() ?? [];
    const composer = carriedComposer.get();
    return list.length === 1 && list[0]?.body === "carried by the click" &&
      composer.value === "" && composer.revision === "sent" &&
      carriedCommentDraft.get() === "not what the click sent";
  });
  const assert_newer_composer_edit_kept = assert(() => {
    const list = editedComments.get() ?? [];
    const composer = editedComposer.get();
    return list.length === 1 && list[0]?.body === "carried by the click" &&
      composer.value === "typed after the send" &&
      composer.revision === "newer";
  });

  const assert_profile_body_saved = assert(() =>
    profileBody.get() === "profile-edited body" &&
    profileBodyUpdatedBy.get()?.kind === "person" &&
    profileBodyUpdatedBy.get()?.name === "Ada" &&
    profileBodyUpdatedAt.get() > 0 &&
    profileEditingBody.get() === false
  );

  // The staged map publishes with the prose, entry for entry: the one the
  // draft minted arrives, and the one it inherited survives.
  const assert_profile_references_published = assert(() => {
    const published = (profileReferences.get() ?? {}) as TopicMentionRefMap;
    return Object.keys(published).toSorted().join(",") === "kept,minted" &&
      published.minted?.modifiedTitle === true &&
      published.kept?.modifiedTitle === false;
  });

  const assert_profile_link_submitted = assert(() => {
    const list = profileLinks.get() ?? [];
    return list.length === 1 &&
      list[0]?.kind === "session" &&
      list[0]?.url === "https://example.com/profile-link" &&
      list[0]?.label === "profile link" &&
      list[0]?.addedBy?.kind === "person" &&
      list[0]?.addedBy?.name === "Ada" &&
      list[0]?.addedBy?.picture === undefined &&
      (list[0]?.addedAt ?? 0) > 0 &&
      profileLinkUrlDraft.get() === "" &&
      profileLinkLabelDraft.get() === "" &&
      profileLinkKindDraft.get() === "web";
  });

  // A topic that has never run publishes no `lastActivityAt`, and the row
  // coalesces that absence to 0. Ordering on the 0 would file the newest topic
  // on the board below every topic that has ever run, so the order falls back
  // to `createdAt`, which a cold row always carries.
  const assert_cold_row_orders_by_created_at = assert(() =>
    activityOrderOf({ lastActivityAt: 0, createdAt: 1700 }) === 1700 &&
    activityOrderOf({ lastActivityAt: undefined, createdAt: 1700 }) === 1700
  );

  // A topic that HAS run orders by its published activity, which is what the
  // fallback must not mask: `lastActivityAt` is a max including `createdAt`,
  // so a real value is always the later of the two and never 0.
  const assert_warm_row_orders_by_last_activity = assert(() =>
    activityOrderOf({ lastActivityAt: 2500, createdAt: 1700 }) === 2500
  );

  // The ordering this exists for, stated as the comparison the sort makes: a
  // cold topic filed AFTER a warm one still sorts above it. Fixed inputs that
  // disagree with the defect — under the old `?? 0` the cold row scored 0 and
  // lost to every warm row, whatever its filing time.
  const assert_cold_new_topic_outranks_an_older_warm_one = assert(() => {
    const coldAndNew = { lastActivityAt: 0, createdAt: 9000 };
    const warmAndOld = { lastActivityAt: 8000, createdAt: 1000 };
    return activityOrderOf(coldAndNew) > activityOrderOf(warmAndOld);
  });

  const assert_pure_helpers = assert(() =>
    snippet("a b  c", 3) === "a b…" &&
    snippet("hi", 10) === "hi" &&
    whenLabel(0) === "" &&
    whenLabel(1783560681000).startsWith("Jul ") &&
    isSafeLinkUrl("https://example.com") === true &&
    isSafeLinkUrl("HTTP://EXAMPLE.COM") === true &&
    isSafeLinkUrl("javascript:alert(1)") === false &&
    isSafeLinkUrl("   ") === false &&
    // An author with no name reads as "someone" rather than as blank; the
    // legacy display name that used to stand in here is retired.
    topicAuthorLabel({ kind: "person", name: "" }) === "someone" &&
    topicAuthorLabel({ kind: "agent", name: "Sol" }) === "Sol (agent)"
  );

  // --- index: the board's bounded discovery surface ---

  // The rows mirror the board at the two-topic point, and their scalars
  // answer the survey questions directly.
  //
  // Runs while the harness still evaluates the board's card-list computed, so
  // the card branches render (and count as covered), not just the data layer.
  const assert_index_baseline = assert(() =>
    (board.index ?? []).length === 2 &&
    board.index?.[0]?.title === "First topic" &&
    (board.index?.[0]?.createdAt ?? 0) > 0 &&
    board.index?.[0]?.authorKind === "agent" &&
    board.index?.[0]?.authorName === "Sol" &&
    (board.index?.[0]?.lastActivityAt ?? 0) >=
      (board.index?.[0]?.createdAt ?? 0) &&
    board.index?.[1]?.title === "Second topic"
  );

  // The bound itself: serializing the whole index carries no expanded piece
  // content (body/comments/links), no verb streams, and no runtime values —
  // the declared schema, not reader discipline, is the guarantee.
  const assert_index_bounded = assert(() => {
    const rows = board.index ?? [];
    if (rows.length < 2) return false;
    const serialized = JSON.stringify(rows);
    return !serialized.includes('"body"') &&
      !serialized.includes('"comments"') &&
      !serialized.includes('"links"') &&
      !serialized.includes('"addComment"') &&
      !serialized.includes('"setBody"') &&
      !serialized.includes('"addLink"') &&
      !serialized.includes("vnode");
  });

  // The index tracks the board rather than snapshotting it: a topic added
  // later gets its own row, with its own scalars.
  const assert_index_tracks_the_board = assert(() =>
    (board.index ?? []).length === 3 &&
    board.index?.[2]?.title === "Composed topic" &&
    board.index?.[2]?.authorName === "Sol"
  );

  // Pin the persisted navigation contract directly. A cold renderer must see
  // ordinary cf-cell-link destinations, never pattern-owned handler streams —
  // a card addresses the topic's own cell, so the markup survives a reload
  // that no ephemeral event stream would.
  const assert_cell_link_markup = assert(() => {
    const openLinks = findAllByTag(board[UI], "cf-cell-link");
    if (openLinks.length === 0) return false;
    const topics = board.topics ?? [];
    return openLinks.every((link) =>
      propValue(link.props.label) === "Open" &&
      propValue(link.props.static) === true &&
      link.props.onClick === undefined &&
      link.props["oncf-click"] === undefined &&
      // What the link points at is half the contract, and the half a rendered
      // card still looks right without. A binding to anything but the topic —
      // a view built for the card, a step into the board's own list — renders
      // the same chip, so the comparison below is what separates them: the
      // bound cell has to resolve to a topic the board holds.
      topics.some((row) => equals(topicOf(row) as object, link.props["$cell"]))
    );
  });

  // --- mentionable: the board's mention index ---

  // The mention index mirrors the board as COPIES plus a reference: the two
  // strings the autocomplete needs are in the rows themselves, and `piece`
  // is the topic each row stands for — the same document, by identity.
  const assert_mention_index_baseline = assert(() =>
    (board.mentionable ?? []).length === 2 &&
    board.mentionable?.[0]?.[NAME] === "First topic" &&
    board.mentionable?.[0]?.title === "First topic" &&
    board.mentionable?.[1]?.[NAME] === "Second topic" &&
    equals(
      board.mentionable?.[0]?.piece as object,
      topicOf(board.topics?.[0]) as object,
    ) &&
    equals(
      board.mentionable?.[1]?.piece as object,
      topicOf(board.topics?.[1]) as object,
    )
  );

  // The bound: one self-contained list of scalars and held references.
  // Serializing every row carries no expanded topic content, no verb
  // streams, and no runtime values — the copies plus a link each, nothing
  // else. The declared row schema, not reader discipline, is the guarantee.
  const assert_mention_index_bounded = assert(() => {
    const rows = board.mentionable ?? [];
    if (rows.length < 2) return false;
    const serialized = JSON.stringify(rows);
    return !serialized.includes('"body"') &&
      !serialized.includes('"comments"') &&
      !serialized.includes('"addComment"') &&
      !serialized.includes("vnode");
  });

  // The index tracks the board rather than snapshotting it: a topic added
  // later gets its own row, standing for the new topic by identity.
  const assert_mention_index_tracks_the_board = assert(() =>
    (board.mentionable ?? []).length === 3 &&
    board.mentionable?.[2]?.[NAME] === "Composed topic" &&
    equals(
      board.mentionable?.[2]?.piece as object,
      topicOf(board.topics?.[2]) as object,
    )
  );

  // The derivation's own rules, on sources built by hand:
  // a mid-sync entry contributes no row, the display name falls back to the
  // persisted title until a topic derives its `[NAME]` (and past a blank
  // one), the collection's name for a member is copied off the member's own
  // and reads blank where it has none, and a row records its SOURCE as
  // `piece` — identity, not a copy.
  const assert_mention_index_rows_pure = assert(() => {
    const named = {
      get: () => ({ [NAME]: "Named", title: "Titled", shortName: "42" }),
    };
    const cold = {
      get: () => ({ title: "Cold title" }),
    };
    const blankName = { get: () => ({ [NAME]: "", title: "Blank name" }) };
    const midSync = { get: () => undefined };
    const rows = mentionableRowsOf(
      [named, cold, midSync, blankName, undefined],
    );
    return rows.length === 3 &&
      rows[0]?.[NAME] === "Named" &&
      rows[0]?.title === "Titled" &&
      rows[0]?.shortName === "42" &&
      rows[0]?.piece === named &&
      rows[1]?.[NAME] === "Cold title" &&
      rows[1]?.shortName === "" &&
      rows[2]?.[NAME] === "Blank name" &&
      rows[2]?.piece === blankName;
  });

  // A topic accepts a list of universe rows as its mention universe. The consumer
  // materializing proves the three-string demand validates a row list; the
  // read-back proves the row landed with its copies intact and its piece
  // still a reference, not a flattened copy of the cell.
  const rowPieceTarget = new Writable({ title: "Row piece target" });
  const rowUniverse = new Writable<MentionableRow[] | Default<[]>>([]);
  const rowUniverseConsumer = Topic({
    title: "Row universe consumer",
    mentionable: rowUniverse,
  });
  const action_seed_row_universe = action(() => {
    rowUniverse.push({
      [NAME]: "Seeded row",
      title: "Seeded row",
      shortName: "7",
      piece: rowPieceTarget,
    });
  });
  const assert_row_universe_accepted = assert(() =>
    rowUniverse.get().length === 1 &&
    rowUniverse.get()[0]?.[NAME] === "Seeded row" &&
    rowUniverse.get()[0]?.shortName === "7" &&
    equals(rowUniverse.get()[0]?.piece as object, rowPieceTarget) &&
    rowUniverseConsumer[NAME] === "Row universe consumer"
  );

  // --- mention retraction through the UI affordance ---

  // The rules of the board's backlinks are covered by `keyedBoard` below.
  // What stays here is the part that never needed a board: `dropMention` is
  // a UI affordance over a caller's own list, and it needs two piece
  // identities and nothing else.
  // Plain cells rather than Topic pieces. `dropMention` removes by IDENTITY —
  // `removeByValue` matches a cell by its link — so a cell is a faithful stand
  // -in for the piece a real caller would hold, and the rule under test is the
  // same.
  // `mention` and `unmention` themselves, on a directly held topic. Each one
  // writes the topic's OWN `mentioned` list, and the set semantics that make
  // them mergeable are the part worth pinning here.
  // --- Stamped removals (Stage C item 1) ---
  //
  // A retraction stamps the record and leaves it in place. Driven on a
  // directly held topic that owns its own cells, for the reason the mention
  // cases below are: these verbs write the topic's OWN lists. The comment
  // verbs are handed a REFERENCE to a stored element; the link retraction
  // below names its record by `url`.
  const retractionComments = new Writable<TopicComment[]>([]);
  const retractionLinks = new Writable<TopicLink[]>([]);
  const retractionSubject = Topic({
    title: "Retraction subject",
    comments: retractionComments,
    links: retractionLinks,
  });

  const action_retraction_setup = action(() => {
    retractionSubject.addComment.send({
      body: "first thought",
      agentName: "Sol",
    });
    // A second comment, so the thread's sort comparator actually compares.
    // One comment sorts without ever calling it, which leaves the ordering
    // rule — the thing that decides what a reader sees first — unexercised.
    retractionSubject.addComment.send({
      body: "second thought",
      agentName: "Sol",
    });
    retractionSubject.addLink.send({
      url: "https://example.com/a-page",
      agentName: "Sol",
    });
  });

  const action_edit_comment = action(() => {
    retractionSubject.editComment.send({
      comment: retractionComments.key(0),
      body: "first thought, revised",
      agentName: "Sol",
    });
  });

  // An edit revises the body and stamps `editedAt`, leaving `author` and
  // `sentAt` alone: an edit changes what was said, not who said it.
  const assert_comment_edited = assert(() =>
    retractionSubject.commentCount === 2 &&
    retractionSubject.comments?.[0]?.body === "first thought, revised" &&
    retractionSubject.comments?.[0]?.author?.name === "Sol" &&
    (retractionSubject.comments?.[0]?.editedAt ?? 0) > 0 &&
    retractionSubject.comments?.[0]?.removedAt === undefined
  );

  // What the view projection actually carries, which reading the stored
  // records cannot tell you. `commentsView` filters inside `computed()` and
  // its lambda touches only `removedAt`, so if this family's demand is
  // usage-lowered all the way down, the rendered rows would come back with
  // their bodies absent and every assertion above would still pass. Asserting
  // through the render is the only place that shows.
  const assert_rendered_thread_carries_bodies = assert(() => {
    const serialized = JSON.stringify(retractionSubject[UI]);
    return serialized.includes("first thought, revised") &&
      serialized.includes("Sol");
  });

  const action_remove_comment = action(() => {
    retractionSubject.removeComment.send({
      comment: retractionComments.key(0),
      agentName: "Sol",
    });
  });

  // Stamped, not deleted: the record is still stored and still carries what it
  // said, while the count stops counting it.
  const assert_comment_retracted = assert(() =>
    retractionSubject.commentCount === 1 &&
    (retractionSubject.comments ?? []).length === 2 &&
    retractionSubject.comments?.[0]?.body === "first thought, revised" &&
    (retractionSubject.comments?.[0]?.removedAt ?? 0) > 0 &&
    retractionSubject.comments?.[0]?.removedBy?.name === "Sol"
  );

  // The reason the design is stamped rather than deleted, stated as the
  // invariant rather than as a before-and-after. `lastActivityAt` is a max
  // over what the arrays HOLD, so the retracted comment's own stamps are
  // still in it — and the retraction, being the newest thing that happened,
  // is what the max now equals. Skip retracted records in `activityOf()`
  // and this reads the link's older `addedAt` instead, which is exactly the
  // backwards move that would reorder the board under a reader.
  const assert_retraction_moved_activity_forward = assert(() =>
    (retractionSubject.comments?.[0]?.removedAt ?? 0) > 0 &&
    retractionSubject.lastActivityAt ===
      retractionSubject.comments?.[0]?.removedAt
  );

  // And the other direction: a retracted comment leaves the rendered thread,
  // so the filter that `commentCount` applies is the same one the reader sees.
  const assert_retracted_comment_leaves_the_render = assert(() => {
    const serialized = JSON.stringify(retractionSubject[UI]);
    return !serialized.includes("first thought, revised");
  });

  const action_remove_link_by_url = action(() => {
    retractionSubject.removeLink.send({
      url: "https://example.com/a-page",
      agentName: "Sol",
    });
  });

  // The url spelling reaches a stored record — the spelling that exists
  // because a link carries no fid for a CLI caller to name.
  const assert_link_retracted = assert(() =>
    (retractionSubject.links ?? []).length === 1 &&
    (retractionSubject.links?.[0]?.removedAt ?? 0) > 0 &&
    retractionSubject.links?.[0]?.removedBy?.name === "Sol"
  );

  const mentionSubject = Topic({ title: "Mention subject" });
  // Plain cells, because `MentionEvent.topic` declares `Writable<{ title }>`
  // rather than a piece, and the verb matches by cell identity.
  const mentionTargetA = new Writable({ title: "Mention target A" });
  const mentionTargetB = new Writable({ title: "Mention target B" });
  // A link on the same topic, so the outbound-reference derivation runs over
  // all three of its sources rather than two. A web URL names no piece, so it
  // resolves to nothing and is filtered out — the mention counts below are
  // unaffected, which is the point: a link that is just a link adds no edge.
  const action_mention_subject_gets_a_link = action(() => {
    mentionSubject.addLink.send({
      url: "https://example.com/not-a-piece",
      agentName: "Sol",
    });
  });
  const assert_plain_link_is_no_mention = assert(() =>
    (mentionSubject.links ?? []).length === 1 &&
    (mentionSubject.mentions ?? []).length === 0
  );

  const action_mention_one = action(() => {
    mentionSubject.mention?.send({ topic: mentionTargetA });
  });
  const assert_mention_recorded = assert(() =>
    (mentionSubject.mentions ?? []).length === 1
  );
  const action_mention_same_again = action(() => {
    mentionSubject.mention?.send({ topic: mentionTargetA });
  });
  // A set-add, not an append: referencing the same piece twice is one
  // reference, which is what makes concurrent mentions mergeable.
  const assert_repeat_mention_is_one = assert(() =>
    (mentionSubject.mentions ?? []).length === 1
  );
  const action_mention_second = action(() => {
    mentionSubject.mention?.send({ topic: mentionTargetB });
  });
  const assert_two_distinct_mentions = assert(() =>
    (mentionSubject.mentions ?? []).length === 2
  );
  const action_unmention_first = action(() => {
    mentionSubject.unmention?.send({ topic: mentionTargetA });
  });
  // Removal resolves against durable state rather than rewriting the array,
  // so the survivor stays the reference it was.
  const assert_only_the_retracted_one_left = assert(() =>
    (mentionSubject.mentions ?? []).length === 1 &&
    equals((mentionSubject.mentions ?? [])[0] as object, mentionTargetB)
  );

  const mentionOne = new Writable({ tag: "mention one" });
  const mentionTwo = new Writable({ tag: "mention two" });
  const uiMentioned = new Writable<unknown[] | Default<[]>>([]);
  const action_ui_mentions_two = action(() => {
    uiMentioned.push(mentionOne);
    uiMentioned.push(mentionTwo);
  });
  const uiDropMention = dropMention({
    upgrade: profileUpgrade,
    mentioned: uiMentioned,
    topic: mentionOne,
  });
  const action_drop_one_from_ui = action(() => {
    uiDropMention.send();
  });
  const assert_ui_dropped_only_that_one = assert(() =>
    uiMentioned.get().length === 1 &&
    // The survivor is still the piece it was, not a flattened copy of it.
    equals(uiMentioned.get()[0] as object, mentionTwo)
  );

  // A piece with no board wired in shows no inbound references rather than
  // failing: `board` is optional, as `mentionable` is.
  const assert_boardless_topic_has_no_backlinks = assert(() =>
    (directTopic.referencedBy ?? []).length === 0
  );

  // --- Backlinks: a topic asks the board's collection who mentions it ---

  // Three topics filed through the board, which adds each to its collection
  // and hands each its handle. The board lists them in number order, and a
  // row's `topic` is where the test reaches a topic's verbs and outputs.
  const keyedBoard = Topics({});
  const action_keyed_board_files_three = action(() => {
    keyedBoard.addTopic.send({ title: "Keyed one", agentName: "Sol" });
    keyedBoard.addTopic.send({ title: "Keyed two", agentName: "Sol" });
    keyedBoard.addTopic.send({ title: "Keyed three", agentName: "Sol" });
  });
  // The steps after this one reach each topic through its row, so the rows
  // are asserted listed first.
  const assert_keyed_board_lists_three = assert(() =>
    (keyedBoard.topics ?? []).length === 3 &&
    keyedBoard.topics?.[2]?.shortName === "3"
  );
  const action_keyed_mentions = action(() => {
    // The first topic is mentioned by the second and the third, and by
    // itself, which earns it no backlink.
    const rows = keyedBoard.topics ?? [];
    const one = topicOf(rows[0]);
    if (!one) return;
    topicOf(rows[1])?.key("mention").send({ topic: one });
    topicOf(rows[2])?.key("mention").send({ topic: one });
    one.key("mention").send({ topic: one });
  });
  const assert_keyed_topic_lists_its_mentioners = assert(() => {
    const rows = keyedBoard.topics ?? [];
    const first = (topicOf(rows[0])?.key("referencedBy").get() ??
      []) as object[];
    return first.length === 2 &&
      first.some((topic) => equals(topic, topicOf(rows[1]) as object)) &&
      first.some((topic) => equals(topic, topicOf(rows[2]) as object)) &&
      (topicOf(rows[1])?.key("referencedBy").get() ?? []).length === 0 &&
      (topicOf(rows[2])?.key("referencedBy").get() ?? []).length === 0;
  });
  const action_keyed_third_unmentions = action(() => {
    const rows = keyedBoard.topics ?? [];
    const one = topicOf(rows[0]);
    if (one) topicOf(rows[2])?.key("unmention").send({ topic: one });
  });
  const assert_keyed_unmention_drops_one_backlink = assert(() => {
    const rows = keyedBoard.topics ?? [];
    const first = (topicOf(rows[0])?.key("referencedBy").get() ??
      []) as object[];
    return first.length === 1 &&
      equals(first[0], topicOf(rows[1]) as object);
  });
  // Wired to this board's collection but never added to it: nothing the
  // collection holds mentions it.
  const strangerTopic = Topic({
    title: "Wired but not on the board",
    board: keyedBoard.board,
  });
  const assert_unlisted_topic_has_no_backlinks = assert(() =>
    (strangerTopic.referencedBy ?? []).length === 0
  );

  // --- Backlinks in filing order ---

  // Two topics mention a third, and the one filed first carries the later
  // creation time, written into its input the way a recreate writes an
  // exported topic's. The backlinks are in number order all the same, which
  // is filing order.
  const orderBoard = Topics({});
  const action_order_board_files_three = action(() => {
    orderBoard.addTopic.send({ title: "Order target", agentName: "Sol" });
    orderBoard.addTopic.send({ title: "Filed first", agentName: "Sol" });
    orderBoard.addTopic.send({ title: "Filed second", agentName: "Sol" });
  });
  const assert_order_board_lists_three = assert(() =>
    (orderBoard.topics ?? []).length === 3 &&
    orderBoard.topics?.[2]?.shortName === "3"
  );
  const action_order_creation_times = action(() => {
    const rows = orderBoard.topics ?? [];
    const createdAt = (row: number) =>
      topicOf(rows[row])?.getArgumentCell<{ createdAt: number }>()
        ?.key("createdAt");
    createdAt(1)?.set(200);
    createdAt(2)?.set(100);
  });
  const action_order_mentions = action(() => {
    const rows = orderBoard.topics ?? [];
    const target = topicOf(rows[0]);
    if (!target) return;
    topicOf(rows[2])?.key("mention").send({ topic: target });
    topicOf(rows[1])?.key("mention").send({ topic: target });
  });
  const assert_backlinks_follow_filing_order = assert(() => {
    const rows = orderBoard.topics ?? [];
    const backlinks = (topicOf(rows[0])?.key("referencedBy").get() ??
      []) as object[];
    return rows[1]?.createdAt === 200 &&
      rows[2]?.createdAt === 100 &&
      backlinks.length === 2 &&
      equals(backlinks[0], topicOf(rows[1]) as object) &&
      equals(backlinks[1], topicOf(rows[2]) as object);
  });

  // --- setTitle: the rename verb, direct interface only ---

  const action_rename_direct_topic = action(() => {
    directTopic.setTitle.send({
      title: "  Direct topic, renamed  ",
      agentName: " Sol ",
    });
  });
  // Trimmed title, structured attribution, and the rename moves the activity
  // clock — a renamed topic surfaces in the board's most-recent sort.
  const assert_renamed_with_attribution = assert(() =>
    directTopic.title === "Direct topic, renamed" &&
    directTopic.titleUpdatedBy?.kind === "agent" &&
    directTopic.titleUpdatedBy?.name === "Sol" &&
    (directTopic.titleUpdatedAt ?? 0) > 0 &&
    directTopic.lastActivityAt === directTopic.titleUpdatedAt
  );

  // What the HEADER RENDERS, not just what `editingTitle` holds. The two are
  // different claims: a conditional that tested the cell object rather than
  // its value would leave `editingTitle` correct and still render the edit
  // form permanently, and no assertion on the output value can see that.
  // The title input exists only in the edit branch, and the two link drafts
  // are the only other `cf-input`s on the page, so the count discriminates:
  // two while reading, three while renaming.
  // These assert what RENDERS and nothing else; `editingTitle`'s own value is
  // covered by the lifecycle assertions below.
  const assert_header_reads = assert(() =>
    findAllByTag(directTopic[UI], "cf-input").length === 2
  );
  const assert_header_edits = assert(() =>
    findAllByTag(directTopic[UI], "cf-input").length === 3
  );

  // The rename editor's session lifecycle: Edit seeds the draft from the
  // durable title, Cancel discards without touching it.
  const action_start_rename_editor = action(() => {
    directTopic.startEditTitle.send();
  });
  const assert_rename_editor_seeded = assert(() =>
    directTopic.editingTitle === true &&
    directTopic.titleDraft.get() === "Direct topic, renamed"
  );
  const action_cancel_rename_editor = action(() => {
    directTopic.titleDraft.set("abandoned rename");
    directTopic.cancelEditTitle.send();
  });
  const assert_rename_editor_closed = assert(() =>
    directTopic.editingTitle === false &&
    directTopic.title === "Direct topic, renamed"
  );

  // --- saveProfileTitle: the browser rename, deterministic Profile ---
  //
  // Bound to standalone cells like the other Profile handlers, so the
  // mutation is testable without a wish. The property under test: a browser
  // rename lands through the same core as the verb, so the title can never
  // change while titleUpdatedBy keeps describing an earlier rename.
  const renameTitle = new Writable<string | Default<"">>("Before rename");
  const renameTitleDraft = new Writable("");
  const renameEditingTitle = new Writable(false);
  const renameUpdatedBy = new Writable<
    TopicAuthor | Default<{ kind: "person"; name: "" }>
  >({ kind: "person", name: "" });
  const renameUpdatedAt = new Writable<number | Default<0>>(0);
  const profileSaveTitle = saveProfileTitle({
    upgrade: profileUpgrade,
    title: renameTitle,
    titleDraft: renameTitleDraft,
    editingTitle: renameEditingTitle,
    titleUpdatedBy: renameUpdatedBy,
    titleUpdatedAt: renameUpdatedAt,
    profileName: "Ada",
  });

  const action_browser_rename = action(() => {
    renameTitleDraft.set("  After rename  ");
    renameEditingTitle.set(true);
    profileSaveTitle.send();
  });
  const assert_browser_rename_attributed = assert(() =>
    renameTitle.get() === "After rename" &&
    renameUpdatedBy.get()?.kind === "person" &&
    renameUpdatedBy.get()?.name === "Ada" &&
    (renameUpdatedAt.get() ?? 0) > 0 &&
    renameEditingTitle.get() === false
  );

  // A blank draft is a non-event: nothing lands and the editor stays open.
  const action_browser_rename_blank = action(() => {
    renameTitleDraft.set("   ");
    renameEditingTitle.set(true);
    profileSaveTitle.send();
  });
  const assert_blank_rename_declined = assert(() =>
    renameTitle.get() === "After rename" &&
    renameEditingTitle.get() === true
  );

  return {
    // UI demand over the board: its card list renders through the real
    // reconciler while the suite runs. The cards bind navigation to the topic
    // each row refers to, which needs real reconcile cycles to settle, so the
    // passive [UI] export is backed by explicit `{ render: board[UI] }` steps
    // below. Those cover the card path in both coverage lanes and guard the
    // binding: a board that rendered blank without an error would leave those
    // lines uncovered and trip the coverage gate. A board row carries no
    // [UI]; the topic detail page is driven through its own render step.
    [UI]: board[UI],
    [TESTS]: [
      { assertion: assert_initial },
      { action: action_link_unsigned_mixed_version_sibling },
      { assertion: assert_explicit_undefined_author_projection },
      { action: action_submit_profile_topic },
      { assertion: assert_profile_topic_submitted },
      { assertion: assert_profile_topic_numbered },
      { action: action_submit_profile_comment },
      { assertion: assert_profile_comment_submitted },
      { assertion: assert_author_carries_face },
      { action: action_submit_text_comment },
      { assertion: assert_text_comment_carries_avatar },
      { action: action_submit_carried_comment },
      { assertion: assert_carried_comment_submitted },
      { assertion: assert_newer_composer_edit_kept },
      { action: action_save_profile_body },
      { assertion: assert_profile_body_saved },
      { assertion: assert_profile_references_published },
      { action: action_submit_profile_link },
      { assertion: assert_profile_link_submitted },
      // Render the Profile-authored rows after their mutations land, then the
      // edit state whose Save control is disabled until #profile resolves.
      { render: profileTopic[UI] },
      { action: action_start_profile_body_edit },
      { render: profileTopic[UI] },
      { action: action_add_first_topic },
      { assertion: assert_first_topic },
      { action: action_comment_signed },
      { assertion: assert_comment_landed },
      { action: action_set_body },
      { assertion: assert_body_set },
      { action: action_link_valid_unlabeled },
      { assertion: assert_link_added },
      { action: action_retraction_setup },
      { action: action_edit_comment },
      { assertion: assert_comment_edited },
      { render: retractionSubject[UI] },
      { assertion: assert_rendered_thread_carries_bodies },
      { action: action_remove_comment },
      { assertion: assert_comment_retracted },
      { assertion: assert_retraction_moved_activity_forward },
      { render: retractionSubject[UI] },
      { assertion: assert_retracted_comment_leaves_the_render },
      { action: action_remove_link_by_url },
      { assertion: assert_link_retracted },
      { action: action_add_second_topic },
      { assertion: assert_second_topic },
      { render: board[UI] },
      { assertion: assert_index_baseline },
      { assertion: assert_index_bounded },
      { assertion: assert_mention_index_baseline },
      { assertion: assert_mention_index_bounded },
      { assertion: assert_cell_link_markup },
      { render: board[UI] },
      { action: action_comment_first_again },
      { action: action_add_third_topic },
      { assertion: assert_third_topic },
      { render: board[UI] },
      { assertion: assert_index_tracks_the_board },
      { assertion: assert_mention_index_tracks_the_board },
      { action: action_submit_blank_comment_draft },
      { assertion: assert_blank_draft_rejected },
      { action: action_start_edit },
      { assertion: assert_editing },
      { action: action_cancel_edit },
      { assertion: assert_edit_cancelled },
      { action: action_submit_blank_link_draft },
      // Materialize the direct Topic's view.
      { render: directTopic[UI] },
      { assertion: assert_pure_helpers },
      { assertion: assert_mention_index_rows_pure },
      { action: action_seed_row_universe },
      { assertion: assert_row_universe_accepted },
      { assertion: assert_cold_row_orders_by_created_at },
      { assertion: assert_warm_row_orders_by_last_activity },
      { assertion: assert_cold_new_topic_outranks_an_older_warm_one },
      { action: action_mention_subject_gets_a_link },
      { assertion: assert_plain_link_is_no_mention },
      { action: action_mention_one },
      { assertion: assert_mention_recorded },
      { action: action_mention_same_again },
      { assertion: assert_repeat_mention_is_one },
      { action: action_mention_second },
      { assertion: assert_two_distinct_mentions },
      { action: action_unmention_first },
      { assertion: assert_only_the_retracted_one_left },
      { action: action_ui_mentions_two },
      { action: action_drop_one_from_ui },
      { assertion: assert_ui_dropped_only_that_one },
      { assertion: assert_boardless_topic_has_no_backlinks },
      { action: action_keyed_board_files_three },
      { assertion: assert_keyed_board_lists_three },
      { action: action_keyed_mentions },
      { assertion: assert_keyed_topic_lists_its_mentioners },
      { action: action_keyed_third_unmentions },
      { assertion: assert_keyed_unmention_drops_one_backlink },
      { render: strangerTopic[UI] },
      { assertion: assert_unlisted_topic_has_no_backlinks },
      { action: action_order_board_files_three },
      { assertion: assert_order_board_lists_three },
      { action: action_order_creation_times },
      { action: action_order_mentions },
      { assertion: assert_backlinks_follow_filing_order },
      { action: action_rename_direct_topic },
      { assertion: assert_renamed_with_attribution },
      { render: directTopic[UI] },
      { assertion: assert_header_reads },
      { action: action_start_rename_editor },
      { assertion: assert_rename_editor_seeded },
      { render: directTopic[UI] },
      { assertion: assert_header_edits },
      { action: action_cancel_rename_editor },
      { assertion: assert_rename_editor_closed },
      { render: directTopic[UI] },
      { assertion: assert_header_reads },
      { action: action_browser_rename },
      { assertion: assert_browser_rename_attributed },
      { action: action_browser_rename_blank },
      { assertion: assert_blank_rename_declined },
    ],
  };
});
