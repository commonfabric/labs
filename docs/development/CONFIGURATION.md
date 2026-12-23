# Configuration reference

## CLI and server

Use `bin/cf which` to identify the checkout. `CF_LABS_ROOT` selects an
explicit checkout. The [local server](LOCAL_DEV_SERVERS.md) defaults to
`.cf/dev` and `~/.cf/dev.key`. Set `CF_SERVER` and `CF_KEY_FILE` for the
signed client. Run `bin/cf identity` to check the selected principal.

`cf serve DIR` reads `DIR/server.json`. See [server settings](../../runtime/core/server/README.md#server-settings)
for listeners, storage and deployment settings and
[connector bindings](cf.md#bind-a-space-to-a-connector) for destinations,
credentials and timeouts. Keep credentials outside browser assets.

## Agents and tests

- [Harness configuration](../../runtime/core/harness/cf-harness/README.md)
  covers the harness home. `bin/cf dev --agent` writes the Fabric
  provider entry for a local session.
- [UI tests](UI_TESTING.md#environment-variables) use a dedicated loopback
  origin. Set `CF_INTEGRATION_ENGINE=row` for a direct harness run.
- [Test records](test-records.md#the-environment-surface) lists reporting
  settings. [Testing](TESTING.md) describes shuffle seeds and filters.
- [Experimental options](EXPERIMENTAL_OPTIONS.md) records rollout flags.
