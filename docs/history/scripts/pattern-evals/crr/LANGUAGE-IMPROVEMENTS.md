---
status: historical
created: 2026-12-19
archived: 2026-12-20
reason: "Pattern evaluation findings recorded before the runtime cutover."
---

# Compiled-Row Language, Compiler & Test-Runner Improvements Log

Evidence-backed candidates for language design changes, compiler diagnostics, and `cf test` improvements surfaced by the Pipeline 2 curriculum eval loop (`baseline-v1` through `iter-7` + `tier3-baseline` + `diverse-v1`, 340+ runs across Luna, Terra, Sol, and Astra).

Each item separates **what feels like it should work** (language/runtime ergonomics) from **prompt workarounds** we apply temporarily to keep measuring downstream tiers.

---

## 1. Language & Authoring Ergonomics (Feels Like It Should Just Work)

### L0. `myRole()` taints button elements (`{editable && ...}` and `disabled={!editable}`) and `<Guest>` props (`refused policy` / `display refused`) — **HIGHEST IMPACT**
- **What happens today:** Writing the exact idiomatic patterns recommended by `docs/common/patterns/compiled.md` and `base/pattern-language/README.md`:
  ```tsx
  const editable = myRole() === "owner" || myRole() === "writer";
  {editable && <button onClick={() => select({ id: row.id })}>Feature</button>}
  // OR EVEN:
  <button disabled={!editable} onClick={() => remove(s)({ id: item.id })}>Remove</button>
  ```
  compiles cleanly and passes `deno check`, yet **fails at runtime with `refused policy`** whenever a `writer` presses the button (while removing `{editable && ...}` or `disabled={!editable}` makes the exact same test pass 12/12!). Similarly, passing `editable={editable}` into a `guest<Contract>` prop causes **`display refused: Refused`** at render time!
- **Root cause (verified):** `myRole()` carries `Confidential(User(viewer))`. Using `editable` anywhere on a button's branch OR `disabled` prop propagates `User(viewer)` confidentiality onto the button's parameterized event payload, so writing `e.id` into a `PerSpace` or `PerSession` field fails CFC policy admission!
- **Empirical impact:** Caused **5/48 failures in `iter-2`**, **6/12 of Terra's failures in `iter-3`** (`t1-bookshop-catalog` 5/6, `t1-trail-checklist`, `t2-recipe-assistant` 11/12, `t2-studio-scopes` 11/12, `t2-clinic-secrecy` 16/18, `t2-sound-pad-guest` 6/7), **2/7 of Terra's docs-only failures in `iter-5`** (`t1-bookshop-catalog`, `t2-choir-roles`), Sol's `t1-trail-checklist` `rehearsal_pack_button` in `iter-6`, the ONLY 2 remaining failures in `iter-7-verify` (`terra-t2-event-composer` Save changes + `terra-t2-bulletin-review`), and Terra's `PerSession` filter buttons on `diverse-v1/d5-meal-shopping`. Implementor branch `w107e-l0-myrole-lang125` is now underway!
- **Suggested improvement:** `myRole()` used for UI gating (`{editable && ...}` or `disabled={!editable}`) should not taint literal/public row-field payloads of user-initiated button clicks (the user gesture itself is authorized by the handler's role check), or the compiler should diagnose this statically instead of failing silently at runtime with `Reason { class: Policy, detail: None }`.

### L1. Mapping JSX over constant/literal arrays (`{SEED_ITEMS.map(...)}`)
- **What happens today:** Writing `const books = [{ ... }, ...]; ... {books.map((b) => <div>{b.title}</div>)}` fails compilation at `main.tsx:1:1` (no source span) with `[PLAN-61] spread each keyed list input` (`runtime/core/compiler/src/lower/view/list.rs:1762`).
- **Empirical impact:** Caused **2 of Terra's 3 remaining compiler failures** in `iter-1` (`t1-bookshop-catalog`, `t2-clinic-secrecy`) across all 4 repair iterations (0% recovery; Terra literally tried `[...books]` to obey the message).
- **Suggested improvement:** Allow mapping JSX over constant/static arrays (or derived arrays whose elements have deterministic keys/indices), and at minimum attach a real source span and clear explanation when a keyed list input is unsupported.

### L2. Non-empty default arrays on collections (`Default<Row[], [{ ... }]>`)
- **What happens today:** Declaring a seeded collection as `items: PerSpace<Default<Item[], [{ ... }]>>` fails with `[Type error] write a literal default or []`.
- **Empirical impact:** Hit repeatedly by Luna and Terra on every seeded spec (`t1-bookshop-catalog`, `t2-choir-roles`, `t2-inventory-evolution`, `t2-recipe-assistant`). Forces authors to add boilerplate "Open shelf" initializer buttons or duplicate seed arrays in views just to follow Common Fabric's "arrives with content" principle. **Post-PR `#10656` verification (`row-refs-verify/`) also proved `L2` is the primary remaining driver of synthetic row IDs**: on unseeded `t2-clinic-secrecy`, Astra immediately dropped to **0 synthetic IDs** using `Prep.lesson: Lesson`, `Flag.lesson: Lesson`, and `editing: PerSession<Confidential<Lesson | undefined, Private>>`, whereas on seeded `d2-fair-share`, `d6-cursor-board`, and `t3-allergy-potluck` Astra had to synthesize constant `originals()`/`initial` arrays overlaid with `s.changes`/`s.openingVoids`, which cannot carry stored row references or `conn.rowId(row)` handles because the starting items are not stored rows.
- **Suggested improvement:** Support constant-row array literals in `Default<Row[], [...]>` (seeding initial rows on instance creation).

### L3. Variable row literals in `.push(row)` (`PLAN-61: append a row literal`)
- **What happens today:** `const next = { title, done: false }; s.items.push(next)` is rejected by `PLAN-61: append a row literal`, while inlining `s.items.push({ title, done: false })` succeeds.
- **Empirical impact:** Hit **10+ times** across Luna and Terra in `baseline-v1` and `iter-1` (though models do recover 100% once given the diagnostic).
- **Suggested improvement:** Lower a single-use local `const` object literal passed to `.push(row)` identically to an inline literal.

### L4. Pure-local `.sort()` / `.reverse()` on a freshly `.slice()`d array in views (or clear diagnostic)
- **What happens today:** `const matches = books.filter(...).slice(); matches.sort(...)` fails with `[EFFECT-21] D14 requires a repeatable sink that permits demand. Issue mutating effects from a handler.` (`runtime/core/compiler/src/types/calls.rs:406`), often attributed to the downstream JSX `.map()` line rather than `.sort()`.
- **Empirical impact:** **0% recovery on Luna** across 4 repair iterations on 3 specs (`t1-bookshop-catalog`, `t2-inventory-evolution`, `t2-recipe-assistant`; 14 total `EFFECT-21` diagnostics in `iter-1`).
- **Suggested improvement:** Either permit mutating an unaliased local array created inside the view, or emit a dedicated diagnostic at the `.sort()`/`.reverse()`/`.splice()` span suggesting `.toSorted()` / `.toReversed()`.

### L5. Capturing read-only local `const` scalars in callbacks (`PLAN-35`)
- **What happens today:** Capturing a computed `const` scalar inside a filter/map/handler callback fails with `[PLAN-35] use a constant scalar capture`.
- **Empirical impact:** Hit by both Luna (`t1-greenhouse-tally`) and Terra (`t1-bookshop-catalog`).
- **Suggested improvement:** Allow capturing immutable local scalar bindings in derived closures, or point the diagnostic span at the exact captured identifier with a concrete rewrite hint.

### L6. Opaque `PLAN-61: expected a list pipeline` on nested `.map()` over stored-row arrays
- **What happens today:** Nesting `h.days.map(...)` (where `days: boolean[]` is an array field on a stored row) inside `s.habits.filter(...).map((h) => ...)` emits `PLAN-61: expected a list pipeline` on the outer line with no hint about which `.map()` failed.
- **Empirical impact:** 0% recovery across 4 repair iterations on `diverse-v1/terra-minimal/d4-habit-streaks`.

### L7. Native range input `min` bounds (`languageGap: true`)
- **What happens today:** Native `<input type="range" min={...} />` rejected `min` bounds in `tier3-baseline/astra/t3-night-sky` (flagged by builder's `languageGap: true` guest telemetry).

---

## 2. Compiler Diagnostics & Type Checking

### C5. `D16: nesting limit exceeded` (`markers > 2048`) on large single-file `.tsx` patterns
- **What happens today:** `limits::too_deep` caps total punctuation characters per `.tsx` module at `2048` (`runtime/core/compiler/src/limits.rs:173`), which Terra hit in `sweep-17f6/terra-diverse-minimal/d5-meal-shopping` (`main.tsx:92:280`) — the ONLY unrecovered compiler failure across Terra's 8 Diverse-8 runs.
- **Suggested improvement:** Either raise/decouple the total-punctuation counter from `nesting limit exceeded` (or emit a distinct message telling authors to split large modules or keep helper logic in sibling `.ts` files).

### C1. Missing source spans (`main.tsx:1:1`) and raw Rust `Debug` types on `PLAN-61`
- **Locations:**
  - `runtime/core/compiler/src/lower/view/list.rs:1762` (`"spread each keyed list input"`, `1:1`)
  - `runtime/core/compiler/src/lower/data.rs:183` (`"incompatible values Array { element: TypeId(2) } and Array { element: TypeId(27) }"`, `1:1`)
- **Empirical impact:** Accounted for **100% (3/3)** of Terra's unrecovered compiler failures in `iter-1` (`t1-bookshop-catalog`, `t2-clinic-secrecy`, `t2-event-composer`).
- **Suggested improvement:** Attach exact expression spans and format user-level type names instead of `TypeId(N)`.

### C2. Fold `@commonfabric/pattern-language` TypeScript authoring checks into `commonfabric-compiler`
- **Status:** Currently `deno check` (`checkRowTypes`) runs separately from `commonfabric-compiler`, which previously allowed drift (e.g., `Control.textContent` before `ecafe51512`). Moving full authoring type checks into the Rust compiler removes the Deno dependency on pattern code.

---

## 3. Native `cf test` Expressiveness (`pattern_test`)

### T1c. `cf test` rejects exported collections whose rows contain a nested row-reference field (`unsupported export Record(...)`)
- **What happens today:** Exporting a collection whose row contains a foreign-key row reference (`interface Note { habit: Habit; note: string; target: number }` where `Habit` has `days: boolean[]`) causes `cf test` to fail every `.sees(log.notes, ...)` assertion with `unsupported export Record({"days": Array(Bool), "name": String})`.
- **Empirical impact:** Caused **all 9/9 eval failures** (`goal_fail` + `secrecy_fail`) on `sweep-17f6/terra-diverse-minimal/d4-habit-streaks` — even though Terra used our recommended first-class row-reference foreign key!

### T2. Rendered order & plain-text observations (`unverified_native_assertion`)
- **What happens today:** Independent evaluators flagged `unverified_native_assertion` when verifying relative visual order of rendered buttons/rows or plain paragraph copy without ARIA roles, and `cf test` `.returns(...)` only compares `undefined` (not returned `Opened<T>` row references in `t2-event-composer`).
- **Suggested improvement:** Consider adding order-aware rendered control queries and `Opened<T>` row-reference return assertions in `@commonfabric/pattern-language/test`.

---

## 4. Resolved Items (Verified in `iter-1` – `iter-7`)
- ~~`Control.textContent` missing from `base/pattern-language/src/test.ts`~~ — **Fixed in `ecafe51512`** (`typecheck` jumped from `17/48` → `45/47`, `100%` across Terra/Sol/Astra).
- ~~Cross-principal `Presence` not relayed in `cf test`~~ — **Fixed in `ecafe51512`** (`t2-studio-scopes` jumped to 100% native pass on Sol & Astra).
- ~~Input-bound `UserRole` unresolved in `cf test`~~ — **Fixed in `ecafe51512`** (`t2-clinic-secrecy` jumped from `0/16` → `14/16` with `0` secrecy failures on Astra).
- ~~`RequiresOwner` vs default `writer` contradiction & editing-tier clarity~~ — **Fixed in PR `#10627` (`2311ec3b14`) & PR `#10640` (`149e3bc1cd`)**; verified in `iter-7-verify`: `RequiresOwner` misuse dropped to **0/8** across Terra/Sol/Astra (`6/8` flipped to 1st-shot 100% native OK!).
- ~~`C1` missing source spans / raw `TypeId(N)` on `PLAN-61` and `EFFECT-21` view-mutation message~~ — **Fixed in `47fb5f895b`** (`w107d-compiler-diagnostics`).
- ~~Durable Bucket #1 authoring guidance + runnable `guest<Contract>` example~~ — **Landed in PR `#10625` (`66f0b51440`)**; verified in `diverse-v1` that minimal 20-line `prompt.md` + 3 docs alone (`--examples none`!) achieves **7/8 (87.5%) native OK** on brand-new diverse patterns!
- ~~`T1` + `T1b` direct export of stored record collections, `RowRef`, and `Optional<RowRef>`~~ — **Fixed in `w107d-pattern-eval-ergonomics` (`1a3069d93c` + `9eab18f855`/`b5027407d8`)**; verified **0/8** `unsupported export Record` hits in `iter-7-verify` (including `Optional<RowRef>` `spotlight`!).
- ~~Guest verb `GuestRowHandle` (`conn.rowId(row)`) end-to-end binding + first-class row-reference docs & `patterns/examples/guest-list/`~~ — **Landed in PR `#10656` (`a64049a465`)**; verified in `row-refs-verify/` (`4/4` passed on Astra; unseeded `t2-clinic-secrecy` dropped from 5–6 synthetic IDs to **0** using pure `lesson: Lesson` foreign keys and `PerSession<Confidential<Lesson | undefined, Private>>` selection; remaining synthetic keys on seeded specs are driven by `L2`).
- ~~`L0` `myRole()` tainting parameterized buttons / `<Guest>` props~~ — **Fixed in `4b0fc2f8e7`**; verified in `sweep-17f6`: Terra Diverse-8 jumped **`2/8` → `7/8` (87.5%)** with **0 `L0` refusals**; Astra Diverse-8 hit **8/8 (100%) 1st-shot, 103/103 eval tests**.
- ~~Shell & `RowCFIframe` CSS (`300×150` bordered guest box, collapsed `.row-shell` main height)~~ — **Fixed in PR `#10665` (`58411d0d2e`) + PR `#10666` (`6ba1ed8377`)**; verified via real Chrome layout tests and visual gallery (`t3-garden-birds` 5/5 craft, `d5-meal-shopping` 4/5 shareability, `d8-reward-wheel` 4/5 craft).
- ~~`C3` `PLAN-7: Invalid(ViewType)` on `present(...).map(...)` passed to `<Guest>`~~ — **Fixed in `92d1a1c6d1`** ("Report LANG-132 at presence exports while preserving guest projections").
- ~~`C4` `guest({ script: "./guest.js" })` silently accepting unbundled ESM `import`/`export`, TS, or unsafe inline markers~~ — **Fixed in PR `#10668` (`66437ffd67`)** (`PLAN-104` classic-script validation + linear-time ASI-aware `check_guest_nesting` + `<!--`/NUL guard + work-budget propagation).
- ~~Embedded `cf-iframe` explicit `height` / `aspect-ratio` wrappers ignored by shell `min-height` floor~~ — **Fixed in PR `#10673` (`8b7c668dbb`)** (`data-cf-sized` parsed marker in `runtime/client/src/render/css.ts` + column-flex preservation in `runtime/shell/src/row/navigation.ts`).
