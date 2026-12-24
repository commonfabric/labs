# A page sends nothing by itself, and a link goes where the person sees it go

A link opens when a person clicks it, also in a private space, in a private note
and when a pattern put its address together. If the address contains something
that not everyone may read, and no person typed the address, the page shows the
address next to the link. Two rules cover every channel:

1. **A page loads from its own server only.** The browser enforces it. What has
   to come from outside is a stored file or a service of plan 6. One exception
   stays for now: the background of a public map (change 4).
2. **An outside address is delivered to everyone when a person follows it.** The
   kernel decides from the label of the address (check 2). Following the link is
   the release, if a person typed the address or the page shows it.

**Assumes** (what changes otherwise is under [Other answers](#other-answers)):

- A link with an address that is not for everyone opens with one click if the
  page shows the address (decided by the owner).
- Following a link also releases that this link was there. A pattern can choose
  from private data which of many prepared links it draws, and a click tells the
  site which one: at most log2 of the number of links that it could have drawn,
  for each click, adding up. Only the address in the status bar shows it.

## Today

Paths are in `runtime/`. "Everyone" means the label for everyone.

| Channel | Who receives something | Today | Rule | If it does not load, the person sees |
| --- | --- | --- | --- | --- |
| Link in a template, `http(s)` | The site | `can_release` (`core/kernel/src/links.rs`) admits a constant or a text that a person entered, and only with the label for everyone. A private bookmark and every composed address are withheld. Nothing says so | 2 | The text of the link, and "This link holds something that may not leave" |
| Link in Markdown | The site | Not checked. `#link` in `ui/src/v2/components/cf-markdown/render.ts` makes an `<a href title>` without `rel`, and `viewer_property` admits private text. A pattern can put a private value into the address behind the word "Help". A click replaces the page | 2 | The same |
| `mailto`, `tel` | A program on the device | As `http(s)` | None: the person sees the draft or the number before anything is sent | Nothing changes |
| Link to an instance or row, `open(ref)`, a wish that opens something | The server that stores it | The address is resolved for the reader (`link_address`) | None: that server has the thing. The reference is a value and is withheld as one | "This page does not exist, or you cannot open it" |
| `img`, `audio`, `video` | Nobody | Stored files only (`BlobSource`, `client/src/render/files.ts`). The page's policy still says `img-src *` and `media-src *` (`core/server/src/page_policy.rs`) | 1 | The `alt` text, and "Picture not available" |
| Face in `cf-profile-badge` | **Any site that the address names** | `avatarSource` (`client/src/bindings/controls.ts`) loads any `https:` address when the page opens. The site learns who looks, and when | 1 | The initial |
| Map background | `tile.openstreetmap.org` | `map-layer.ts` in `ui/src/v2/components/cf-map/` loads it. The positions have to be public, but data of a private space counts as public there | 1, with the exception | The pins on a plain grid, and "No map background: this place is private" |
| Link preview | Nobody | `cf-link-preview` passes the compiler and the verifier, but no such element exists | Remove | - |
| Picture in Markdown | Nobody | Drawn as its `alt` text (`webLinksOnly`). `sink_at` (`core/exec/src/cfc/sinks.rs`) still withholds a whole private text that contains `![` | 1 | The `alt` text |
| Styles, fonts, drawings, `target`, `ping`, `download`, form targets | Nobody | Nothing that loads or opens is admitted: `core/verify/src/css.rs`, `client/src/render/svg.ts`, `attribute_sink` and `element-attributes.txt` in `core/verify/src/plan/` | Stays | The usual font |
| Referrer | The site, or another server | None for an outside link. The origin of this server when a page on another server opens | None is sent | - |
| The address of a page, pasted into a messenger or a mail | The robot that fetches a preview, without a session | `navigation` (`core/server/src/http.rs`) answers every address with the same empty shell | The answer holds no title, name or picture, and a `GET` changes nothing | - |
| Copy, save, file name, page title, print, share menu | The person | `cf-copy-button.text` and `cf-file.name` take public data only. The runtime has no call for print or share | None: whoever may read a value may copy, print or save it | - |
| `#name=value` in the address bar (`cf-url-param`) | The person; whoever gets a copy from them | Private values are allowed after the `#`, which no request carries (CLIENT-132) | None | - |
| Translation, spelling checks and synchronized history of the browser | The maker of the browser | The person's settings | None: the person chose the browser | - |
| Notification of the system | The push service of a phone or browser | Does not exist | When it is built: the message says only that something is new, and the device fetches the text | - |
| Guest frame | Whoever serves a host name that the guest chose | No request, no WebRTC (`client/src/guest/document.ts`). A guest can still make the browser look up a name (module 09, "Open questions") | 1, and check 5: change 7 of plan 3. Until a browser can be stopped from looking up names, a frame there gets only what everyone may read | "This part cannot show your private data in this browser" |

On the server, `release_links` (`core/exec/src/client/views.rs`) applies the
kernel's answer. Its callers are `exec_core/links.rs` and, in
`directory/application/`, `bindings.rs`, `windows.rs` and `subscription.rs`. A
private space has empty labels, so `LinkAudience` asks who reads it.

## Target

```rust
// kernel/src/links.rs. Replaces `can_release`.
pub enum Follow { Public, Typed, Shown, Denied(Denied) } // reason: plan 1
/// `address` includes the limits of what chose the address (LABEL-116).
pub fn follow(address: &Label, by: &Presser) -> Follow;
Value::Outbound(Follow, Box<Datum>) // exec/src/runtime/value.rs, like `Trusted`
```

| The first line that fits | Answer | The page |
| --- | --- | --- |
| Everyone may read the address | `Public` | An ordinary link, whoever put the address together |
| This person may not lift one of its limits (`may_lift`, plan 3) | `Denied` | The text of the link and the reason |
| A person typed or pasted the address, and nothing changed it (the mark `cf:direct-event`, plan 4) | `Typed` | An ordinary link |
| Anything else | `Shown` | The link, and its address |

`mailto:` and `tel:` are not part of this table. They open a program on the
person's own device, which shows the draft or the number before anything is
sent. The page asks only whether this person may read the address.

A single literal of the plan is for everyone. A literal that a value chooses,
`secret ? "https://a.example/1" : "https://a.example/0"`, has the label of
`secret`, so it is `Shown` unless everyone may read that. All links of one
Markdown text get one answer. A text that joins a typed part with anything else
is not typed.

**The address that is shown** follows the text of the link, for example "Map ·
**maps.example** /search?q=12 Elm Street". The host is bold, whole, and in ASCII
(`xn--…`). `outside_url` already refuses a user name and a password. In the
rest, a space and letters outside ASCII are decoded if they are printable and
neither invisible nor bidirectional; every other `%` form stays. If the text of
the link is the address, nothing is added. The pattern cannot style it, and the
visibility test (plan 3, change 3) has to pass for it. Of more than 200
characters the page shows the host, the length and "Show all", and the link
opens once all of it is shown.

**Only a `Public` or `Typed` link has an `href`.** The click handler opens a
`Shown` one. With an `href`, the browser could look up its host before the
click, and "Open in new tab" or a drag would not pass the test. Every anchor
with an outside `href` has `rel="noopener noreferrer"` and `target="_blank"`.

A map link built from a public restaurant's address is `Public`, and one built
from Ana's private address is `Shown`. A link that Ben pasted into the family's
chat is `Typed`, and so is Ana's private bookmark. One that a model wrote into
Ana's notes is `Shown`. An agent's web tool asks `may_send` instead (plan 6).

No longer present: `can_release`, `LinkAudience`, `constant_column`,
`avatarSource`, `safe_preview_url`, and the public-only rule that change 5 of
plan 3 keeps for two properties.

## Changes

**1. Typed links open.** `release_links` gets the viewer. A typed address passes
if each clause of its label names the viewer; plan 2 adds `Space(S)` to that
test. The labels of the row, the view and the query no longer count. Constants
pass as today, composed addresses only in a space that everybody may read, and
`mailto` and `tel` always. `bindLink` (`client/src/render/links.ts`) gives the
anchor a real `href` with `rel` and `target`; a click still goes through the
host. The page sends `Referrer-Policy: no-referrer` and `X-DNS-Prefetch-Control:
off`; `map-layer.ts` sets `referrerPolicy: "origin"`, because the map site asks
for one. Links in Markdown get `rel` and `target`, and lose `title`, which could
name another site. Until change 3 a private value in one still leaves unseen, as
today. _Tests:_ `t_label_42_link_release` in `bindings.rs`; `editors.rs` in
`exec/tests/execution/`; "T-CLIENT-31" in `shell/test/row-host-browser.test.ts`:
in a private space a typed link opens for both people; Ana's private bookmark
opens for Ana, and Ben's bytes hold no address. _A person notices:_ bookmarks
open. Composed links in private spaces still do not. +250 −200. Depends on
nothing. **Must land before change 2 of plan 2,** or `can_release` closes every
link in a private space.

**2. A page loads from its own server only.** In `page_policy.rs`: `img-src
'self' data: blob: https://tile.openstreetmap.org` and `media-src 'self' data:
blob:`. `cf-profile-badge` takes no address for a face: `avatarSource` and the
property `avatar` that it reads go (`client/src/bindings/controls.ts`). No
pattern in the repository sets that property. Profiles store `picture` as a
file. Their own page draws it, and labs#11033 draws it in the badge. A pattern
outside the repository that passes an address shows the initial until it passes
the file. Remove `cf-link-preview` and the property `avatar` of
`cf-cfc-authorship`, which nothing draws, from `table.rs`, `sections.rs`,
`viewer.rs`, `sinks.rs` and `sinks.ts`, with the test for `![`. The patterns
`bookmarks`, `link-preview` and `cfc-authorship-chat` change with it. _Tests:_
`page_policy.rs`; a face with an outside address causes no request; `<svg>` with
`<a href>`, `<image href>` or `<use href>` does not verify
(`verify/vectors/svg.json`); a `GET` without a session holds no title or name.
_A person notices:_ a face from an outside address is an initial. +120 −350.
Depends on nothing.

**3. The address is shown.** `follow` in the kernel, and `Value::Outbound`. The
server sends an outside address as a value with its label, like any other, and
`release_links` handles only inside links. The browser's core asks `follow`
where it makes a `Value::Trusted` today (`core/exec/src/subs/mod.rs`), for the
`href` of an outside link and the `content` of `cf-markdown`. It reaches
`bindLink` and `cf-markdown` through `display_value`, `output_value`
(`core/abi/src/browser/mod.rs`) and `browser-codec.ts`. They share one function
in `ui/` for the readable form. _Tests,_ in the browser with two people: a map
link from a private address shows it and opens; it does not open while the
address is covered, transparent, clipped or 100 ms old; no host is looked up
before the click; "Show all"; `xn--`, `%E2%80%AE` and `user@host`; a literal
chosen by a private value is shown; a private value in a Markdown link is
visible; one test in the guide's four places. _A person notices:_ links with
private data open. +500 −400. Depends on 1, on the first commit of change 3 of
plan 1, on changes 1 and 2 of plan 2, and on changes 2 and 3 of plan 3.

**4. A private map draws no background.** The map site must not learn a private
area. The core also makes a `Value::Outbound` of each hole of `cf-map`.
`map-layer.ts` adds the tile layer only if all of them are `Public`, and
otherwise draws the pins on a plain grid. On a public map, the area that the
person moves to still reaches the map site. _Tests:_ a map in a private space
causes no request; a public one does. _A person notices:_ that map loses its
background. No pattern in the repository uses `cf-map`. +80 −10. Depends on 3;
until then such a map loads its background as today. It removes the public-only
rule that change 5 of plan 3 keeps for the map.

**Later: the map background as a service.** Needed when a pattern in use shows a
map that not everyone may read. A kind `tiles` in `services` (plan 6): the page
asks its own server, the core asks `may_send` with the label of the positions,
and `img-src` loses the last outside host. It follows the site's
`Cache-Control`. A fast answer tells that somebody looked at that area before.

## Other answers

- *A link with private data opens with nothing shown,* or *does not open.* Drop
  `Shown`. In the first case, a click on "Help" can send anything to any site.
- *Following does not release that the link was there.* `follow` also gets the
  labels of the row and its conditions. Every link in a private space shows its
  address.

## Stored data and running clients

Stored rows need nothing. The three patterns of change 2 need an update where
they are installed. Open pages reload after change 3.

## Cost

One kernel call per label. Measure 1,000 rows with links around change 3.

## Risks

A pattern can encode a private text, and the page shows
`evil.example/?d=U2VjcmV0`. The person sees where it goes, not what.

## Specification

- LABEL-109: the table under [Target](#target) replaces the part on composed
  addresses. CLIENT-110: the client gets an address that its viewer may read.
  CLIENT-92, CLIENT-133: the page's own server and the map site are the sources.
- CFC needs a ruling: §13.13 has rules for an agent's sessions and none for a
  person's own browser. Proposed text: "Following a link in a person's own
  browser is that person's act. It sends the address to its site and releases
  that the link was there. The address is released if everyone may read it, if a
  person entered it and it is unchanged, or if the whole address was displayed
  with the link when the person followed it. The release lifts only the limits
  that this person may lift. A link to a program on the person's own device,
  such as a mail draft or a telephone number, releases nothing, because that
  program shows it and waits for the person."
