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

## Try the native view first

**Night sky.** Use [literal SVG](../../common/patterns/compiled.md#static-vector-graphics)
for a fixed roofline. Put each star in a labeled native button. Change the
button's `left` and `top` as the slider moves. The
[CSS subset](../../../runtime/client/src/render/css.ts) supports finite
transitions on these properties. When the viewer prefers reduced motion,
the [renderer](../../../runtime/client/README.md#renderer) moves the star
immediately and preserves opacity and color feedback. Check that switching
the preference mid-glide keeps the same target and keyboard focus.
Keep events and changing values outside the SVG. The
[template compiler](../../../runtime/client/src/render/template.ts) requires
constant attributes and [checks geometry and paint](../../../runtime/client/src/render/svg.ts).

For a pulse, nest two spans inside the button. Paint the light only on the
inner span. Give the outer span no background, border or text. Start with
the outer opacity at one and the inner at zero. On each successful log of
that star, swap the two values with equal linear transitions. The effective
opacity is their product, zero at either end and 0.25 halfway through.
Keep the button's label outside both spans. Check the start, midpoint and end
in a browser at both viewport sizes. Also check rapid logs, focus and a
motion-off setting. A position and opacity test alone does not verify the
entire scene.

**Recipe assistant.** Show the active request's
[`pending`, `result` and `error`](../../../base/pattern-language/src/authoring.ts)
in the native view. A timer that changes a message cannot cancel the request
or prove a timeout. The [HTTP connector](../../../runtime/core/server/src/connectors/http.rs)
bounds delivery and the [request tests](../../../runtime/core/exec/tests/derived_requests.rs)
cover a reported timeout. For the full interaction, use a controlled provider.
Check that a timeout settles, retry starts a distinct request and a late reply
cannot replace the retry or another viewer's result.

## Candidates to evaluate

Prioritize changes that can remove an entire frame with a small, testable
addition. Try the radar sweep and pointer capture first. Test short sounds
before building a sequencer. Move a capability up when a browser test shows
it is the last obstacle. Track independent needs separately, even when one
guest handles several of them.

| Capability and exercise | Keep native now | What would close the gap |
| --- | --- | --- |
| Repeating motion · Battleship | Keep the fleet, radar grid, aim and hit markers in native controls. | Rotate the sweep without shared writes. With reduced motion, leave a still marker. Preserve pointer targeting and keyboard focus on the board. |
| Free dragging · Cursor board | Use [`cf-drag-source` and `cf-drop-zone`](../../common/patterns/compiled.md#move-a-row-by-dragging-it) for named zones and presence for transient positions. [Pointer movement](../../../runtime/client/src/render/renderer.ts) reports viewport coordinates. | Capture the pointer and preview a pin in board coordinates after scrolling or resizing. Commit once on release, including outside the board. Cancel without a write on lost capture. |
| Short sound cues · Garden birds | Put a fixed portrait in a button. A native [audio element](../../../base/pattern-language/src/jsx-runtime.ts) can play an existing `BlobRef`. | Play a synthesized call from a gesture without recording a sighting. Verify audible output, mute and stop. |
| Local clocks · Sound pad, band setlist | Keep the round state, running order and settings in the pattern. Show request status directly when no countdown is required. | Display time left from a deadline without shared writes on each tick. Check agreement across tabs after one sleeps. |
| Changing geometry · Reward wheel | Keep weights, counts, the pointer and the committed winner in the pattern. | Redraw wedges as weights change and stop at the committed winner. Preserve accessible labels. A static image cannot express changing weights. |
| Scheduled sound and motion · Rhythm pad, sound pad, band setlist, reward wheel | Keep the step grid, presets, tempo and shared settings native. Keep playback activation and synchronized indicators together in the guest. | Schedule and mix sounds against one clock. Check audible beats against the playhead, meter or wedge crossings. Test tempo changes, peer edits, mute, stop and resuming a tab. |
| [Packaged artwork](#local-svg-files) · Garden birds, night sky | Use literal paths for fixed artwork. | Save a passive local image with the pattern and display it after deployment and offline reload. Prioritize this when file loading alone would remove a frame. |

## Local SVG files

The compiled pattern language does not export `dataFile()`, `dataFile.url()`
or `dataFile.urls()`. The declarations in
[`base/api`](../../../base/api/index.ts) describe a separate API. There,
`dataFile()` reads SVG markup as text, `dataFile.url()` returns a data URL
and `dataFile.urls()` lists supported assets in a directory.

Check these boundaries separately.

- **Native JSX.** Compile a literal path inside a button. Also try a
  state-bound circle coordinate, an SVG transform and `animateTransform`.
  The [compiler](../../../runtime/core/compiler/src/table.rs) accepts the
  fixed drawing and rejects each of those three variations. Use an HTML
  wrapper for motion and gestures.
- **Native image.** The [URL check](../../../runtime/client/src/render/sinks.ts)
  rejects data URLs. A relative `<img src="./sky.svg" alt="Sky" />` can compile.
  Put the file beside the entry and deploy to a server with no matching
  static route. Inspect the request and the image's natural width. A 404 and
  zero width identify a missing server resource. The source file beside the
  entry does not become an image attached to the saved pattern.
- **Guest image.** An existing guest can declare an assets directory. The
  [guest loader](../../../runtime/client/src/guest/document.ts) resolves
  `cf-asset:` references in the guest document. The
  [browser test](../../../runtime/client/src/guest/t-client-16.browser.test.ts)
  verifies SVG decoding there. That check covers only the guest.

For native packaging, resolve a literal path inside the source root at compile
time. Validate the image content and save the bytes with the program. Test
missing files, paths outside the root, scripts and external references. Verify
the saved image decodes after the original file is gone. Evaluate text and
directory APIs separately if a pattern needs them.
