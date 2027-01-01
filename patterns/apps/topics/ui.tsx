// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A numbered discussion board with shared activity and session-local drafts. */

import {
  pattern,
  type PatternState,
  searchText,
  UI,
} from "@commonfabric/pattern-language";
import {
  type Board,
  changeWindow,
  citeTopic,
  comment,
  file,
  forgetMode,
  link,
  mention,
  openLinked,
  retractComment,
  retractLink,
  revise,
  selectTopic,
  setBody,
  setDraft,
  setMode,
  setName,
  setQuery,
  setTitle,
  setUrl,
  type TopicRow,
  unmention,
} from "./board.ts";

function listing(row: TopicRow) {
  return {
    address: row,
    activity: row.lastActivityAt,
    author: row.filed.by.name,
    count: row.commentCount,
    filed: row.filed.at,
    number: row.number,
    title: row.title,
  };
}

/** Renders the activity window and the selected discussion side by side. */
export const Topics = pattern((state: PatternState<Board>) => {
  const {
    topics,
    shown,
    selectedNumber,
    query,
    list,
    listQuery,
    authorName,
    commentDraft,
  } = state;
  // Keep computed lists inside the UI. A shared computation before the
  // return makes the compiler emit singleton arrays instead of keyed views.
  const cite = citeTopic(state);
  const undo = unmention(state);
  const addLink = link(state);
  const update = revise(state);
  const dropComment = retractComment(state);
  const dropLink = retractLink(state);
  const choose = selectTopic(state);
  const switchMode = setMode(state);
  const resize = changeWindow(state);
  const submit = file(state);
  const post = comment(state);
  return {
    topics: state.topics.map((row) => ({
      author: row.filed.by.name,
      body: row.continuation.length === 0
        ? row.body
        : row.body.slice(0, row.body.length - row.continuation.join("").length),
      continuation: row.continuation,
      issuer: row.filed.by.principal,
      number: row.number,
      title: row.title,
    })),
    comments: state.comments.filter((row) => row.retracted === undefined).map((
      row,
    ) => ({
      author: row.posted.by.name,
      continuation: row.continuation,
      issuer: row.posted.by.principal,
      text: row.continuation.length === 0
        ? row.text
        : row.text.slice(0, row.text.length - row.continuation.join("").length),
      topic: row.topic,
    })),
    revision: state.revision ?? 0,
    // A sorted projection needs an explicit prefix to compile as keyed rows.
    // Keep the whole order addressable for cursors. Each request asks for 50.
    activity: state.topics.map((row) => listing(row)).toSorted((a, b) =>
      b.activity - a.activity || b.number - a.number
    ).slice(0, state.filedCount),
    lookup: (start: number) => ({
      rows: state.topics.slice(start, start + 512).map((row) => ({
        address: row,
        number: row.number,
      })),
    }),
    matches: (text: string) =>
      searchText(state.topics, text, {
        fields: (row) => [row.title, row.body, row.author],
        weights: [2, 1, 1],
        prefix: true,
      }).slice(0, 50).map((hit) => listing(hit.row)),
    replies: (text: string) =>
      searchText(state.comments, text, {
        fields: (row) => [row.text, row.author],
        prefix: true,
      }).filter((hit) => hit.row.retracted === undefined).map(
        (hit) => listing(hit.row.topic),
      ),
    resources: (text: string) =>
      searchText(state.links, text, {
        fields: (row) => [row.caption, row.url, row.author],
        prefix: true,
      }).filter((hit) => hit.row.retracted === undefined).map(
        (hit) => listing(hit.row.topic),
      ),
    related: (text: string) =>
      searchText(state.topics, text, {
        fields: (row) => [row.title, row.body],
        weights: [2, 1],
        match: "any",
      }).slice(0, 50).map((hit) => listing(hit.row)),
    detail: (page: { number: number; start: number }) => ({
      revision: state.revision ?? 0,
      threads: state.topics.filter((row) => row.number === page.number).slice(
        0,
        1,
      ).map((row) => ({
        address: row,
        value: {
          activity: row.lastActivityAt,
          author: row.filed.by.name,
          body: row.continuation.length === 0 ? row.body : row.body.slice(
            0,
            row.body.length - row.continuation.join("").length,
          ),
          continuation: row.continuation,
          filed: row.filed.at,
          number: row.number,
          title: row.title,
        },
      })),
      replies: state.comments.filter((row) =>
        row.topic.number === page.number && row.retracted === undefined
      ).slice(page.start, page.start + 128).map((row) => ({
        address: row,
        value: {
          author: row.posted.by.name,
          continuation: row.continuation,
          posted: row.posted.at,
          text: row.continuation.length === 0 ? row.text : row.text.slice(
            0,
            row.text.length - row.continuation.join("").length,
          ),
          topic: row.topic,
        },
      })),
      links: state.links.filter((row) =>
        row.topic.number === page.number && row.retracted === undefined
      ).slice(page.start, page.start + 128).map((row) => ({
        address: row,
        value: {
          author: row.posted.by.name,
          caption: row.caption,
          kind: row.kind,
          posted: row.posted.at,
          topic: row.topic,
          url: row.url,
        },
      })),
      mentions: state.mentions.filter((row) =>
        row.source.number === page.number
      ).slice(page.start, page.start + 128).map((row) => ({
        address: row,
        value: {
          source: row.source,
          target: row.target,
          targetNumber: row.target.number,
          targetTitle: row.target.title,
        },
      })),
    }),
    retractLink: dropLink,
    retractComment: dropComment,
    cite,
    unmention: undo,
    update,
    file: submit,
    comment: post,
    link: addLink,
    mention: mention(state),
    changeWindow: resize,
    selectTopic: choose,
    [UI]: (
      <section style="max-width:1200px;margin:0 auto;padding:20px;color:#19334a">
        <header style="display:flex;align-items:center;gap:12px">
          <h1>Topics</h1>
          <strong style="background-color:#e5f4ef;padding:6px;border-radius:8px">
            {state.filedCount} filed
          </strong>
          <button
            type="button"
            aria-pressed={!(query === listQuery
              ? list === "words"
              : query.trim() !== "")}
            data-pending-group="mode"
            data-pending-pressed="true"
            data-pending-rest="false"
            data-pending-text="Activity"
            onClick={() => switchMode({ list: "activity", query })}
          >
            Activity
          </button>
          <button
            type="button"
            aria-pressed={query === listQuery
              ? list === "words"
              : query.trim() !== ""}
            data-pending-group="mode"
            data-pending-pressed="true"
            data-pending-rest="false"
            data-pending-text="Words"
            onClick={() => switchMode({ list: "words", query })}
          >
            Words
          </button>
          <cf-input
            aria-label="Search"
            placeholder="Search titles and bodies"
            value={query}
            oncf-input={setQuery(state)}
            onInput={forgetMode(state)}
          />
          <cf-input
            aria-label="Display name"
            value={authorName}
            oncf-input={setName(state)}
          />
        </header>
        <details style="padding:12px;background-color:#f1f5fa">
          <summary>New Topic</summary>
          <cf-input
            aria-label="Title"
            placeholder="Title"
            value={state.title}
            oncf-input={setTitle(state)}
          />
          <cf-input
            aria-label="Body"
            placeholder="Body"
            value={state.body}
            oncf-input={setBody(state)}
          />
          <button
            type="button"
            onClick={() =>
              submit({
                rows: [{
                  author: authorName,
                  body: state.body,
                  continuation: [],
                  title: state.title,
                }],
              })}
          >
            File Topic
          </button>
        </details>
        <div style="display:flex;gap:24px;margin-top:16px">
          <aside style="width:40%;max-height:75vh;overflow:auto">
            {state.filedCount > shown && (
              <button
                type="button"
                onClick={() => resize({ more: true })}
              >
                Show More (+50)
              </button>
            )}
            {shown > 50 && (
              <button
                type="button"
                onClick={() => resize({ more: false })}
              >
                Show Fewer (-50)
              </button>
            )}
            <span data-pending-output="mode" />
            <ul style="padding:0">
              {(query.trim() === "" ||
                (query === listQuery && list === "activity")) && (
                <>
                  {topics.toSorted((a, b) =>
                    b.lastActivityAt - a.lastActivityAt
                  ).slice(0, shown).map((topic) => (
                    <li>
                      <button
                        type="button"
                        style="width:100%;text-align:left;padding:10px;background-color:#f1f5fa;border-width:0;margin-bottom:4px"
                        data-pending-group="topic"
                        data-pending-text={`#${topic.number}`}
                        onClick={() => choose({ number: topic.number })}
                      >
                        {`#${topic.number} ${topic.title}`} ·{" "}
                        {topic.commentCount} comments
                      </button>
                    </li>
                  ))}
                </>
              )}
              {query.trim() !== "" &&
                (query !== listQuery || list === "words") && (
                <>
                  {searchText(topics, query, {
                    fields: (row) => [row.title, row.body],
                    weights: [2, 1],
                    prefix: true,
                  }).slice(0, shown).map((hit) => (
                    <li>
                      <button
                        type="button"
                        style="width:100%;text-align:left;padding:10px;background-color:#f1f5fa;border-width:0;margin-bottom:4px"
                        data-pending-group="topic"
                        data-pending-text={`#${hit.row.number}`}
                        onClick={() => choose({ number: hit.row.number })}
                      >
                        {`#${hit.row.number} ${hit.row.title} · ${hit.row.commentCount} comments`}
                      </button>
                    </li>
                  ))}
                </>
              )}
            </ul>
          </aside>
          <article style="width:60%;max-height:75vh;overflow:auto">
            <span data-pending-output="topic" />
            {selectedNumber === 0 && (
              <p>Select a topic to read the discussion.</p>
            )}
            {selectedNumber !== 0 && (
              <>
                {topics.filter((topic) => topic.number === selectedNumber)
                  .slice(0, 1).map((topic) => (
                    <div>
                      <h2>#{topic.number} {topic.title}</h2>
                      Filed by{" "}
                      <cf-author
                        role="note"
                        aria-label="Filed by"
                        $value={topic.filed}
                      />{" "}
                      <small
                        role="note"
                        aria-label="Nickname"
                        style="display:inline-block"
                      >
                        Nickname: {topic.filed.by.name}
                      </small>
                      <p style="white-space:pre-wrap;line-height:1.5">
                        {topic.continuation.length === 0
                          ? topic.body
                          : topic.body.slice(
                            0,
                            topic.body.length -
                              topic.continuation.join("").length,
                          )}
                        {topic.continuation.join("")}
                      </p>
                      {topic.bodyEdit !== undefined && (
                        <small>
                          Body edited by{" "}
                          <cf-author
                            role="note"
                            aria-label="Body edited by"
                            $value={topic.bodyEdit.at}
                          />{" "}
                          <small
                            role="note"
                            aria-label="Nickname"
                            style="display:inline-block"
                          >
                            Nickname: {topic.bodyEdit.by.name}
                          </small>{" "}
                          at {topic.bodyEdit.at}
                        </small>
                      )}
                      {topic.titleEdit !== undefined && (
                        <small>
                          Title edited by{" "}
                          <cf-author
                            role="note"
                            aria-label="Title edited by"
                            $value={topic.titleEdit.at}
                          />{" "}
                          <small
                            role="note"
                            aria-label="Nickname"
                            style="display:inline-block"
                          >
                            Nickname: {topic.titleEdit.by.name}
                          </small>
                        </small>
                      )}
                      <details>
                        <summary>
                          Edit from the title and body fields above
                        </summary>
                        <button
                          type="button"
                          onClick={() =>
                            update({
                              topic,
                              author: authorName,
                              text: state.title,
                              body: false,
                            })}
                        >
                          Update title
                        </button>
                        <button
                          type="button"
                          disabled={state.body === ""}
                          onClick={() =>
                            update({
                              topic,
                              author: authorName,
                              text: state.body,
                              body: true,
                            })}
                        >
                          Update body
                        </button>
                      </details>
                      <cf-input
                        aria-label="Comment"
                        placeholder="Add a comment"
                        value={commentDraft}
                        oncf-input={setDraft(state)}
                      />
                      <button
                        type="button"
                        onClick={() =>
                          post({
                            rows: [{
                              author: authorName,
                              removed: false,
                              text: commentDraft,
                              continuation: [],
                              topic,
                            }],
                          })}
                      >
                        Post Comment
                      </button>
                      <cf-input
                        aria-label="Link URL"
                        value={state.url}
                        oncf-input={setUrl(state)}
                      />
                      <button
                        type="button"
                        onClick={() =>
                          addLink({
                            rows: [{
                              topic,
                              author: authorName,
                              url: state.url,
                              kind: "web",
                              caption: "",
                              removed: false,
                            }],
                          })}
                      >
                        Add link
                      </button>
                    </div>
                  ))}
                <details>
                  <summary>Mention a topic</summary>
                  {topics.slice(0, shown).filter((topic) =>
                    topic.number !== selectedNumber
                  ).map((target) => (
                    <button
                      type="button"
                      onClick={() => cite({ number: selectedNumber, target })}
                    >
                      Mention #{target.number} {target.title}
                    </button>
                  ))}
                </details>
                <h3>Links</h3>
              </>
            )}
            <ul>
              {selectedNumber !== 0 && (
                <>
                  {state.links.filter((row) =>
                    row.topic.number === selectedNumber &&
                    row.retracted === undefined
                  ).slice(0, 4096).map((item) => (
                    <li>
                      <strong>{item.caption || item.kind}</strong>{" "}
                      <code>{item.url}</code>{" "}
                      <cf-author
                        role="note"
                        aria-label="Link posted by"
                        $value={item.posted}
                      />{" "}
                      <small
                        role="note"
                        aria-label="Nickname"
                        style="display:inline-block"
                      >
                        Nickname: {item.posted.by.name}
                      </small>
                      <button
                        type="button"
                        onClick={() =>
                          dropLink({ item: item, author: authorName })}
                      >
                        Retract link
                      </button>
                    </li>
                  ))}
                </>
              )}
            </ul>
            {selectedNumber !== 0 && (
              <>
                {state.mentions.filter((edge) =>
                  edge.source.number === selectedNumber
                ).slice(0, 200).map((edge) => (
                  <button
                    type="button"
                    onClick={() => undo({ edge })}
                  >
                    Unmention #{edge.target.number}
                  </button>
                ))}
                <h3>Mentioned By</h3>
              </>
            )}
            <ul>
              {selectedNumber !== 0 && (
                <>
                  {state.mentions.filter((row) =>
                    row.target.number === selectedNumber &&
                    row.source !== row.target
                  ).slice(0, 200).map((edge) => (
                    <li>
                      <button
                        type="button"
                        onClick={() => choose({ number: edge.source.number })}
                      >
                        #{edge.source.number} {edge.source.title}
                      </button>
                    </li>
                  ))}
                </>
              )}
            </ul>
            {selectedNumber !== 0 && (
              <>
                {state.links.filter((row) =>
                  row.topic.number === selectedNumber &&
                  row.retracted !== undefined
                ).slice(0, 200).map((row) => (
                  <small>
                    {row.retracted !== undefined && (
                      <>
                        Link retracted by{" "}
                        <cf-author
                          role="note"
                          aria-label="Link retracted by"
                          $value={row.retracted.at}
                        />{" "}
                        <small
                          role="note"
                          aria-label="Nickname"
                          style="display:inline-block"
                        >
                          Nickname: {row.retracted.by.name}
                        </small>
                      </>
                    )}
                  </small>
                ))}
                {state.comments.filter((row) =>
                  row.topic.number === selectedNumber &&
                  row.retracted !== undefined
                ).slice(0, 200).map((row) => (
                  <small>
                    {row.retracted !== undefined && (
                      <>
                        Comment retracted by{" "}
                        <cf-author
                          role="note"
                          aria-label="Comment retracted by"
                          $value={row.retracted.at}
                        />{" "}
                        <small
                          role="note"
                          aria-label="Nickname"
                          style="display:inline-block"
                        >
                          Nickname: {row.retracted.by.name}
                        </small>
                      </>
                    )}
                  </small>
                ))}
                <h3>Comments</h3>
              </>
            )}
            <ol>
              {selectedNumber !== 0 && (
                <>
                  {state.comments.filter((row) =>
                    row.topic.number === selectedNumber &&
                    row.retracted === undefined
                  ).slice(0, 4096).map((row) => (
                    <li>
                      <cf-author
                        role="note"
                        aria-label="Comment posted by"
                        $value={row.posted}
                      />{" "}
                      <small
                        role="note"
                        aria-label="Nickname"
                        style="display:inline-block"
                      >
                        Nickname: {row.posted.by.name}
                      </small>
                      <p style="white-space:pre-wrap">
                        {row.continuation.length === 0
                          ? row.text
                          : row.text.slice(
                            0,
                            row.text.length - row.continuation.join("").length,
                          )}
                        {row.continuation.join("")}
                      </p>
                      <button
                        type="button"
                        onClick={() =>
                          dropComment({ item: row, author: authorName })}
                      >
                        Retract comment
                      </button>
                    </li>
                  ))}
                </>
              )}
            </ol>
          </article>
        </div>
        {/* Last, since its private branch labels everything computed after it. */}
        <cf-url-param
          name="topic"
          value={selectedNumber === 0 ? "" : String(selectedNumber)}
          oncf-change={openLinked(state)}
        />
      </section>
    ),
  };
});
