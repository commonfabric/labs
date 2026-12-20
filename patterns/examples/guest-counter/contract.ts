/** The sandbox can display the shared count and request an increment. */
export interface CounterContract {
  /** Values the pattern sends to the guest. */
  inputs: { count: number };

  /** Events the guest can send back to the pattern. */
  verbs: { increment: { by: number } };
}
