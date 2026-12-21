# Native view gaps that lead to guest frames

Keep this list with the [pattern creation evaluation](README.md#native-views-first).
Give correctness, privacy and reliable first use priority over reducing frame
count. A native replacement has to preserve the requested behavior.

## Review each frame

1. Read the spec and the generated source, including the contract. Use
   `guest_fallback.json` as a starting point. Even a spec marked
   `native-with-guest` may need only a small part of its UI in a frame.
2. Name the exact behavior that needs the guest. Keep forms, lists, navigation,
   sharing and decisions about who can change state in the native pattern.
   Check whether the guest could receive fewer inputs or expose fewer verbs.
3. Record whether the frame could be removed with existing features, needs a
   missing capability, or should remain for specialized browser behavior. For a
   new gap, add a row below with a spec, a native alternative and a browser
   check. Keep screenshots and run-specific verdicts with the private results.
4. When a capability lands, try the same spec again. Verify the interaction
   at both viewport sizes, with the intended viewer roles. Move proven
   techniques into the authoring guide and remove resolved gaps from this list.

## What the native view can do

- Draw static vector geometry in JSX with `svg`, `g`, `path`, `circle`, `rect`
  and `line`. Use literal geometry and paint. Put the graphic inside a labeled
  native button when the whole icon is a target. The
  [compiler](../../../runtime/core/compiler/src/table.rs) and
  [renderer](../../../runtime/client/src/render/template.ts) must both support
  a drawing. The renderer's [geometry checks](../../../runtime/client/src/render/svg.ts)
  constrain paint, attributes and coordinates.
- Use `cf-drag-source` and `cf-drop-zone` for
  [moving a stored row](../../common/patterns/compiled.md#move-a-row-by-dragging-it).
  Use presence for transient collaborator state. A free-position pinboard also
  needs local motion between updates.
- Show the pending, result and error states of `generateText` natively.
  A guest timer that changes a message cannot cancel a request or establish
  that the provider timed out.
- Play an existing audio blob with a native audio element. Generating sound,
  mixing loops and synchronizing animation with an audio clock require
  additional capabilities.

## Candidates to evaluate

These are proposals. The goal is to eliminate a frame where possible and to
reduce the work inside any frame that remains.

| Capability | Exercise | Smallest useful change and completion check |
| --- | --- | --- |
| Packaged static artwork | Garden birds, night sky | Let a pattern refer to a bundled SVG as a passive local image. A bird portrait or roofline should survive save, deployment and reload without a frame, external fetch or executable markup. |
| Simple motion | Battleship | Rotate a decorative radar beam above native board controls, respect reduced motion and leave clicks and keyboard focus on the board. This can remove a frame whose only job is a CSS animation. |
| Data-driven vector graphics | Night sky, reward wheel | Bind validated coordinates and paint to state. Verify a slider moves the stars and changed weights resize the wedges. Preserve accessible selection and native labels. Spin physics and timed audio may still need a guest. |
| Local timing | Sound pad, recipe assistant | Display time left from a deadline or elapsed time while pending. Verify two views agree after a tab sleeps, without a shared write on every tick. Keep cancellation and retry explicit. |
| Short audio cues | Garden birds | Play a bounded local sound after a gesture. Verify the ear control plays one call without adding a sighting. Keep sequencer playback in a guest while it needs sample-accurate scheduling. |
| Continuous drag previews | Cursor board | Expose pointer capture, board-relative coordinates and a local preview that can be canceled. Verify a drag outside the board ends correctly and commits once. Keep pin editing native. |
| Audio clock and synchronized rendering | Rhythm pad, sound pad, band setlist | First isolate playback and the moving indicator. Verify tempo changes, mute and stop during playback. Move the grid, transport buttons, setlist and shared settings out of the frame wherever possible. |

## Local SVG files

The compiled pattern language does not export `dataFile()`, `dataFile.url()`
or `dataFile.urls()`. The declarations in
[`base/api`](../../../base/api/index.ts) describe a separate API.
In that API, `dataFile()` reads SVG markup as text and `dataFile.url()`
returns a data URL. The native compiled view rejects data URLs in image
sources. A relative image URL resolves against the server. It does not attach
an image to the program.

For an existing guest, the guest declaration can bundle an assets directory.
The [guest loader](../../../runtime/client/src/guest/document.ts) resolves
`cf-asset:` references in the guest document, including SVG images. This
does not provide a native image reference. For a simple drawing use
[inline SVG](../../common/patterns/compiled.md#static-vector-graphics).

Start with a packaged image reference. Resolve a literal relative path within
the pattern at compile time, include the asset in the saved program and render
it through the image path. Test missing files, offline reload and rejection of
active content and external references. Evaluate a broader text or directory
API separately if another exercise needs one.
