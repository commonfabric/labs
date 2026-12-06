# The margin in cf-code-editor

The editor shows its element children in a margin beside its text. A child that
names one of the collaborative field's anchors sits beside the line where that
anchor is, so a comment, a note, or any other aside a host draws stays level
with the text it is about while the text is edited, scrolled, and wrapped. The
anchors are the ones [highlights](highlights.md) are drawn between: points in
the field's text that Memory moves through every edit.

## The host's side

```tsx
<cf-code-editor $value={content} collaborative highlights={highlights}>
  <cf-vstack>
    <cf-text>Comments</cf-text>
  </cf-vstack>
  {comments.map((comment) => (
    <cf-vstack data-anchor={comment.fromAnchor}>
      <cf-text>{comment.body}</cf-text>
    </cf-vstack>
  ))}
</cf-code-editor>;
```

- The margin is a column of the editor's children, in their order. A child given
  to a named slot, such as the [selection tip](selection-tip.md)'s
  `slot="selection"`, is not one of them. A child drawn as `display: contents`,
  such as the element that holds the rows of a mapped list, is looked through:
  its children are the margin's. A child's `order` style places it in the column
  as it would in any flex column, and a hidden child takes no place.
- A child whose `data-anchor` attribute names an anchor of the field sits beside
  the text at that anchor: its top is level with the top of the text there. An
  empty `data-anchor` names none.
- A child that names no anchor sits under the child before it in the column, and
  moves with it. The children before the first that names an anchor lead the
  margin, so a header goes first. They sit at its top, and while the page, or an
  element around the editor, is scrolled past that top they move down to stay in
  view, as far as the margin's bottom. The other children keep their places
  beside the text and pass behind them, so a host gives its header a background
  and a `z-index` above the children it covers.
- Children are kept `--cf-code-editor-margin-gap` apart, `0.5rem` unless the
  host sets it. Where two would come closer, the lower one moves down. The first
  child in the column whose anchor is the start of a highlight whose `kind` is
  `active` keeps its place beside its text, and the children above it move up to
  make way, as far as the children at the top leave room. Any later such child
  is placed as the others are.
- A child naming an anchor the field does not hold, such as one not yet written
  or one since removed, sits after the children whose anchors it holds.
- With no element child in its default slot, the editor draws no margin and its
  text takes the full width.

## Width and wrapping

The text and the margin share the editor's width, the text taking three parts
and the margin one, from bases of `--cf-code-editor-text-basis` (`24rem`) and
`--cf-code-editor-margin-basis` (`16rem`), with
`--cf-code-editor-margin-spacing` (`1rem`) between them. Where the two bases do
not fit side by side, the margin wraps below the text. Nothing there is level
with any line, so the margin is the column as it stands: its children in their
order, none moved.

## How a child is moved

The margin lays its children out as a column and then moves each run of them, a
child that names an anchor with the children under it, by its `translate` style.
The margin owns that property on its children. A host that sets a child's
`style` attribute replaces the `translate` the margin wrote there, and the
margin writes it again, from the next measurement, before the browser paints.

The margin measures in CodeMirror's measure cycle, where the editor's own layout
is read. It measures again whenever the text or its layout changes, the view
scrolls or the page around it does, the anchors or the highlights change, a
child is added, removed, or resized, or a child's `style` or `data-anchor`
changes. Where the text at an anchor lies outside the part of the document
CodeMirror has drawn, the margin places it at the top of its line, by the
heights CodeMirror estimates for the lines above it.

`features/margin.ts` holds the arrangement. `arrangeMargin()` there turns where
the column puts each child into how far each run moves, and
`placeMarginGroups()` is the placement on its own; neither reads the page.
