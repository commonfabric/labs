/** Questions that need no model, each with a tip, for four kinds of talks. */

export type Kind = "job" | "exam" | "landlord" | "other";

/** A question of the list, and what helps to answer it. */
export type Starter = { question: string; tip: string };

/** What a kind is called on its button. */
export function kindName(kind: Kind): string {
  switch (kind) {
    case "job":
      return "Job interview";
    case "exam":
      return "Oral exam";
    case "landlord":
      return "Talk with the landlord";
    case "other":
      return "Something else";
  }
}

/** An example of a round, and what somebody could enter as the subject. */
export type Sample = {
  about: string;
  question: string;
  answer: string;
  feedback: string;
};

export function sampleOf(kind: Kind): Sample {
  switch (kind) {
    case "job":
      return {
        about: "Front desk of a small hotel, evening shifts",
        question: "What are you not good at yet?",
        answer:
          "I say yes too quickly, and then I have too much to do. Since last spring I write everything down first and answer the next morning.",
        feedback:
          "You named something real, and you showed what you do about it. Next time, add one case in which this helped.",
      };
    case "exam":
      return {
        about: "Biology, photosynthesis and cell division",
        question: "What do people often get wrong about it?",
        answer:
          "Many think that a tree takes its weight from the soil. Most of it comes from the air and from water.",
        feedback:
          "You began with the mistake and corrected it in one sentence. Next time, say how somebody found this out.",
      };
    case "landlord":
      return {
        about: "The heating has been broken for two weeks",
        question: "Why did you not tell me earlier?",
        answer:
          "I wrote to you on the first day, and again a week later. I have both messages here.",
        feedback:
          "You stayed calm and named two dates. Next time, say right after this what you want to happen now.",
      };
    case "other":
      return {
        about: "Ask my team for quieter mornings",
        question: "And if I do not agree?",
        answer:
          "Then let us try it for two weeks, only until ten, and talk about it again.",
        feedback:
          "You offered a small step that has an end. Next time, say first what the quiet hours are for.",
      };
  }
}

/** The list for one kind, in the order in which it is asked. */
export function startersOf(kind: Kind): Starter[] {
  switch (kind) {
    case "job":
      return [
        {
          question: "Tell me about yourself.",
          tip:
            "One minute: what you do now, what you did before, why this job.",
        },
        {
          question: "Why do you want to work here?",
          tip: "Name one thing about this place that you looked up.",
        },
        {
          question: "Tell me about a problem at work that you solved.",
          tip: "Say what was wrong, what you did, and how it ended.",
        },
        {
          question: "What are you not good at yet?",
          tip: "Name something real, and what you do about it.",
        },
        {
          question: "Tell me about a disagreement with somebody at work.",
          tip: "Say what the other person wanted, too.",
        },
        {
          question: "What salary do you expect?",
          tip: "Have a number ready, and one reason for it.",
        },
        {
          question: "What questions do you have for us?",
          tip: "Prepare two. Ask about the first month, for example.",
        },
      ];
    case "exam":
      return [
        {
          question: "What is your subject about, in three sentences?",
          tip: "Begin with the sentence that a friend would understand.",
        },
        {
          question: "Explain the most important term of your subject.",
          tip: "A definition first, and then one example.",
        },
        {
          question: "Give an example from everyday life.",
          tip: "Say which part of the example shows which part of the theory.",
        },
        {
          question: "What do people often get wrong about it?",
          tip: "Say the mistake, and how one can tell that it is one.",
        },
        {
          question: "How do we know that this is true?",
          tip: "Name an experiment, a source or a proof.",
        },
        {
          question: "Compare two ideas from your subject.",
          tip: "One thing that is the same, and one that is different.",
        },
        {
          question: "Which part is the hardest for you, and why?",
          tip: "If you do not know an answer, say how you would find it.",
        },
      ];
    case "landlord":
      return [
        {
          question: "What is this about?",
          tip: "One sentence with the facts. Since when, and where.",
        },
        {
          question: "What exactly do you want me to do, and by when?",
          tip: "Name one action and one date.",
        },
        {
          question: "Why did you not tell me earlier?",
          tip: "Say when you wrote or called, and stay calm.",
        },
        {
          question: "How do I know that it was not your fault?",
          tip: "Say what you saw. Offer photos or a visit.",
        },
        {
          question: "That is expensive. Can it not wait?",
          tip: "Say what happens if it waits.",
        },
        {
          question: "What will you do if I say no?",
          tip: "Know your next step before the talk. Do not threaten.",
        },
        {
          question: "Can we settle this today?",
          tip: "Repeat what you agreed on, and offer to send it in writing.",
        },
      ];
    case "other":
      return [
        {
          question: "What do you want to talk about?",
          tip: "One sentence, without the history of it.",
        },
        {
          question: "What would a good result look like?",
          tip: "Something that one could see or count.",
        },
        {
          question: "Why does this matter to you?",
          tip: "One reason is stronger than four.",
        },
        {
          question: "What do you think that I want?",
          tip: "Say it so that the other person would agree.",
        },
        {
          question: "And if I do not agree?",
          tip: "Have a smaller step ready.",
        },
        {
          question: "What should happen next?",
          tip: "Name who does what, and when.",
        },
      ];
  }
}

/** The question at a place in the list. */
export function starterAt(kind: Kind, place: number): string {
  return startersOf(kind)[place]?.question ?? "";
}

/** The tip for a question, or "" if the question is not from the list. */
export function tipFor(kind: Kind, question: string): string {
  return startersOf(kind).find((one) => one.question === question)?.tip ?? "";
}

/**
 * Finds the question of the list that comes after another one and was not asked
 * yet. When all were asked, the list goes round.
 */
export function starterAfter(
  kind: Kind,
  asked: string[],
  question: string,
): string {
  const list = startersOf(kind).map((one) => one.question);
  const from = list.indexOf(question) + 1;
  const turned = [...list.slice(from), ...list.slice(0, from)];
  return turned.find((one) => one !== question && !asked.includes(one)) ??
    turned[0] ?? "";
}
