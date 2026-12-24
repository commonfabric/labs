# Browser shell

Run `bin/cf dev` from the repository root to serve the application.
`deno task row-assets` builds the assets for the server. The entry point in
[src/row/entry.ts](src/row/entry.ts) starts the row shell. The
[browser test](test/row-shell-browser.test.ts) exercises device linking, an
action and a reload against a local server.

**Create New Identity** creates an unnamed profile in the shell and Web Weaver.
Save the recovery phrase for the identity. The profile delegates to the
identity, and the identity delegates to the device. The browser signs with the
device key. Other members see the profile identifier. Creating the profile
publishes no name and grants no access to the identity's Home.

Signing in again with the recovery phrase restores the same profile from Home.
Importing a key file or opening a key link signs in directly as that identity.
Existing identities without an automatic profile keep their original
memberships. Use **My Spaces** in the shell to switch the active profile.

If you reload while linking a device, Home may have recorded its delegation
before the browser received the receipt. When Home reports a duplicate ID, the
shell confirms registration only if Home lists the exact signed delegation and
shows that it has not been revoked.

Use the Common Fabric logo to open My Spaces, switch spaces, or create a space.
Select the title to return to the current space's root. Members, History and
Inspector stay in the header.

Open **My Spaces** and select **Sign out** under **Acting as** to forget the
device key in this browser. This signs out other shell tabs on the same origin,
clears the active persona and dismisses open invitations. A shared space link
keeps its address so you can sign in with another identity. A personal space
returns to the sign-in screen for the next person's Home.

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
new script from the build's files. The policy is in
[page_policy.rs](../core/server/src/page_policy.rs). The shell draws each guest
frame inside the document the server serves at `/.guest`, because a guest
embedded directly would run under the shell's policy, which refuses its script.
A proxy in front of the server must pass `/.guest` through and keep the
`Content-Security-Policy` header of both documents. The
[entry test](test/row-entry.test.ts) injects scripts into the page, and the host
browser test draws a guest in the shell.

A host that serves the build from its own origin imports the build's main
module, which starts the shell only on the shell's own page.
`DeviceIdentity.request` makes the page's key and accepts the `represents`
statement the host has signed for it, which names the server's identity and
opens a session on that server alone, and `mountAddress` draws an address in an
element of the host's document. The server lists the host's origin in
`host_origins`. The device's seed is in that origin's storage, so the host
serves nothing untrusted from it. `mountAddress` embeds a guest frame in the
host's page directly, so the host sets its own policy, which the guest also runs
under. State `frame-src 'none'`, and admit inline scripts: a `script-src`, or a
`default-src` where the policy has no `script-src`, otherwise refuses the
guest's script. The [host browser test](test/row-host-browser.test.ts) runs a
host page on another origin than the server.

Call `installBrowserSignOut` once per page with a callback that clears
tab-specific state. Bind the returned function to a trusted sign-out action.

## Local Web Weaver

[Web Weaver](scripts/web-weaver.ts) serves the browser client on its own
loopback origin. Start a disposable deployment with the host origin listed.

```sh
mkdir -p .cf
CF_HOST_ORIGINS='["http://127.0.0.1:8787"]' bin/cf dev --port 8790 \
  --dir .cf/weaver-local --key "$PWD/.cf/weaver-local.key"
```

In another terminal, use the deployment DID in `.cf/weaver-local/server.json` as
`SERVER_DID`.

```sh
deno run --frozen --allow-read --allow-net=127.0.0.1:8790,127.0.0.1:8787 \
  runtime/shell/scripts/web-weaver.ts http://127.0.0.1:8790 "$SERVER_DID"
```

The host verifies the signed inventory and each asset at startup. Restart it to
pick up a new build. Open `http://127.0.0.1:8787/space?address=` followed by the
URL-encoded address of a space on that deployment. Use the disposable key file
to link the browser. The address grants no access.

Select **Sign out** in the Web Weaver header to forget the device key in this
browser. Other open Web Weaver tabs on the same origin sign out too. The shell
on port 8790 keeps its own sign-in. A space prompts for an identity again.
Signing out during a preview clears the invitation from the tab. Reopen the
original invitation link to preview it again.

For a secret-bearing invitation the deployment must allow
`invitation_by_secret`. Open the invitation's `/join` path, query and fragment
on the Web Weaver origin. Leave the server in the address unchanged. The page
clears the URL and keeps the invitation in the tab through sign-in. Select
**Preview invitation** to check the issuer, note, role and expiry. **Join**
records the membership in Home and opens the space. **Cancel** removes the tab's
copy without redeeming. To finish recording an interrupted join, reopen the
invitation with the same identity and select **Resume join** after preview.

The [Chrome tests](test/web-weaver.test.ts) create temporary Looms and exercise
sign-in, editing, both invitation forms, reload, refusal and receipt loss.

```sh
deno test -A --frozen --shuffle=$(deno task -q test-seed) runtime/shell/test/web-weaver.test.ts
```
