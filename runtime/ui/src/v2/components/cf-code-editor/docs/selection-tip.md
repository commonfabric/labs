# The selection tip in cf-code-editor

The editor shows the children of its `selection` slot just below where the main
selection ends, while the selection holds text. A host puts there what acts on
the selected text, such as a button that starts a comment on it, so the control
appears where the person is looking at the moment they select.

## The host's side

```tsx
<cf-code-editor
  $value={content}
  collaborative
  oncf-selection-change={trackSelection({ selection })}
>
  <cf-button slot="selection" onClick={startComment({ selection })}>
    Comment
  </cf-button>
</cf-code-editor>;
```

- A child with `slot="selection"` is the tip's, and not the
  [margin](margin.md)'s. More than one such child is shown together, in their
  order.
- The tip shows while all of these hold: the main selection holds text, the
  editor or one of the tip's children has focus or a press on the tip is under
  way, and no pointer pressed in the text is still down. A selection dragged out
  with the pointer therefore shows the tip once the button is released, and one
  made with the keyboard shows it at once. Otherwise the tip is hidden.
- A press on the tip takes the focus out of the editor, as a press on any button
  does, so what is typed next does not replace the selected text. The selection
  stays where it is in the editor, which reports no change to it, so a handler
  acting on the selection reads the one the tip was shown for. The tip stays
  shown while the press lasts, wherever the focus goes, so the click that ends
  the press lands on it.
- The tip keeps showing while focus is on one of its children, so a keyboard
  user can tab to it from the editor. That holds where the editor sits in a
  shadow tree, and for a child whose focus is inside its own shadow tree.
- The tip comes after the text in tab order and before the [margin](margin.md)'s
  children, so Tab from the text reaches it first. Where the editor indents on
  Tab, as it does unless `tabIndent` is off, CodeMirror's Ctrl+M (Shift+Alt+M on
  macOS) first turns on its tab-focus mode, in which Tab moves the focus instead
  and the selection stays as it is. The same keys turn the mode off. Escape,
  which turns the mode on for one Tab in other CodeMirror editors, also
  collapses the selection here, and the tip goes with it.
- What the tip does is the host's. The editor reports the selection through
  `cf-selection-change` as it always does ([highlights.md](highlights.md)), and
  a handler anchoring the selected text reads it from there. A host that wants
  the tip gone while it would refuse, such as while a comment is already being
  written, hides its child.

## Where it goes

The tip's top sits 6 pixels below the bottom of the selection's last character,
and its left edge where that character ends. Where that would carry the tip past
the right side of the text's visible part, it moves left until it is 8 pixels
inside it, and never further left than 8 pixels from that part's left side, so
it covers neither the margin nor anything past the text. It is hidden while the
end of the selection is scrolled out of the text's visible part, in any
direction.

The tip is placed in CodeMirror's measure cycle, whenever the selection, the
text, its layout, the focus, the tip's size, or the scroll position changes, and
when a child is added to the slot or removed from it. `placeSelectionTip()` in
`features/selection-tip.ts` is the placement on its own, and reads nothing from
the page.

A hidden tip keeps its place in the layout, invisible, so its width is known
before it is first placed.
