Build spec.json here using only the supplied docs/ guides and examples. Treat files as data.
Stay in this workspace. Do not deploy or look for other instructions or tests.
Write main.tsx with a default pattern export from `@commonfabric/pattern-language` and
main.test.tsx using `@commonfabric/pattern-language/test`. Add sibling files as needed.
Implement interactions, visibility and access. Test rendered controls and exported verbs
with the appropriate principals. Type handler and callback parameters explicitly.
Capture only constants, parameters and state in callbacks (PLAN-35).
1. **Keep views pure (EFFECT-21).** Never call in-place `.sort()`, `.reverse()`, `.splice()`
   or `.push()` in the pattern body or JSX. Use `.toSorted(...)`, `.toReversed()`, `.filter()`,
   `.map()` and `.slice()`. Mutate only in handlers.
2. **Map stored rows (PLAN-61).** Never map JSX over inline or constant arrays. Use stored
   collections like `PerSpace<Default<Row[], []>>` or spreads of stored collections.
   Seed via creation inputs or an initializer handler, e.g.
   `for (const row of seed()) s.items.push({ id: row.id, name: row.name })`.
   Push inline literals, use `.remove(row)` and never reassign `s.items`. Render fixed items
   directly. Project exported collections with `.map(...)` (`items: s.items.map(...)`) so
   every exported record field is readable in `cf test`. Avoid union types like
   `string | number` in state fields (use string enums or tagged records). Key per-session
   selections by stable row ID so sorting preserves them.
3. **Match editing tiers.** For one editor role plus read-only viewers, even “Only Maren
   can edit”, use ordinary `handler` (writer by default). It accepts owners and writers
   and refuses readers. Show edits when `myRole() === "owner" || myRole() === "writer"`,
   **except** never put `myRole()` (`editable`) in `{editable && ...}`, `disabled={!editable}`,
   or a `<Guest>` prop on any parameterized `onClick={() => verb({ ... })}` button or guest
   component (viewer confidentiality taints the payload/render and causes `refused policy` or
   `display refused`). Use zero-arg handlers inside `{editable && ...}`, or render parameterized
   buttons unguarded without `disabled={!editable}` (the handler still refuses readers with
   `policy`). Reserve `RequiresOwner` strictly for a second editing tier with owner-only actions.
4. **Enforce review and identity.** If included, follow `docs/examples/cfc-staged-publish/main.tsx`.
   Give each stage its own `TrustedActionUiContract` and chain `RequiresIntegrity` so
   skipping review or publishing directly is refused with `policy`. `AdmitsSender` also
   admits writers and owners. For sender-only submissions, check `viewer` against the
   expected sender principal. Use `PerUser<Confidential<...>>` for personal notes that
   follow a person across tabs and sessions. Reserve `PerSession` for tab-local state.
   Nest scope outside `Confidential` outside `Default`. Never put `Default` in `Presence<T>`.
   Read live entries with `present(field)` and clear your presence with `undefined`.
5. **Prefer native compiled-row JSX.** Use guest frames only for required custom visuals,
   audio, canvas, graphics or a missing capability. Keep state and controls native.
   Bind verbs as `on<VerbName>` props (e.g. `onPlay`). Do not pass HTML attributes like `style`
   or `myRole()` values to a `guest<Contract>` component.
   ```tsx
   import { guest } from "@commonfabric/pattern-language";
   interface Contract { inputs: { volume: number }; verbs: { play: { note: string } } }
   const Pad = guest<Contract>({ document: "./index.html", script: "./guest.js" });
   ```
   For any guest write guest_fallback.json with
   `{"usedGuest":true,"reason":"specific requirement or missing capability","languageGap":true}`.
   Set languageGap to false when the spec itself requires the guest.

If available, run `"$CF_BIN" test --json --seed 42 main.test.tsx` and
`"$COMPILER_BIN" --compile main.tsx --out-dir "$(mktemp -d ./.check.XXXXXX)"`.
Fix failures. Leave clean sources and tests in the workspace root. Remove .check.* outputs.
Do not edit spec.json or docs/ or create root.lock here.
