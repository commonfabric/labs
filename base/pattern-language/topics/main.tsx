// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A numbered discussion board with a living document and a flat thread. */

// deno-lint-ignore cf-package/no-self-import -- The compilers resolve the public authoring module by name.
import {
  pattern,
  type PatternState,
  searchText,
  UI,
} from "@commonfabric/pattern-language";

import {
  type Board,
  categorize,
  comment,
  connect,
  detach,
  discuss,
  edit,
  file,
  link,
  mention,
  order,
  readBody,
  readReply,
  resize,
  search,
  select,
  setDestination,
  setDraft,
  setLabel,
  setReply,
  setSignature,
  setTitle,
  setUrl,
  update,
  validLink,
} from "./board.ts";
import { when } from "./time.ts";

/** Keeps the board excerpt on one line even for a multiline document. */
function preview(body: string): string {
  const text = body.slice(0, 121).trim().replace("\n", " ");
  return text.length > 120 ? text.slice(0, 119) + "…" : text;
}

/** Counts live replies on cards and in the open thread. */
function replyCount(count: number): string {
  return count === 1 ? "1 comment" : String(count) + " comments";
}

/** Highlights the active sort and link category for this session. */
function activeStyle(active: boolean): string {
  return active
    ? "font-weight:700;text-decoration:underline"
    : "font-weight:400";
}

/** A board and one open topic share the same membership and activity data. */
export const Topics = pattern((state: PatternState<Board>, { viewer }) => {
  const {
    topics,
    bodyOffset,
    reading,
    part,
    selected,
    signature,
    needle,
    shown,
    oldest,
    reply,
    draft,
    editing,
    url,
    label,
    kind,
    destination,
  } = state;
  const cards = oldest
    ? topics.toSorted((a, b) => a.number - b.number).slice(0, shown)
    : topics.toSorted((a, b) => b.lastActivityAt - a.lastActivityAt).slice(
      0,
      shown,
    );
  const hits = searchText(topics, needle, {
    fields: (row) => [row.title, row.body],
    weights: [2, 1],
    prefix: true,
  }).slice(0, shown);
  const current = topics.filter((row) => row.number === selected).slice(0, 1);
  const comments = state.comments.filter((row) =>
    row.topic.number === selected && !row.retracted && row.removed === undefined
  ).slice(0, 4096);
  const links = state.links.filter((row) =>
    row.topic.number === selected && !row.retracted && row.removed === undefined
  ).slice(0, 4096);
  const incoming = state.mentions.filter((row) =>
    row.target.number === selected
  ).toSorted((a, b) => a.source.number - b.source.number).slice(0, 200);
  const outgoing = state.mentions.filter((row) =>
    row.source.number === selected
  ).slice(0, 4096);
  const matches = searchText(topics, destination, {
    fields: (row) => [row.title],
    weights: [1],
    prefix: true,
  }).slice(0, 10).filter((hit) => hit.row.number !== selected);
  const showBody = readBody(state);
  const showReply = readReply(state);
  const choose = select(state);
  const start = file(state);
  const save = update(state);
  const post = comment(state);
  const changeReply = discuss(state);
  const addLink = link(state);
  const removeLink = detach(state);
  const reference = mention(state);
  const compose = edit(state);
  const sort = order(state);
  const page = resize(state);
  const category = categorize(state);
  return {
    topicCount: state.topicCount,
    file: start,
    changeWindow: page,
    readReply: showReply,
    update: save,
    comment: post,
    discuss: changeReply,
    link: addLink,
    detach: removeLink,
    mention: reference,
    connect: connect(state),
    [UI]: (
      <section style="--paper:#fdfcf8;--ink:#26241f;font-family:'Iowan Old Style', Palatino, Georgia, serif;max-width:820px;margin:0 auto;background-color:var(--paper);color:var(--ink);font-size:16px;line-height:1.45;display:flex;flex-direction:column;height:calc(100dvh - 72px);box-shadow:0 2px 14px rgba(38,36,31,0.10);border-radius:12px">
        <header style="padding:16px;display:flex;align-items:center;justify-content:space-between;gap:12px;border-bottom:1px solid #e4dfd1">
          <div>
            {selected === 0 && <h2 style="margin:0;font-size:22px">Topics</h2>}
            {selected !== 0 && (
              <button
                style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
                type="button"
                onClick={() => choose({ number: 0 })}
              >
                ← Topics
              </button>
            )}
            <div style="font-size:13px;color:#6c6659">
              {state.topicCount} {state.topicCount === 1 ? "topic" : "topics"}
              {" "}
              · durable units of shared attention
            </div>
          </div>
          <div style="width:144px;flex-shrink:0">
            <small style="font-size:13px;color:#6c6659">
              Acting as · agent
            </small>
            <cf-input
              aria-label="Agent name"
              value={signature}
              oncf-input={setSignature(state)}
            />
          </div>
        </header>
        {signature.trim() === "" && (
          <div role="alert" style="font-size:14px;color:#a4531f">
            Enter an agent name to sign your changes.
          </div>
        )}
        {selected === 0 && (
          <nav style="display:flex;align-items:center;flex-wrap:wrap;gap:8px;padding:16px">
            <div style="flex-grow:1;min-width:0">
              <cf-input
                aria-label="Search"
                placeholder="Search titles and bodies"
                value={needle}
                oncf-input={search(state)}
              />
            </div>
            <button
              type="button"
              aria-pressed={!oldest}
              style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
              onClick={() => sort({ oldest: false })}
            >
              <span style={activeStyle(!oldest)}>
                {oldest ? "" : "✓ "}Activity
              </span>
            </button>
            <button
              type="button"
              aria-pressed={oldest}
              style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
              onClick={() => sort({ oldest: true })}
            >
              <span style={activeStyle(oldest)}>
                {oldest ? "✓ " : ""}First filed
              </span>
            </button>
          </nav>
        )}
        <div style="overflow:auto;padding:0 16px 16px;flex-grow:1;min-height:0">
          {selected === 0 && state.topicCount === 0 && (
            <p style="font-size:13px;color:#6c6659">
              No topics yet. Start the first one below.
            </p>
          )}
          {selected === 0 && needle.trim() !== "" && (
            <p style="font-size:13px;color:#6c6659">
              Matches by relevance · title and body
            </p>
          )}
          {selected === 0 && needle.trim() === "" && (
            <>
              {cards.map((topic) => (
                <article style="display:flex;align-items:center;gap:12px;padding:14px;margin-bottom:8px;background-color:#f6f3ea;border:1px solid #e4dfd1;box-shadow:0 1px 2px rgba(38,36,31,0.06);border-radius:8px">
                  <span style="color:#fdfcf8;background-color:#31572c;font-size:13px;font-weight:600;border-radius:12px;padding:2px 9px">
                    {topic.number}
                  </span>
                  <div style="flex-grow:1;min-width:0;overflow-wrap:anywhere">
                    <strong style="font-size:18px;font-weight:600">
                      {topic.title}
                    </strong>
                    <div style="color:#6c6659;white-space:nowrap;overflow:hidden;text-overflow:ellipsis">
                      {preview(topic.body)}
                    </div>
                    <div style="font-size:13px;color:#6c6659">
                      {replyCount(topic.commentCount)} · by {topic.filed.agent}
                      {" "}
                      (agent) · <time>{when(topic.lastActivityAt)}</time>
                    </div>
                  </div>
                  <button
                    type="button"
                    style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
                    onClick={() => choose({ number: topic.number })}
                  >
                    Open
                  </button>
                </article>
              ))}
            </>
          )}
          {selected === 0 && needle.trim() !== "" && (
            <>
              {hits.map((hit) => (
                <article style="display:flex;align-items:center;gap:12px;padding:14px;margin-bottom:8px;background-color:#f6f3ea;border:1px solid #e4dfd1;box-shadow:0 1px 2px rgba(38,36,31,0.06);border-radius:8px">
                  <span style="color:#fdfcf8;background-color:#31572c;font-size:13px;font-weight:600;border-radius:12px;padding:2px 9px">
                    {hit.row.number}
                  </span>
                  <div style="flex-grow:1;min-width:0;overflow-wrap:anywhere">
                    <strong style="font-size:18px">{hit.row.title}</strong>
                    <div style="color:#6c6659;white-space:nowrap;overflow:hidden;text-overflow:ellipsis">
                      {preview(hit.row.body)}
                    </div>
                    <div style="font-size:13px;color:#6c6659">
                      {replyCount(hit.row.commentCount)} · by{" "}
                      {hit.row.filed.agent} (agent) ·{" "}
                      <time>{when(hit.row.lastActivityAt)}</time>
                    </div>
                  </div>
                  <button
                    type="button"
                    style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
                    onClick={() => choose({ number: hit.row.number })}
                  >
                    Open
                  </button>
                </article>
              ))}
            </>
          )}
          {selected === 0 && shown < state.topicCount && (
            <button
              type="button"
              style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
              onClick={() => page({ more: true })}
            >
              Show more…
            </button>
          )}
          {selected === 0 && shown > 50 && (
            <button
              type="button"
              style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
              onClick={() => page({ more: false })}
            >
              Show fewer
            </button>
          )}
          {selected !== 0 && (
            <>
              {current.map((topic) => (
                <article>
                  <div style="display:flex;align-items:center;gap:10px;margin-top:16px">
                    <span style="color:#fdfcf8;background-color:#31572c;font-size:13px;font-weight:600;border-radius:12px;padding:2px 9px">
                      {topic.number}
                    </span>
                    <h2 style="margin:0;flex-grow:1;min-width:0;overflow-wrap:anywhere;font-size:1.25rem;font-weight:600">
                      {topic.title}
                    </h2>
                    <button
                      type="button"
                      style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
                      onClick={() =>
                        compose({ field: "title", text: topic.title })}
                    >
                      Edit title
                    </button>
                  </div>
                  <p style="font-size:13px;color:#6c6659">
                    started by {topic.filed.agent} (agent){" "}
                    {topic.filed.by === viewer ? "· you" : ""} ·{" "}
                    <time>{when(topic.filed.at)}</time> ·{" "}
                    {replyCount(topic.commentCount)}
                  </p>
                  <section style="display:flex;flex-direction:column;gap:8px;padding:16px;margin-top:12px;background-color:#f6f3ea;border:1px solid #e4dfd1;box-shadow:0 1px 2px rgba(38,36,31,0.06);border-radius:8px">
                    <div style="display:flex;align-items:center;gap:8px;justify-content:space-between">
                      <strong>Body</strong>
                      {topic.body.length <= 32768 && (
                        <button
                          type="button"
                          style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
                          onClick={() =>
                            compose({
                              field: "body",
                              text: topic.body.slice(0, 32768),
                            })}
                        >
                          Edit body
                        </button>
                      )}
                    </div>
                    {topic.body === "" && (
                      <div style="font-size:13px;color:#6c6659">
                        No body yet. The body is this topic’s living document —
                        durable conclusions get folded up here while the thread
                        below holds the deliberation.
                      </div>
                    )}
                    <div style="overflow:auto">
                      {topic.body.length > 32768
                        ? (
                          <div>
                            <small>Long document · read only</small>
                            <div style="white-space:pre-wrap;overflow-wrap:anywhere">
                              {topic.body.slice(bodyOffset, bodyOffset + 32768)}
                            </div>
                            {bodyOffset > 0 && (
                              <button
                                type="button"
                                style="cursor:pointer"
                                onClick={() =>
                                  showBody({ offset: bodyOffset - 32768 })}
                              >
                                Previous section
                              </button>
                            )}
                            {bodyOffset + 32768 < topic.body.length && (
                              <button
                                type="button"
                                style="cursor:pointer"
                                onClick={() =>
                                  showBody({ offset: bodyOffset + 32768 })}
                              >
                                Next section
                              </button>
                            )}
                          </div>
                        )
                        : topic.body.includes("![")
                        ? (
                          <div style="white-space:pre-wrap;overflow-wrap:anywhere">
                            {topic.body.slice(0, 32768)}
                          </div>
                        )
                        : <cf-markdown content={topic.body} />}
                    </div>
                    {topic.revised !== undefined && (
                      <small style="font-size:13px;color:#6c6659">
                        Last updated by {topic.revised.agent} ·{" "}
                        <time>{when(topic.revised.at)}</time>
                      </small>
                    )}
                  </section>
                </article>
              ))}
            </>
          )}
          {selected !== 0 && editing !== "" && (
            <div>
              {editing === "title" && (
                <cf-input
                  aria-label="Edit title"
                  value={draft}
                  oncf-input={setDraft(state)}
                />
              )}
              {editing === "body" && (
                <cf-textarea
                  rows={3}
                  aria-label="Body"
                  value={draft}
                  oncf-input={setDraft(state)}
                />
              )}
              {editing === "title" && draft.trim() === "" && (
                <small style="color:#a4531f">A topic needs a title.</small>
              )}
              <div style="display:flex;gap:8px">
                {current.map((topic) => (
                  <button
                    type="button"
                    style="cursor:pointer;border:0;font-family:inherit;background-color:#31572c;color:#fdfcf8;padding:9px 14px;border-radius:8px"
                    onClick={() =>
                      save({
                        topic,
                        title: editing === "title",
                        text: draft,
                        signature,
                      })}
                  >
                    Save
                  </button>
                ))}
                <button
                  type="button"
                  style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
                  onClick={() => compose({ field: "", text: "" })}
                >
                  Close editor
                </button>
              </div>
            </div>
          )}

          {selected !== 0 && (
            <section style="display:flex;flex-direction:column;gap:8px;padding:16px;margin-top:12px;background-color:#f6f3ea;border:1px solid #e4dfd1;box-shadow:0 1px 2px rgba(38,36,31,0.06);border-radius:8px">
              <strong>Links · {kind}</strong>

              {links.map((item) => (
                <div style="display:flex;align-items:center;gap:8px">
                  <small style="color:#31572c;background-color:#e4dfd1;border-radius:6px;padding:2px 7px">
                    {item.kind}
                  </small>
                  <div style="flex-grow:1;min-width:0;overflow-wrap:anywhere">
                    <a
                      href={item.url}
                      style="color:#31572c;font-weight:600;cursor:pointer"
                    >
                      {item.label === "" ? item.url : item.label}
                    </a>{" "}
                    <small style="font-size:13px;color:#6c6659">
                      {item.added.agent}
                    </small>
                  </div>
                  <button
                    type="button"
                    style="cursor:pointer;border:0;font-family:inherit;background-color:transparent;color:#a4531f"
                    onClick={() =>
                      removeLink({
                        topic: item.topic,
                        signature,
                        resource: item,
                      })}
                  >
                    Remove link
                  </button>
                </div>
              ))}
              <div style="display:flex;align-items:center;flex-wrap:wrap;gap:8px">
                <button
                  aria-pressed={kind === "web"}
                  style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
                  type="button"
                  onClick={() => category({ kind: "web" })}
                >
                  <span style={activeStyle(kind === "web")}>
                    Web
                  </span>
                </button>
                <button
                  aria-pressed={kind === "pr"}
                  style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
                  type="button"
                  onClick={() => category({ kind: "pr" })}
                >
                  <span style={activeStyle(kind === "pr")}>
                    PR
                  </span>
                </button>
                <button
                  aria-pressed={kind === "topic"}
                  style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
                  type="button"
                  onClick={() => category({ kind: "topic" })}
                >
                  <span style={activeStyle(kind === "topic")}>
                    Topic
                  </span>
                </button>
                <button
                  aria-pressed={kind === "session"}
                  style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
                  type="button"
                  onClick={() => category({ kind: "session" })}
                >
                  <span style={activeStyle(kind === "session")}>
                    Agent session
                  </span>
                </button>
              </div>
              <cf-input
                aria-label="URL"
                placeholder="https://…"
                value={url}
                oncf-input={setUrl(state)}
              />
              {url !== "" && !validLink(url) &&
                (
                  <small style="font-size:14px;color:#a4531f">
                    Enter an HTTP or HTTPS URL.
                  </small>
                )}
              <div style="display:flex;align-items:center;gap:8px">
                <div style="flex-grow:1;min-width:0">
                  <cf-input
                    aria-label="Label"
                    placeholder="Label (optional)"
                    value={label}
                    oncf-input={setLabel(state)}
                  />
                </div>
                {validLink(url) && (
                  <>
                    {current.map((topic) => (
                      <button
                        style="cursor:pointer;border:0;font-family:inherit;background-color:#31572c;color:#fdfcf8;padding:9px 14px;border-radius:8px"
                        type="button"
                        title={label}
                        onClick={() =>
                          addLink({
                            rows: [{
                              author: signature,
                              caption: label,
                              kind,
                              removed: false,
                              topic,
                              url,
                            }],
                          })}
                      >
                        Add link
                      </button>
                    ))}
                  </>
                )}
              </div>
            </section>
          )}
          {selected !== 0 && (
            <section style="display:flex;flex-direction:column;gap:8px;padding:16px;margin-top:12px;background-color:#f6f3ea;border:1px solid #e4dfd1;box-shadow:0 1px 2px rgba(38,36,31,0.06);border-radius:8px">
              <strong>Thread</strong>

              {comments.map((item) => (
                <div style="border-left:2px solid #e4dfd1;padding-left:12px;margin-top:8px">
                  <div style="display:flex;align-items:center;gap:8px;justify-content:space-between">
                    <div>
                      <strong>{item.posted.agent}</strong>{" "}
                      <small style="font-size:13px;color:#6c6659">
                        (agent) · <time>{when(item.posted.at)}</time>{" "}
                        {item.edited !== undefined ? "· edited" : ""}
                      </small>
                    </div>
                    <button
                      type="button"
                      style="cursor:pointer;border:0;font-family:inherit;background-color:transparent;color:#a4531f"
                      onClick={() =>
                        changeReply({
                          topic: item.topic,
                          signature,
                          action: { kind: "remove", reply: item },
                        })}
                    >
                      Remove comment
                    </button>
                  </div>
                  <div style="overflow:auto">
                    {item.text.includes("![")
                      ? (
                        <div style="white-space:pre-wrap;overflow-wrap:anywhere">
                          {item.text}
                        </div>
                      )
                      : <cf-markdown content={item.text} />}
                    {item.continuation.length > 0 && (reading === item.serial
                      ? (
                        <div>
                          <div style="white-space:pre-wrap;overflow-wrap:anywhere">
                            {item.continuation.slice(part, part + 1).join("")}
                          </div>
                          {part > 0 && (
                            <button
                              type="button"
                              style="cursor:pointer"
                              onClick={() =>
                                showReply({
                                  reply: item.serial,
                                  part: part - 1,
                                })}
                            >
                              Previous part
                            </button>
                          )}
                          {part + 1 < item.continuation.length && (
                            <button
                              type="button"
                              style="cursor:pointer"
                              onClick={() =>
                                showReply({
                                  reply: item.serial,
                                  part: part + 1,
                                })}
                            >
                              Next part
                            </button>
                          )}
                        </div>
                      )
                      : (
                        <button
                          type="button"
                          style="cursor:pointer"
                          onClick={() =>
                            showReply({ reply: item.serial, part: 0 })}
                        >
                          Continue reading
                        </button>
                      ))}
                  </div>
                </div>
              ))}
              {reply !== "" && reply.trim() === "" && (
                <small style="color:#a4531f">A comment needs text.</small>
              )}
              <cf-textarea
                rows={3}
                aria-label="Comment"
                placeholder="Add to the thread…"
                value={reply}
                oncf-input={setReply(state)}
              />
              <div style="display:flex;align-items:center;gap:8px">
                {reply.trim() !== "" && signature.trim() !== "" && (
                  <>
                    {current.map((topic) => (
                      <button
                        type="button"
                        style="cursor:pointer;border:0;font-family:inherit;background-color:#31572c;color:#fdfcf8;padding:9px 14px;border-radius:8px"
                        onClick={() =>
                          post({
                            rows: [{
                              author: signature,
                              continuation: [],
                              removed: false,
                              text: reply,
                              topic,
                            }],
                          })}
                      >
                        Send
                      </button>
                    ))}
                  </>
                )}
                <button
                  type="button"
                  style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
                  onClick={() => choose({ number: selected })}
                >
                  Clear drafts
                </button>
              </div>
            </section>
          )}
          {selected !== 0 && (
            <section style="display:flex;flex-direction:column;gap:8px;padding:16px;margin-top:12px;background-color:#f6f3ea;border:1px solid #e4dfd1;box-shadow:0 1px 2px rgba(38,36,31,0.06);border-radius:8px">
              <strong>Referenced by</strong>
              {incoming.map((edge) => (
                <button
                  style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
                  type="button"
                  onClick={() => choose({ number: edge.source.number })}
                >
                  #{edge.source.number} {edge.source.title}
                </button>
              ))}
              <strong>References</strong>
              {outgoing.map((edge) => (
                <div style="display:flex;align-items:center;gap:8px;justify-content:space-between">
                  <button
                    type="button"
                    style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
                    onClick={() => choose({ number: edge.target.number })}
                  >
                    #{edge.target.number} {edge.target.title}
                  </button>
                  <button
                    type="button"
                    style="cursor:pointer;border:0;font-family:inherit;background-color:transparent;color:#a4531f"
                    onClick={() =>
                      reference({
                        source: edge.source.number,
                        number: edge.target.number,
                        include: false,
                      })}
                  >
                    Remove reference
                  </button>
                </div>
              ))}
              <cf-input
                aria-label="Find topic"
                placeholder="Find a topic to reference"
                value={destination}
                oncf-input={setDestination(state)}
              />
              {destination !== "" && (
                <>
                  {matches.map((hit) => (
                    <button
                      style="cursor:pointer;border:0;font-family:inherit;background-color:#e4dfd1;color:#31572c;padding:8px;border-radius:8px"
                      type="button"
                      onClick={() =>
                        reference({
                          source: selected,
                          number: hit.row.number,
                          include: true,
                        })}
                    >
                      Mention #{hit.row.number} {hit.row.title}
                    </button>
                  ))}
                </>
              )}
            </section>
          )}
        </div>
        {selected === 0 && (
          <footer style="padding:16px;border-top:1px solid #e4dfd1">
            <small>New topic</small>
            <div style="display:flex;align-items:center;gap:8px">
              <div style="flex-grow:1;min-width:0">
                <cf-input
                  aria-label="Title"
                  placeholder="What deserves shared attention?"
                  value={state.title}
                  oncf-input={setTitle(state)}
                />
              </div>
              <button
                type="button"
                style="cursor:pointer;border:0;font-family:inherit;background-color:#31572c;color:#fdfcf8;padding:9px 14px;border-radius:8px"
                onClick={() =>
                  start({
                    rows: [{
                      author: signature,
                      body: "",
                      continuation: [],
                      title: state.title,
                    }],
                  })}
              >
                Start
              </button>
            </div>
            {state.title !== "" && state.title.trim() === "" && (
              <small style="font-size:14px;color:#a4531f">
                A topic needs a title.
              </small>
            )}
          </footer>
        )}
      </section>
    ),
  };
});
