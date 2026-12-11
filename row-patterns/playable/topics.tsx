import {
  handler,
  pattern,
  type PerSpace,
  type Statement,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compareText,
  compositeKey,
  type Integer,
  type LocalRelation,
  publicActivityWindow,
  publicItemArchive,
  publicItemChildWindow,
  publicItemEditedWindow,
  publicItemProseReferences,
  publicItemRoute,
  publicRecordLookup,
  publicReferenceLookup,
  publicSearchHits,
  publicSearchLookup,
  publicSearchState,
  publicWindowRows,
  publicWindowState,
  requestId,
  require,
  rowKey,
  seedRows,
  selectedItemLocalRows,
  selectedItemPreviewRows,
  selectedItemReferences,
  selectedItemReferenceState,
  selectedItemRows,
  selectedItemState,
  selectedItemValue,
  submit,
  template,
  viewerCanWrite,
  webLinkInput,
} from "@commonfabric/pattern-language/prototype";

interface NumberSlot {
  number: Integer;
}

interface Topic extends Statement {
  number: Integer;
  title: string;
  body: string;
}

interface ActivityClock {
  createdAt: Integer;
  lastActivityAt: Integer;
  commentCount: Integer;
  commentRevision: Integer;
}

interface Reference extends Statement {
  sourceId: string;
  targetId: string;
}

interface Comment extends Statement {
  topicId: string;
  body: string;
  postedAt: Integer;
}

interface CommentChange extends Statement {
  commentId: string;
  topicId: string;
  body: string;
  changedAt: Integer;
  editedAt: Integer;
  retracted: boolean;
}

interface CommentAddress {
  topicId: string;
  commentId: string;
}

interface EditComment extends CommentAddress {
  body: string;
}

interface AddComment {
  topicId: string;
  body: string;
}

interface WebLink extends Statement {
  topicId: string;
  kind: string;
  url: string;
  label: string;
  addedAt: Integer;
  removedAt: Integer;
}

interface AddLink {
  topicId: string;
  kind: string;
  url: string;
  label: string;
}

interface RetractLink {
  topicId: string;
  linkId: string;
}

interface Board {
  numbers: PerSpace<LocalRelation<NumberSlot, "writer">>;
  topics: PerSpace<LocalRelation<Topic, "issuer">>;
  activityClocks: PerSpace<LocalRelation<ActivityClock, "writer">>;
  references: PerSpace<LocalRelation<Reference, "issuer">>;
  topicLinks: PerSpace<LocalRelation<WebLink, "issuer">>;
  comments: PerSpace<LocalRelation<Comment, "issuer">>;
  commentChanges: PerSpace<LocalRelation<CommentChange, "issuer">>;
}

interface FileTopic {
  title: string;
  body: string;
}

interface AddReference {
  sourceId: string;
  targetId: string;
}

interface Visible {
  topics: { $key: string; number: Integer; title: string; body: string }[];
  references: { sourceId: string; targetId: string }[];
}

interface Verbs {
  file: Verb<FileTopic>;
  renameTopic: Verb<{ topicId: string; title: string }>;
  editTopicBody: Verb<{ topicId: string; body: string }>;
  addComment: Verb<AddComment>;
  editComment: Verb<EditComment>;
  retractComment: Verb<CommentAddress>;
  addReference: Verb<AddReference>;
  addLink: Verb<AddLink>;
  retractLink: Verb<RetractLink>;
}

type Output = Visible & Verbs & { [UI]: unknown };
export const initial = seedRows({ numbers: { last: { number: 0 } } });

const fileTopic = handler<
  FileTopic,
  Pick<Board, "numbers" | "topics" | "activityClocks">
>(
  (event, { numbers, topics, activityClocks }, { time }) => {
    const title = event.title.trim();
    require(title !== "");
    const number = numbers.field("last", "number")! + 1;
    topics.putKey(compositeKey(number), {
      number: number,
      title: title,
      body: event.body,
    });
    numbers.putKey("last", { number: number });
    activityClocks.putKey(compositeKey(number), {
      createdAt: time,
      lastActivityAt: time,
      commentCount: 0,
      commentRevision: 0,
    });
  },
);

const renameTopic = handler<
  { topicId: string; title: string },
  Pick<Board, "topics" | "activityClocks">
>(
  (event, { topics, activityClocks }, { issuer, time }) => {
    require(topics.field(event.topicId, "issuer") === issuer);
    const title = event.title.trim();
    require(title !== "");
    const changed = topics.field(event.topicId, "title") !== title;
    topics.putKey(event.topicId, {
      title: title,
      body: topics.field(event.topicId, "body")!,
      number: topics.field(event.topicId, "number")!,
    });
    const last = activityClocks.field(event.topicId, "lastActivityAt")!;
    activityClocks.putKey(event.topicId, {
      createdAt: activityClocks.field(event.topicId, "createdAt")!,
      lastActivityAt: last > time ? last : time,
      commentCount: activityClocks.field(event.topicId, "commentCount")!,
      commentRevision: activityClocks.field(event.topicId, "commentRevision")! +
        1,
    }, changed);
  },
);

const editTopicBody = handler<
  { topicId: string; body: string },
  Pick<Board, "topics" | "activityClocks">
>(
  (event, { topics, activityClocks }, { issuer, time }) => {
    require(topics.field(event.topicId, "issuer") === issuer);
    const changed = topics.field(event.topicId, "body") !== event.body;
    topics.putKey(event.topicId, {
      title: topics.field(event.topicId, "title")!,
      body: event.body,
      number: topics.field(event.topicId, "number")!,
    });
    const last = activityClocks.field(event.topicId, "lastActivityAt")!;
    activityClocks.putKey(event.topicId, {
      createdAt: activityClocks.field(event.topicId, "createdAt")!,
      lastActivityAt: last > time ? last : time,
      commentCount: activityClocks.field(event.topicId, "commentCount")!,
      commentRevision: activityClocks.field(event.topicId, "commentRevision")! +
        1,
    }, changed);
  },
);

const linkTopic = handler<AddReference, Pick<Board, "topics" | "references">>(
  (event, { topics, references }, { issuer }) => {
    require(topics.field(event.sourceId, "issuer") === issuer);
    require(topics.hasKey(event.targetId));
    require(event.sourceId !== event.targetId);
    const key = compositeKey(event.sourceId, event.targetId);
    references.putKey(key, {
      sourceId: event.sourceId,
      targetId: event.targetId,
    }, references.hasKey(key) === false);
  },
);

const addComment = handler<
  AddComment,
  Pick<Board, "topics" | "comments" | "activityClocks">
>(
  (event, { topics, comments, activityClocks }, { issuer, time }) => {
    const body = event.body.trim();
    require(body !== "");
    require(topics.hasKey(event.topicId));
    comments.putKey(compositeKey(issuer, requestId()), {
      topicId: event.topicId,
      body: body,
      postedAt: time,
    });
    const last = activityClocks.field(event.topicId, "lastActivityAt")!;
    activityClocks.putKey(event.topicId, {
      createdAt: activityClocks.field(event.topicId, "createdAt")!,
      lastActivityAt: last > time ? last : time,
      commentCount: activityClocks.field(event.topicId, "commentCount")! + 1,
      commentRevision: activityClocks.field(event.topicId, "commentRevision")! +
        1,
    });
  },
);

type CommentState = Pick<
  Board,
  "comments" | "commentChanges" | "activityClocks"
>;

const editComment = handler<EditComment, CommentState>(
  (event, { comments, commentChanges, activityClocks }, { issuer, time }) => {
    const body = event.body.trim();
    require(body !== "");
    require(comments.field(event.commentId, "topicId") === event.topicId);
    require(comments.field(event.commentId, "issuer") === issuer);
    const key = compositeKey(issuer, event.commentId);
    require(commentChanges.field(key, "retracted") !== true);
    commentChanges.putKey(key, {
      commentId: event.commentId,
      topicId: event.topicId,
      body: body,
      changedAt: time,
      editedAt: time,
      retracted: false,
    });
    const last = activityClocks.field(event.topicId, "lastActivityAt")!;
    activityClocks.putKey(event.topicId, {
      createdAt: activityClocks.field(event.topicId, "createdAt")!,
      lastActivityAt: last > time ? last : time,
      commentCount: activityClocks.field(event.topicId, "commentCount")!,
      commentRevision: activityClocks.field(event.topicId, "commentRevision")! +
        1,
    });
  },
);

const retractComment = handler<CommentAddress, CommentState>(
  (event, { comments, commentChanges, activityClocks }, { issuer, time }) => {
    require(comments.field(event.commentId, "topicId") === event.topicId);
    require(comments.field(event.commentId, "issuer") === issuer);
    const key = compositeKey(issuer, event.commentId);
    require(commentChanges.field(key, "retracted") !== true);
    const body = commentChanges.hasKey(key)
      ? commentChanges.field(key, "body")!
      : comments.field(event.commentId, "body")!;
    const editedAt = commentChanges.hasKey(key)
      ? commentChanges.field(key, "editedAt")!
      : 0;
    commentChanges.putKey(key, {
      commentId: event.commentId,
      topicId: event.topicId,
      body: body,
      changedAt: time,
      editedAt: editedAt,
      retracted: true,
    });
    const last = activityClocks.field(event.topicId, "lastActivityAt")!;
    activityClocks.putKey(event.topicId, {
      createdAt: activityClocks.field(event.topicId, "createdAt")!,
      lastActivityAt: last > time ? last : time,
      commentCount: activityClocks.field(event.topicId, "commentCount")! - 1,
      commentRevision: activityClocks.field(event.topicId, "commentRevision")! +
        1,
    });
  },
);

const addLink = handler<
  AddLink,
  Pick<Board, "topics" | "topicLinks" | "activityClocks">
>(
  (event, { topics, topicLinks, activityClocks }, { issuer, time }) => {
    require(topics.hasKey(event.topicId));
    const url = event.url.trim();
    require(url !== "");
    const label = event.label.trim();
    topicLinks.putKey(compositeKey(issuer, requestId()), {
      topicId: event.topicId,
      kind: event.kind === "" ? "web" : event.kind,
      url: url,
      label: label === "" ? url : label,
      addedAt: time,
      removedAt: 0,
    });
    const last = activityClocks.field(event.topicId, "lastActivityAt")!;
    activityClocks.putKey(event.topicId, {
      createdAt: activityClocks.field(event.topicId, "createdAt")!,
      lastActivityAt: last > time ? last : time,
      commentCount: activityClocks.field(event.topicId, "commentCount")!,
      commentRevision: activityClocks.field(event.topicId, "commentRevision")!,
    });
  },
);

const retractLink = handler<
  RetractLink,
  Pick<Board, "topicLinks" | "activityClocks">
>(
  (event, { topicLinks, activityClocks }, { issuer, time }) => {
    require(topicLinks.field(event.linkId, "topicId") === event.topicId);
    require(topicLinks.field(event.linkId, "issuer") === issuer);
    require(topicLinks.field(event.linkId, "removedAt") === 0);
    topicLinks.putKey(event.linkId, {
      topicId: event.topicId,
      kind: topicLinks.field(event.linkId, "kind")!,
      url: topicLinks.field(event.linkId, "url")!,
      label: topicLinks.field(event.linkId, "label")!,
      addedAt: topicLinks.field(event.linkId, "addedAt")!,
      removedAt: time,
    });
    const last = activityClocks.field(event.topicId, "lastActivityAt")!;
    activityClocks.putKey(event.topicId, {
      createdAt: activityClocks.field(event.topicId, "createdAt")!,
      lastActivityAt: last > time ? last : time,
      commentCount: activityClocks.field(event.topicId, "commentCount")!,
      commentRevision: activityClocks.field(event.topicId, "commentRevision")!,
    });
  },
);

export const boardActivity = publicActivityWindow(
  "topics",
  "number",
  "activity",
  "lastActivityAt",
  "activityClocks",
  ["createdAt", "commentCount", "commentRevision"],
);
export const selectedScreen = publicItemRoute("number");
export const capturedHistory = publicItemArchive(
  "archive",
  [
    "authorName",
    "createdAt",
    "lastActivityAt",
    "commentCount",
    "comments",
    "links",
    "mentions",
    "backlinks",
  ],
  "topics",
  ["authorName", "createdAt", "lastActivityAt", "commentCount"],
  "immutable",
);

export const linkAdmission = webLinkInput(
  "addLink",
  "url",
  "label",
  "kind",
  ["", "web", "pr", "topic", "session"],
);

export const selectedTopicLinks = publicItemChildWindow(
  "topicLinks",
  "topicId",
  "addedAt",
  "removedAt",
  "webLinks",
  "links",
  ["topicId", "issuer", "kind", "url", "label", "addedAt", "removedAt"],
  50,
);

export const selectedTopicDiscussion = publicItemEditedWindow({
  entries: {
    relation: "comments",
    parent: "topicId",
    order: "postedAt",
    text: "body",
  },
  changes: {
    relation: "commentChanges",
    target: "commentId",
    parent: "topicId",
    retired: "retracted",
    text: "body",
    edited: "editedAt",
  },
  output: "discussion",
  collection: "comments",
});

export const selectedTopicProse = publicItemProseReferences(
  "topics",
  "number",
  "title",
  "body",
);

export const selectedTopicRecord = publicRecordLookup("topics", [
  "number",
  "title",
  "body",
], { ownership: "issuer", activity: "discussion" });

export const searchTopics = publicSearchLookup(
  "topics",
  "number",
  "title",
  "body",
);

export const offWindowTopics = publicReferenceLookup(
  "topics",
  "references",
  "sourceId",
  "targetId",
  "referencedTopics",
  ["number", "title"],
);

export default pattern<Board, Output>((
  {
    numbers,
    topics,
    references,
    comments,
    commentChanges,
    topicLinks,
    activityClocks,
  },
) => ({
  topics: topics.toSorted((a, b) =>
    (b.number - a.number) || compareRowKeys(a, b)
  ).slice(0, 50)
    .map((row) => ({
      $key: rowKey(row),
      number: row.number,
      title: row.title,
      body: row.body,
    })),
  references: references.toSorted((a, b) =>
    compareText(a.sourceId, b.sourceId) ||
    compareText(a.targetId, b.targetId) ||
    compareRowKeys(a, b)
  ).map((row) => ({ sourceId: row.sourceId, targetId: row.targetId })),
  file: fileTopic({ numbers, topics, activityClocks }),
  renameTopic: renameTopic({ topics, activityClocks }),
  editTopicBody: editTopicBody({ topics, activityClocks }),
  addComment: addComment({ topics, comments, activityClocks }),
  editComment: editComment({ comments, commentChanges, activityClocks }),
  retractComment: retractComment({ comments, commentChanges, activityClocks }),
  addReference: linkTopic({ topics, references }),
  addLink: addLink({ topics, topicLinks, activityClocks }),
  retractLink: retractLink({ topicLinks, activityClocks }),
  [UI]: template(
    (_view: Visible, verbs: Verbs) => (
      <div className="topics topics-editorial">
        {selectedItemState("active")
          ? (
            <section
              className="topic-detail"
              data-item-detail=""
              aria-label="Topic detail"
            >
              <a className="topic-back" href="#" data-item-board="">
                Back to board
              </a>
              {selectedItemState("error") && (
                <p className="meta" role="status">
                  {selectedItemState("error") === "Unknown item"
                    ? "Unknown topic"
                    : selectedItemState("error") === "Item unavailable."
                    ? "Topic unavailable"
                    : selectedItemState("error")}
                </p>
              )}
              {selectedItemState("loading") &&
                !selectedItemValue("title", "text") && (
                <p className="meta" role="status">Loading topic…</p>
              )}
              {!(selectedItemValue("title", "text") === null) && (
                <article className="topic-detail-item">
                  <div className="topic-detail-header">
                    <span className="topic-badge">
                      {"#" + selectedItemValue("number", "integer")}
                    </span>
                    <h2
                      aria-label={"#" + selectedItemValue("number", "integer") +
                        " " + selectedItemValue("title", "text")}
                    >
                      {selectedItemValue("title", "text")}
                    </h2>
                  </div>
                  {viewerCanWrite() &&
                    selectedItemValue("canEdit", "boolean", "$item") && (
                    <details>
                      <summary>Rename</summary>
                      <form
                        className="form"
                        data-close-details-on-reset=""
                        onSubmit={submit(verbs.renameTopic, {
                          topicId: selectedItemState("key"),
                        })}
                      >
                        <label className="field">
                          Topic title<cf-input
                            name="title"
                            aria-label="Topic title"
                            data-draft-key={"topic-title-" +
                              selectedItemState("key")}
                            value={selectedItemValue("title", "text") ?? ""}
                            required
                          />
                        </label>
                        <div className="actions">
                          <button type="submit" className="primary">
                            Save title
                          </button>
                          <button type="reset">Cancel</button>
                        </div>
                      </form>
                    </details>
                  )}
                  {(selectedItemValue("authorName", "text", "archive") ??
                    selectedItemValue("authorship", "text", "$item") ??
                    selectedItemValue("createdAt", "dateTime", "archive") ??
                    selectedItemValue("createdAt", "dateTime", "discussion")) &&
                    (
                      <p className="topic-caption topic-byline">
                        {(selectedItemValue("authorName", "text", "archive") ??
                          selectedItemValue("authorship", "text", "$item")) && (
                          <span>
                            {"Started by " +
                              (selectedItemValue(
                                "authorName",
                                "text",
                                "archive",
                              ) ??
                                selectedItemValue(
                                  "authorship",
                                  "text",
                                  "$item",
                                ))}
                            {(selectedItemValue(
                                "createdAt",
                                "dateTime",
                                "archive",
                              ) ??
                                selectedItemValue(
                                  "createdAt",
                                  "dateTime",
                                  "discussion",
                                ))
                              ? " · "
                              : ""}
                          </span>
                        )}
                        {selectedItemValue(
                          "createdAt",
                          "dateTime",
                          "archive",
                        ) ??
                          selectedItemValue(
                            "createdAt",
                            "dateTime",
                            "discussion",
                          )}
                      </p>
                    )}
                  <section className="topic-section">
                    <h3>Body</h3>
                    {selectedItemValue("body", "text")
                      ? (
                        <p className="message-text">
                          {selectedItemValue("bodyParts", "present", "$item")
                            ? (
                              <span>
                                {selectedItemPreviewRows([{
                                  projection: "$item",
                                  collection: "bodyParts",
                                  key: "key",
                                  fields: {
                                    text: ["text", "text"],
                                    number: ["number", "integer"],
                                  },
                                }], 201).map((part) => (
                                  <span key={part.$key}>
                                    {part.number
                                      ? (
                                        <a
                                          href="#topics"
                                          data-item-key={part.number}
                                        >
                                          {part.text}
                                        </a>
                                      )
                                      : <span>{part.text}</span>}
                                  </span>
                                ))}
                              </span>
                            )
                            : <span>{selectedItemValue("body", "text")}</span>}
                        </p>
                      )
                      : <p className="empty">No body yet.</p>}
                    {viewerCanWrite() &&
                      selectedItemValue("canEdit", "boolean", "$item") && (
                      <details>
                        <summary>Edit body</summary>
                        <form
                          className="form"
                          data-close-details-on-reset=""
                          onSubmit={submit(verbs.editTopicBody, {
                            topicId: selectedItemState("key"),
                          })}
                        >
                          <label className="field">
                            Topic body<textarea
                              name="body"
                              aria-label="Topic body"
                              value={selectedItemValue("body", "text") ?? ""}
                            />
                            <span className="meta">
                              Link a topic with [label][#42].
                            </span>
                          </label>
                          <div className="actions">
                            <button type="submit" className="primary">
                              Save body
                            </button>
                            <button type="reset">Cancel</button>
                          </div>
                        </form>
                      </details>
                    )}
                  </section>
                  <section className="topic-section">
                    <h3>Links</h3>
                    {selectedItemValue("moreMentions", "boolean", "$item") && (
                      <p className="meta">
                        Showing the first 50 prose targets.
                      </p>
                    )}
                    <section aria-label="Archived links">
                      {selectedItemLocalRows(
                        [{
                          projection: "archive",
                          collection: "links",
                          key: "id",
                          fields: {
                            label: ["label", "text"],
                            kind: ["kind", "text"],
                            raw: ["url", "text"],
                            url: ["url", "httpUrl"],
                            author: ["addedByName", "text"],
                            time: ["addedAt", "dateTime"],
                          },
                        }],
                        50,
                        "",
                      ).map((link) => (
                        <div key={link.$key} className="topic-detail-link">
                          {link.kind && (
                            <span className="topic-badge topic-link-badge">
                              {link.kind}
                            </span>
                          )}
                          {link.url
                            ? (
                              <a
                                href={link.url}
                                data-external-link=""
                                target="_blank"
                                rel="noopener noreferrer"
                              >
                                {link.label ? link.label : link.raw}
                              </a>
                            )
                            : <span>{link.label ? link.label : link.raw}</span>}
                          {(link.author ? true : link.time) && (
                            <span className="topic-caption">
                              {link.author ?? ""}
                              {link.author && link.time ? " · " : ""}
                              {link.time}
                            </span>
                          )}
                        </div>
                      ))}
                    </section>
                    {selectedItemPreviewRows([{
                      projection: "webLinks",
                      collection: "links",
                      key: "id",
                      fields: {
                        linkId: ["id", "text"],
                        kind: ["kind", "text"],
                        label: ["label", "text"],
                        raw: ["url", "text"],
                        url: ["url", "httpUrl"],
                        time: ["addedAt", "dateTime"],
                        mine: ["issuer", "self"],
                        canRetract: ["issuer", "manage"],
                      },
                    }], 50).map((link) => (
                      <div key={link.$key} className="topic-detail-link">
                        {link.kind && (
                          <span className="topic-badge topic-link-badge">
                            {link.kind}
                          </span>
                        )}
                        {link.url
                          ? (
                            <a
                              href={link.url}
                              data-external-link=""
                              target="_blank"
                              rel="noopener noreferrer"
                            >
                              {link.label ? link.label : link.raw}
                            </a>
                          )
                          : <span>{link.label ? link.label : link.raw}</span>}
                        <span className="topic-caption">
                          {(link.mine ? "You" : "Local member") +
                            (link.time ? " · " + link.time : "")}
                        </span>
                        {link.canRetract && (
                          <button
                            type="button"
                            className="text-button"
                            aria-label={"Retract " +
                              (link.label ? link.label : link.raw)}
                            data-browser-activation=""
                            onClick={() =>
                              verbs.retractLink({
                                topicId: selectedItemState("key"),
                                linkId: link.linkId ?? "",
                              })}
                          >
                            Retract
                          </button>
                        )}
                      </div>
                    ))}
                    {selectedItemValue("more", "boolean", "webLinks") && (
                      <p className="meta">Showing the newest 50 added links.</p>
                    )}
                    {viewerCanWrite() &&
                      selectedItemValue("canAdd", "boolean", "webLinks") && (
                      <form
                        className="form topic-link-composer"
                        aria-label="Add a link"
                        onSubmit={submit(verbs.addLink, {
                          topicId: selectedItemState("key"),
                        })}
                      >
                        <label className="field">
                          Kind<select name="kind">
                            <option value="web">Web</option>
                            <option value="pr">PR</option>
                            <option value="topic">Topic</option>
                            <option value="session">Agent session</option>
                          </select>
                        </label>
                        <label className="field">
                          URL<input
                            name="url"
                            type="url"
                            maxLength={2048}
                            required
                          />
                        </label>
                        <label className="field">
                          Label (optional)<input
                            name="label"
                            maxLength={160}
                          />
                        </label>
                        <button type="submit">Add link</button>
                      </form>
                    )}
                    {selectedItemReferenceState("linked")
                      ? (
                        <div className="topic-references">
                          {selectedItemReferences("linked").map((reference) => (
                            <a
                              key={reference.$key}
                              className="text-button"
                              href="#"
                              data-item-key={reference.itemKey}
                            >
                              {"#" + reference.position + " " + reference.title}
                            </a>
                          ))}
                        </div>
                      )
                      : <p className="empty">No related topics yet.</p>}
                    {viewerCanWrite() &&
                      selectedItemReferenceState("choices") && (
                      <form
                        className="form"
                        onSubmit={submit(verbs.addReference, {
                          sourceId: selectedItemState("key"),
                        })}
                      >
                        <label className="field">
                          Related topic<select name="targetId">
                            {selectedItemReferences("choices").map((choice) => (
                              <option key={choice.$key} value={choice.$key}>
                                {"#" + choice.position + " " + choice.title}
                              </option>
                            ))}
                          </select>
                        </label>
                        <button type="submit" className="primary">
                          Add reference
                        </button>
                      </form>
                    )}
                  </section>
                  {(selectedItemValue("$projection", "present", "discussion")
                    ? true
                    : selectedItemValue("comments", "present", "archive")) && (
                    <section className="topic-section">
                      <h3>Thread</h3>
                      <div className="topic-comments">
                        {selectedItemRows(
                          [
                            {
                              projection: "archive",
                              collection: "comments",
                              key: "id",
                              fields: {
                                commentBody: ["body", "text"],
                                commentAuthor: ["authorName", "text"],
                                commentTime: ["createdAt", "dateTime"],
                              },
                            },
                            {
                              projection: "discussion",
                              collection: "comments",
                              key: "id",
                              fields: {
                                commentBody: ["body", "text"],
                                commentTime: ["createdAt", "dateTime"],
                                editedAt: ["editedAt", "dateTime"],
                                commentId: ["id", "text"],
                                mine: ["issuer", "self"],
                                canManage: ["issuer", "manage"],
                              },
                            },
                          ],
                          50,
                          "No comments yet.",
                        ).map((comment) => (
                          <article
                            key={comment.$key}
                            className="topic-comment"
                          >
                            <div className="topic-comment-meta">
                              {(comment.commentAuthor
                                ? true
                                : !(comment.mine === null)) && (
                                <span className="topic-comment-author">
                                  {comment.commentAuthor ??
                                    (comment.mine ? "You" : "Local member")}
                                </span>
                              )}
                              {comment.commentTime && (
                                <span className="topic-caption">
                                  {comment.commentTime}
                                </span>
                              )}
                            </div>
                            <p className="message-text">
                              {comment.commentBody}
                            </p>
                            {comment.editedAt && (
                              <span className="topic-caption">
                                {"Edited " + comment.editedAt}
                              </span>
                            )}
                            {comment.canManage && (
                              <details>
                                <summary>Manage comment</summary>
                                <form
                                  className="form"
                                  onSubmit={submit(verbs.editComment, {
                                    topicId: selectedItemState("key"),
                                    commentId: comment.commentId ?? "",
                                  })}
                                >
                                  <label className="field">
                                    Edit comment<textarea
                                      aria-label="Edit comment"
                                      name="body"
                                      value={comment.commentBody ?? ""}
                                      required
                                    />
                                  </label>
                                  <button type="submit">
                                    Save comment
                                  </button>
                                </form>
                                <button
                                  type="button"
                                  data-browser-activation=""
                                  onClick={() =>
                                    verbs.retractComment({
                                      topicId: selectedItemState("key"),
                                      commentId: comment.commentId ?? "",
                                    })}
                                >
                                  Retract comment
                                </button>
                              </details>
                            )}
                          </article>
                        ))}
                      </div>
                      {viewerCanWrite() &&
                        selectedItemValue(
                          "$projection",
                          "present",
                          "discussion",
                        ) && (
                        <form
                          className="form"
                          onSubmit={submit(verbs.addComment, {
                            topicId: selectedItemState("key"),
                          })}
                        >
                          <label className="field">
                            Comment<textarea name="body" required />
                          </label>
                          <button type="submit" className="primary">
                            Post comment
                          </button>
                        </form>
                      )}
                    </section>
                  )}
                  {selectedItemValue("backlinks", "present", "$item") && (
                    <section className="topic-section">
                      <h3>Referenced by</h3>
                      {selectedItemValue("moreBacklinks", "boolean", "$item") &&
                        <p className="meta">Showing the first 50 backlinks.</p>}
                      <div className="topic-references">
                        {selectedItemPreviewRows([{
                          projection: "$item",
                          collection: "backlinks",
                          key: "key",
                          fields: {
                            title: ["title", "text"],
                            number: ["number", "integer"],
                          },
                        }], 50).map((backlink) => (
                          <a
                            key={backlink.$key}
                            className="text-button"
                            href="#topics"
                            data-item-key={backlink.number}
                          >
                            {"#" + backlink.number + " " + backlink.title}
                          </a>
                        ))}
                      </div>
                    </section>
                  )}
                </article>
              )}
            </section>
          )
          : (
            <section
              className="topic-board"
              data-item-list=""
              aria-label="Topic board"
            >
              <div className="topic-board-header">
                <h2>Board</h2>
                <form className="form" data-public-search="form">
                  <label className="field">
                    Search topics<input
                      name="query"
                      value={publicSearchState("query")}
                      maxLength={500}
                      required
                    />
                  </label>
                  <button type="submit">Search</button>
                </form>
                <p className="meta" role="status" data-public-search="status" />
                {publicSearchState("active") && (
                  <button
                    type="button"
                    className="text-button"
                    data-public-search="clear"
                  >
                    Clear search
                  </button>
                )}
              </div>
              {publicSearchState("hasMatches") && (
                <div className="topic-cards">
                  {publicSearchHits({
                    archiveAuthor: ["archive", "authorName", "text"],
                    archiveComments: ["archive", "commentCount", "count"],
                    archiveDate: ["archive", "lastActivityAt", "dateTime"],
                    liveComments: ["activity", "commentCount", "count"],
                    liveDate: ["activity", "lastActivityAt", "dateTime"],
                  }).map((hit) => (
                    <article key={hit.$key} className="topic-card">
                      <span className="topic-badge">
                        {"#" + hit.position}
                      </span>
                      <div className="topic-card-copy">
                        <h3>{hit.title}</h3>
                        {hit.excerpt && (
                          <p className="topic-snippet">{hit.excerpt}</p>
                        )}
                        <p className="topic-caption">
                          {hit.archiveComments === null &&
                              hit.liveComments === null
                            ? ""
                            : ((hit.archiveComments ?? 0) +
                              (hit.liveComments ?? 0)) +
                              (((hit.archiveComments ?? 0) +
                                  (hit.liveComments ?? 0)) === 1
                                ? " comment"
                                : " comments")}
                          {hit.archiveAuthor && (
                            <span>
                              {hit.archiveComments === null &&
                                  hit.liveComments === null
                                ? ""
                                : " · "}
                              {"by " + hit.archiveAuthor}
                            </span>
                          )}
                          {(hit.liveDate ?? hit.archiveDate) && (
                            <span>
                              {hit.archiveComments === null &&
                                  hit.liveComments === null &&
                                  !hit.archiveAuthor
                                ? ""
                                : " · "}
                              {hit.liveDate ?? hit.archiveDate}
                            </span>
                          )}
                        </p>
                      </div>
                      <a
                        href="#"
                        data-item-key={hit.itemKey}
                        className="topic-link"
                        aria-label={"#" + hit.position + " " + hit.title}
                      >
                        Open
                      </a>
                    </article>
                  ))}
                </div>
              )}
              {!publicSearchState("active") && publicWindowState("hasRows") && (
                <div className="topic-cards">
                  {publicWindowRows({
                    archiveAuthor: ["archive", "authorName", "text"],
                    archiveComments: ["archive", "commentCount", "count"],
                    archiveDate: ["archive", "lastActivityAt", "dateTime"],
                    liveComments: ["activity", "commentCount", "count"],
                    liveDate: ["activity", "lastActivityAt", "dateTime"],
                  }).map((hit) => (
                    <article key={hit.$key} className="topic-card">
                      <span className="topic-badge">
                        {"#" + hit.position}
                      </span>
                      <div className="topic-card-copy">
                        <h3>{hit.title}</h3>
                        {hit.excerpt && (
                          <p className="topic-snippet">{hit.excerpt}</p>
                        )}
                        <p className="topic-caption">
                          {hit.archiveComments === null &&
                              hit.liveComments === null
                            ? ""
                            : ((hit.archiveComments ?? 0) +
                              (hit.liveComments ?? 0)) +
                              (((hit.archiveComments ?? 0) +
                                  (hit.liveComments ?? 0)) === 1
                                ? " comment"
                                : " comments")}
                          {hit.archiveAuthor && (
                            <span>
                              {hit.archiveComments === null &&
                                  hit.liveComments === null
                                ? ""
                                : " · "}
                              {"by " + hit.archiveAuthor}
                            </span>
                          )}
                          {(hit.liveDate ?? hit.archiveDate) && (
                            <span>
                              {hit.archiveComments === null &&
                                  hit.liveComments === null &&
                                  !hit.archiveAuthor
                                ? ""
                                : " · "}
                              {hit.liveDate ?? hit.archiveDate}
                            </span>
                          )}
                        </p>
                      </div>
                      <a
                        href="#"
                        data-item-key={hit.itemKey}
                        className="topic-link"
                        aria-label={"#" + hit.position + " " + hit.title}
                      >
                        Open
                      </a>
                    </article>
                  ))}
                </div>
              )}
              {publicSearchState("ready") && !publicSearchState("hasMatches") &&
                <p className="empty">No matching topics.</p>}
              {!publicSearchState("active") && !publicWindowState("hasRows") &&
                <p className="empty">No topics have been filed.</p>}
              {!publicSearchState("active") &&
                (publicWindowState("more")
                  ? true
                  : publicWindowState("fewer")) &&
                (
                  <div className="actions">
                    {publicWindowState("more") && (
                      <button
                        type="button"
                        data-activity-page="more"
                      >
                        Show more…
                      </button>
                    )}
                    {publicWindowState("fewer") && (
                      <button
                        type="button"
                        data-activity-page="fewer"
                      >
                        Show fewer
                      </button>
                    )}
                  </div>
                )}
              <section className="topic-filing" data-writer-only="">
                <h3>File a topic</h3>
                <form
                  className="form"
                  data-clear-public-search=""
                  onSubmit={submit(verbs.file)}
                >
                  <label className="field">
                    Title<input
                      name="title"
                      data-draft-key="topics-file"
                      maxLength={120}
                      required
                    />
                  </label>
                  <label className="field">
                    Description<textarea
                      name="body"
                      data-draft-key="topics-file"
                      maxLength={4000}
                    />
                    <span className="meta">
                      Link a topic with [label][#42].
                    </span>
                  </label>
                  <button type="submit" className="primary">File topic</button>
                </form>
              </section>
            </section>
          )}
      </div>
    ),
  ),
}));
