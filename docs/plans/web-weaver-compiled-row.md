# Web Weaver on the compiled-row runtime

**Status** — Both local routes work in Chrome. The guest profile and
shared editing checks are next. Track the contract in [top/4790](http://top/4790)
and [SHARE-26 through SHARE-29](../specs/compiled-row-runtime/23-sharing-and-invitations.md).
Update each checkbox with a link to the change or test that verifies it.

## First usable flow

A person without Weaver follows an invitation on fbrc.social in a fresh browser,
chooses a name, previews the invitation and joins. The owner sees that name in
the Loom. Both people can edit a note, and the guest can reopen it after a
reload. A space link alone never grants access.

## Local checks

Use separate loopback origins for the row server and the browser host. List the
host in `host_origins`. Use disposable identities and a single-use invitation.
The [host tests](../../runtime/shell/test/row-host-browser.test.ts) and
[shell tests](../../runtime/shell/test/row-entry.test.ts) exercise Labs. Repeat
these checks in Web Weaver before marking the port ready.

- [x] Chrome can mount a compiled pattern on a separate origin and recover from
      a restart. A temporary host also opened `/space?address=<address>`.
- [x] The Labs shell can preview and redeem a fresh invitation with `instance`.
- [x] The [shell](../../runtime/shell/test/row-entry.test.ts) and
      [Web Weaver](../../runtime/shell/test/web-weaver.test.ts) use the
      [merged support for links without an instance](https://github.com/commonfabric/labs/pull/10782).
      A fresh join gets the instance from the authenticated preview. After a
      lost receipt, Home supplies it from the matching pending join. Ordinary
      resolution follows [ADDR-15](../specs/compiled-row-runtime/18-addresses.md).
- [ ] Verify preview and redemption on Watershed with a link without
      `instance`.

## Browser port

The [compiled browser host](../../runtime/shell/scripts/web-weaver.ts) lives
in Labs. It serves a separate origin and uses the
[Labs client](../specs/compiled-row-runtime/24-surfaces.md#web-weaver) for
sessions, rendering and policy enforcement. The
[standalone app](https://github.com/commonfabric/web-weaver) serves legacy links.

- [x] Serve the deployment's verified module, worker and Wasm core. Use the
      shell's delegated device sign-in and `mountAddress` to open the compiled
      Loom. The [Chrome test](../../runtime/shell/test/web-weaver.test.ts)
      checks the roster, a title edit and a reload without signing in again.
- [x] Accept `/space?address=<address>` with one canonical address and no
      fragment. The [Chrome test](../../runtime/shell/test/web-weaver.test.ts)
      checks a member and a nonmember on the same Loom. Reject unsupported
      authorities and extra or repeated parameters before sign-in.
- [x] Open the same Loom by its explicit instance address. The
      [Chrome test](../../runtime/shell/test/web-weaver.test.ts) blocks
      deployment discovery and checks that the connection failure differs
      from the missing or inaccessible space message.
- [x] Share [invitation preview and membership recording](../../runtime/shell/src/row/entry.ts)
      through the build's `invitationForMount` API.
- [x] Share [browser sign-out](../../runtime/lib-shell/src/row/sign-out.ts)
      between the shell and Web Weaver. Forget the device and clear invitation
      previews across tabs on the same origin. The
      [Chrome test](../../runtime/shell/test/web-weaver.test.ts) checks that
      another identity can open Members after an access refusal and that each
      origin keeps its own sign-in.
- [ ] Keep credentials, pending actions and recent spaces separate across
      accounts. Cover renewal and revocation. Track preview before identity
      setup in [top/4789](http://top/4789).
- [x] Handle `/join?address=<address>&invite=<id>[&instance=<instance>]#<secret>`
      with the [shell parser](../../runtime/shell/src/row/join-link.ts).
      [Chrome](../../runtime/shell/test/web-weaver.test.ts) checks both forms,
      URL cleanup and rejection before sign-in or discovery.
- [x] Preview before confirmation, preserve an invitation across reload during
      sign-in and clear it after cancellation or join. The
      [browser test](../../runtime/shell/test/web-weaver.test.ts) also drops
      the redemption receipt and verifies that resuming sends no second
      preview or redemption. [Storage tests](../../runtime/shell/test/row-shell.test.ts)
      cover the one-hour and preview expiry limits.
- [ ] Show the guest's profile on the compiled Loom roster. Test concurrent
      edits, read-only access, revocation, panel failures, styles, back
      navigation, updates with pending edits and mobile browsers.

## Cutover

- [ ] Exercise both links through
      [fbrc.social #10](https://github.com/commonfabric/fbrc.social/pull/10)
      with Web Weaver as its fixed browser destination. Test both invitation
      forms, cancellation, expiry, repeated visits and a browser without Weaver.
- [ ] Verify Watershed discovery, asset access and a signed WebSocket session
      from Web Weaver.
      [Infra #5377](https://github.com/commonfabric/infra/pull/5377) configures
      the wildcard. Discovery still returns 403 in the live check. Add Watershed
      to Web Weaver's supported hosts. Access remains tailnet-only.
- [ ] Confirm [native Weaver](https://github.com/commonfabric/weaver/pull/3161),
      Web Weaver and fbrc.social all handle the new links before
      [CFS starts issuing them](https://github.com/commonfabric/cfs/pull/13513).
      Coordinate the release order in [top/4481](http://top/4481).
- [ ] Keep legacy links working through the transition. At cutover, set
      `legacyLinks` to `expired` and tell recipients to request a new
      invitation. Retire the legacy client after verifying the browser flow on
      Watershed.
