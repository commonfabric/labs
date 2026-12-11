import {
  handler,
  pattern,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  effectRecord,
  type RecordEffectView,
  require,
  scheduleTypedLoopback,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

interface ProductIdea {
  name: string;
  description: string;
  price: number;
}

interface Prompt {
  userInput: string;
}

interface Output {
  initialPrompt: string;
  generate: Verb<Prompt>;
  [UI]: unknown;
}

const generate = handler<Prompt, Record<never, never>>((event) => {
  const prompt = event.userInput.trim();
  require(prompt !== "");
  scheduleTypedLoopback<ProductIdea>(prompt);
});

export default pattern<Record<never, never>, Output>(() => ({
  initialPrompt: "a self-watering plant pot",
  generate: generate({}),
  [UI]: template((
    view: { initialPrompt: string },
    verbs: { generate: Verb<Prompt> },
  ) => (
    <section>
      <h2>GenerateObject Error Handling Test</h2>
      <form data-retain-input="" onSubmit={submit(verbs.generate)}>
        <label>
          Product idea prompt
          <input name="userInput" required value={view.initialPrompt} />
        </label>
        <button type="submit">Generate</button>
      </form>
      <h3>Result (with proper error handling)</h3>
      {effectRecord(
        verbs.generate,
        (idea: RecordEffectView<ProductIdea>) => (
          <section aria-label="Product idea result" role="status">
            {idea.pending && <p>Generating...</p>}
            {idea.error && <p>Error: The model is unavailable.</p>}
            {idea.ready && (
              <div>
                <h3>{idea.value?.name}</h3>
                <p>{idea.value?.description}</p>
                <p>Price: ${idea.value?.price}</p>
              </div>
            )}
            <p>pending: {idea.pending ? "true" : "false"}</p>
            <p>result: {idea.ready ? "present" : "null"}</p>
          </section>
        ),
      )}
    </section>
  )),
}));
