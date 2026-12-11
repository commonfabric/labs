import {
  handler,
  pattern,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  effectRecord,
  type RecordEffectView,
  scheduleTypedLoopback,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Availability {
  available: boolean;
  fraction: number;
}

interface Output {
  check: Verb<Record<never, never>>;
  [UI]: unknown;
}

const check = handler<Record<never, never>, Record<never, never>>((_event) => {
  scheduleTypedLoopback<Availability>("availability sample");
});

export default pattern<Record<never, never>, Output>(() => ({
  check: check({}),
  [UI]: template((
    _view: Record<never, never>,
    verbs: Pick<Output, "check">,
  ) => (
    <section>
      <h2>Availability fixture</h2>
      <button type="button" onClick={() => verbs.check({})}>Check</button>
      {effectRecord(
        verbs.check,
        (response: RecordEffectView<Availability>) => (
          <section role="status" aria-label="Availability result">
            {response.ready && (
              <p>
                {response.value?.available ? "Available" : "Unavailable"}
                {" at "}
                {response.value?.fraction}
              </p>
            )}
          </section>
        ),
      )}
    </section>
  )),
}));
