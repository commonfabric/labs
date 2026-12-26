/** What the counter bell receives from the shop. */
export interface BellContract {
  inputs: {
    /** The message to read aloud, or nothing for a bell. */
    text: string;

    /** Grows by one with each new customer. The bell rings when it does. */
    customers: number;
  };
}
