// TypeScript checks for native data outputs alongside JSX presentations.
// The compiler exercises both keys in its lowering tests.
import {
  type InstanceRef,
  pattern,
  type PatternState,
  UI,
  UIterminal,
} from "@commonfabric/pattern-language";

pattern((s: PatternState<{ count: number }>) => ({
  [UI]: <div />,
  [UI.terminal]: <span />,
  [UIterminal]: { count: s.count },
}));

pattern(({ page }: PatternState<{ page: InstanceRef<{ name: string }> }>) => ({
  [UI]: page,
  [UIterminal]: (view: { name: string }) => ({ text: view.name }),
}));

// @ts-expect-error A native data output does not change the JSX contract.
pattern(() => ({ [UIterminal]: { count: 3 }, [UI.terminal]: 42 }));
// @ts-expect-error An unrelated string is still rejected as a computed view.
pattern(() => ({ [UIterminal]: { count: 3 }, [UI.kiosk]: "invalid" }));
