# Linked home profiles

Each development viewer has a private home space derived from their principal.
Save a display name there to use it in FabriChat and Lunch Poll. Both patterns
read the home root's `profile` output. A standalone installer can bind the input
explicitly. The issuer identifies the author even when two people choose the
same name. Messages and roster entries keep the name used at creation.

Run the two-viewer Chrome check from the repository root. It uses a temporary
directory and an available loopback port.

```sh
deno run -A --frozen runtime/row-client/integration/profile-smoke.ts
```

For an interactive demo, build into a fresh directory and start the shell on
port 8090. This includes the conversation fixtures and live attachments.

```sh
out=$(mktemp -d)
deno run -A --frozen runtime/row-client/integration/profile-smoke.ts --build "$out"
deno run -A --frozen runtime/row-client/scripts/space-demo.ts \
  --space demo --cache-assets --home-root "$out/profile" \
  --fixture room --fixture poll room="$out/room" poll="$out/poll"
```

Open `http://127.0.0.1:8090/home?viewer=0` and save Alice. Use `/home?viewer=1`
for Bob. Open `/demo/room` or `/demo/poll` with the same viewer query. The index
at `/` links to all three pages. Each launch creates new development signers,
homes and fixture databases. Remove the build directory after stopping the
shell.
