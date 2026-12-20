---
status: historical
created: 2026-01-13
archived: 2026-12-19
reason: "Superseded by the compiled row runtime and its authoring tools."
---

Simple patterns appear very similar to most popular UI frameworks.

Two-way bindings can be declared (for compatible components) with a `$` prefix on their properties. Here is a list with bidirectional binding and inline handlers:

```tsx
import { Default, NAME, pattern, UI, Writable, equals } from "commonfabric";

interface Item {
  title: string;
  done: boolean | Default<false>;
}

interface Input {
  items: Writable<Item[]>;
}

export default pattern<Input, Input>(({ items }) => ({
  [NAME]: "Shopping List",
  [UI]: (
    <div>
      {items.map((item) => (
        <div>
          <cf-checkbox $checked={item.done}>
            <span style={item.done ? { textDecoration: "line-through" } : {}}>
              {item.title}
            </span>
          </cf-checkbox>
          <cf-button onClick={() => {
            const current = items.get();
            const index = current.findIndex((el) => equals(item, el));
            if (index >= 0) items.set(current.toSpliced(index, 1));
          }}>×</cf-button>
        </div>
      ))}
      <cf-message-input
        placeholder="Add item..."
        oncf-send={(e: { detail: { message: string } }) => {
          const text = e.detail.message?.trim();
          if (text) items.push({ title: text, done: false });
        }}
      />
    </div>
  ),
  items,
}));
```

**Key points:**
- `$checked` automatically syncs - no handler needed
- if a control is already bound to a cell, usually via `$value` or
  `$checked`, do not add a change handler that merely writes the same value
  back into that same cell
- Inline handlers for add/remove operations
- **Uses `equals()` for item identity**
- Ternary in `style` attribute works fine
- Type inference works in `.map()` - no annotations needed

Use change handlers on cell-bound controls only when they update dependent state
or perform another side effect.
