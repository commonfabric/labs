/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Binds the Markdown editor to collaborative text and mirrors its current contents. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  type Text,
  UI,
} from "@commonfabric/pattern-language";

type Input = { content: PerSpace<Default<Text, "">> };

const setContent = handler<{ content: string }, Input>((e, s) => {
  s.content.applyChanges([{
    from: 0,
    to: s.content.length,
    insert: e.content,
  }]);
});

/** Keeps the editor mounted when the preview changes. */
export const CodeEditorCell = pattern((s: PatternState<Input>) => {
  const content = s.content.slice(0);
  return {
    name: "Code Editor Test",
    content,
    setContent: setContent(s),
    [UI]: (
      <section id="test-container" style="display:grid;gap:1rem;padding:1rem">
        <h2>Code Editor Cursor Test</h2>
        <div
          id="editor-container"
          style="border:1px solid #ccc;border-radius:8px;min-height:200px"
        >
          <cf-code-editor
            role="textbox"
            aria-label="Markdown"
            $value={s.content}
            language="text/markdown"
          />
        </div>
        <div
          id="content-display"
          role="status"
          style="padding:0.5rem;background:#f5f5f5;white-space:pre-wrap"
        >
          Content: {content}
        </div>
      </section>
    ),
  };
});

export default CodeEditorCell;
