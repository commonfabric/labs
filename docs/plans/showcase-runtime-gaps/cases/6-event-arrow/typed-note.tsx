/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
/**
 * `notes` takes only what the person sends with the form "Room". The form's handler is bound directly. `saved` is not
 * disclosed, so the form may not send it.
 */
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type TrustedActionWrite,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  title: Default<string, "Garden room">;
  saved: Default<string, "Text from the view">;
  notes: TrustedActionWrite<{ text: string }[], typeof add, "Send", "Room">;
}

const add = handler<{ message: string }, State>(({ message }, s) => {
  s.notes.push({ text: message });
});

export default pattern((s: PatternState<State>) => {
  const send = add(s);
  return {
    count: s.notes.length,
    [UI]: (
      <div>
        <strong>{s.title}</strong>
        <cf-message-input
          aria-label="Note"
          data-ui-pattern="Room"
          data-ui-event-integrity="Room"
          data-ui-action="Send"
          discloses={[s.title]}
          oncf-send={send}
        />
        {s.notes.map((n) => <p>{n.text}</p>)}
      </div>
    ),
  };
});
