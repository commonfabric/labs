# Browser shell

Run `bin/cf dev` from the repository root to serve the application.
`deno task row-assets` builds the assets for the server. The entry point in
[src/row/entry.ts](src/row/entry.ts) starts the row shell. The
[browser test](test/row-shell-browser.test.ts) exercises device linking, an
action and a reload against a local server.

The oldest browsers that open a page are Safari 26.0 and the web views of macOS
26.0 and iOS 26.0, the oldest systems that the Weaver app installs on. The build
refuses a program with syntax that they lack, such as a `using` declaration
([syntax.ts](../client/src/boot/syntax.ts)). It does not find a function or an
object that they lack.

If you reload while linking a device, Home may have recorded its delegation
before the browser received the receipt. When Home reports a duplicate ID, the
shell confirms registration only if Home lists the exact signed delegation and
shows that it has not been revoked.

Use the Common Fabric logo to open My Spaces, switch spaces, or create a space.
Select the title to return to the current space's root. Members, History and
Inspector stay in the header.

My Spaces shows the name you saved in Home. For unnamed spaces, the menu shows
the root pattern's title, or its text `name` output if it declares no title.
Visible entries without a readable label show `Space ·` followed by the last six
characters of the space ID. Hover over a link to see the full ID. The shell
reads these labels when you open the menu and keeps them out of Home.

In My Spaces, choose System, Light or Dark under Appearance. System follows the
device. The shell remembers a light or dark choice in this browser. Changing
appearance updates the open pattern without reloading it. Native HTML controls
inside the pattern mount use the same theme defaults as iframe guests. A pattern
can override those defaults with its own styles.

History opens a timeline over the current pattern. Owners can step through
retained data using the pattern installed when they open a preview. Actions in a
preview apply to its private branch. Close History or choose Return to Live to
follow the space again. Edited branches remain under Saved branches. A branch
saved before a pattern upgrade can still show the earlier interface.

A direct link to a view or output that needs no arguments keeps that projection
and its available actions. For a pattern without an interface, History shows the
first view that needs no arguments, or a read-only preview of the first output
that needs no arguments.

When an action is refused, the reason appears at the top of the window, below
the navigation bar, at any scroll position. Text from the pattern's handler
follows "The pattern says:". The message goes when the person presses again in
the view, a later action commits, the shell reopens the view, or the person
chooses Dismiss. A pattern shown inside another pattern uses the same place, and
several messages stack. A page embedded in a frame shows its messages at the top
of the frame, so a host keeps the frame no taller than its own window.

Inspector lists the plan hash and exported interfaces. Show source history
requests the entry module and any earlier versions available for restoration.

When you open a pattern in another space, the shell starts the pattern's
subscription before loading My Spaces. If an address is missing, the shell
checks Home for a pending join that could grant access before showing the
result.

The server sends the shell's page with a content security policy that admits
scripts from the server and the two inline scripts of
[public/index.html](public/index.html), which it hashes when it loads the build.
An inline script or an event-handler attribute added anywhere else does not run,
and neither does a script from another origin or a `blob:` location. Import a
new script from the build's files. Pictures and media load from the server or
from a `data:` or `blob:` location, and the background of a map loads from
OpenStreetMap. The policy is in
[page_policy.rs](../core/server/src/page_policy.rs). The shell draws each guest
frame inside the document the server serves at `/.guest`, because a guest
embedded directly would run under the shell's policy, which refuses its script.
A proxy in front of the server must pass `/.guest` through and keep the
`Content-Security-Policy` header of both documents. The
[entry test](test/row-entry.test.ts) injects scripts into the page, and the host
browser test draws a guest in the shell.

A host that serves the build from its own origin imports the build's main
module, which starts the shell only on the shell's own page.
`DeviceIdentity.request` makes the page's key and returns a promise of a
request, which accepts the `represents` statement the host has signed for the
key. The statement names the server's identity and opens a session on that
server alone. Its scope is every space and verb with the `owner` role and no
further delegation, unless the host states another scope to `accept`. Where the
request has a `longestLifetimeMs`, the browser cannot hold the key, and `accept`
refuses a statement or a renewal that lasts longer. `mountAddress` draws an
address in an element of the host's document. The server lists the host's origin
in `host_origins`. Any script of that origin can sign with the device's key, and
in a browser whose key store has no ML-DSA-65 it can also copy the key, so the
host serves nothing untrusted from it. `mountAddress` embeds a guest frame in
the host's page directly, so the host sets its own policy, which the guest also
runs under. State `frame-src 'none'`, and admit inline scripts: a `script-src`,
or a `default-src` where the policy has no `script-src`, otherwise refuses the
guest's script. The [host browser test](test/row-host-browser.test.ts) runs a
host page on another origin than the server.

`mountAddress` shows the reason for a refused action at the top of the host's
window, or in the open modal dialog, popover or fullscreen element that holds
the view. A host that keeps a bar at the top of its page sets
`scroll-padding-top` on its root element to the bar's height, and the message
starts below the bar. A `transform`, `filter` or `contain` on the host's `body`
makes the message scroll with the page.
