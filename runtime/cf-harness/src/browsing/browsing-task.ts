/**
 * The rule that decides, before a run's first model turn, whether it browses.
 * It reads the person's words and nothing else of theirs: whether a run
 * browses shows in the sites it visits. It is strict, and apart from the rules
 * that pick a run's orientation: a run that browses sends its words to sites,
 * so the words must ask for the web, and must not need, or tell of, what is
 * the person's own. Words that hold a payment card number never browse, since
 * a research agent could enter them on any site.
 */

/** What one says before a request. */
const LEAD_IN = String
  .raw`^(?:(?:please|now|then|ok|okay|and|hey|hi|hello|let's|claude)[,!\s]+|(?:can|could|would|will) (?:we|you)\s+|(?:i|we)(?: want| need| would like|'d like) (?:you )?to\s+|help me (?:to )?|go (?:ahead )?and\s+)*`;

/** A request, opening a task, for something a person does on a website. */
const WEB_REQUEST = new RegExp(
  String
    .raw`${LEAD_IN}(?:buy(?!\s+time\b)|purchase(?!\s+(?:order|price)\b)|reserve(?!\s+(?:judge?ment|the right)\b)|rent|subscribe to|sign (?:me )?up (?:for|to)|browse|make a (?:booking|reservation)|find (?:me )?(?:a|the) (?:\w+ )?(?:flights?|hotels?)|book(?!\s+(?:club|report|review|time)\b)|order(?!\s+(?:form|number|of)\b|.*\b(?:alphabetical|by (?:amount|date|name|price|size)|chronological|in order)))\s`,
);

/** Words that ask for the web, wherever they stand. */
const WEB_WORD =
  /\bonline\b|\b(?:browse|on|search) the (?:web|internet)\b|\b(?:at|browse|check|from|on|search|through|via|visit)\s+(?:(?:a|her|his|its|that|the|their|this)\s+)?(?:[\w'-]+\s+)?websites?\b/;

/** The names of sites the rule knows. */
const SITE =
  "(?:airbnb|amazon|costco|craigslist|doordash|ebay|etsy|eventbrite|expedia|facebook|fedex|github|google|grubhub|hulu|ikea|imdb|instacart|instagram|linkedin|lyft|netflix|ocado|opentable|paypal|pinterest|reddit|resy|spotify|ticketmaster|tiktok|tripadvisor|twitter|uber|venmo|walmart|wayfair|wikipedia|yelp|youtube|zappos|zillow)";

/**
 * An address, a domain, or the name of a site in the words that place work on
 * it: a company may be what a task is about.
 */
const NAMED_SITE = new RegExp(
  String
    .raw`\bhttps?:\/\/\S|(?<![@\w.-])(?:[a-z0-9-]+\.)+(?:ai|com|org|net|edu|gov|co\.uk)\b|^google\s|\b(?:browse|check|go to|(?:log|sign) ?in ?to|my|on|open|search|via|visit)\s+(?:my\s+|the\s+)?${SITE}\b`,
);

/**
 * The person's own things that a site they name keeps for them, such as their
 * orders there.
 */
const KEPT_BY_SITE = new RegExp(
  String
    .raw`\b(?:my|the)\s+(?:(?:current|last|latest|new|next|open|past|pending|previous|recent|${SITE})\s+)*(?:account|balance|basket|bill|bookings?|cart|deliver(?:y|ies)|favorites|history|membership|messages?(?!\s+(?:about|between|from|to|with)\b)|notifications|orders?|packages?|parcels?|playlists?|profile|purchases?|queue|reservations?|returns?|settings|shipments?|statement|subscriptions?|watch ?list|wish ?list)\b(?=\s*(?:$|[.,;!?](?:\s|$)|\s(?:and|then)\b|\s(?:at|from|in|on)\s+(?:${SITE}\b|https?:|[a-z0-9-]+\.[a-z])))`,
  "g",
);

/** What a person says of themself as they ask for something to be done. */
const ASIDE = new RegExp(
  String
    .raw`${LEAD_IN}(?:(?:bring|book|buy|find|get|give|help|let|order|read|reserve|show|sign|tell) (?:me|us)\b)?|\b(?:ship|deliver|send)(?: it| them)? to (?:me|us|my (?:home|house|flat|apartment|address))\b|\buse my (?:shipping|delivery) address\b|(?<=\b(?:find|get|look up|pick|choose)\s+\S.{0,200})\b(?:and|then) (?:buy|order|book|make|reserve) (?:it|them)\b|\b(?:and|please|then)\s+(?:bring|buy|find|get|give|help|let|order|read|show|tell) (?:me|us)\b`,
  "g",
);

/** For whom a thing is asked for. */
const FOR_ME = /\bfor (?:me|us)\b/g;

/**
 * A sign of what is the person's own: themself, their data on this device,
 * what others said or sent to them, and what someone they know did.
 */
const PERSONAL =
  /@|^(?:did|had)\s+(?!you\b)|^what'?s on\b|\b(?:i|i'm|i've|i'd|i'll|me|my|mine|myself|we|we're|we've|us|our|ours)\b|\b(?:agendas?|appointments?|asked|attach(?:ed|ments?)|according to|bookmarks?|calendars?|calls?|chats?|clipboard|confided|contacts?|contracts?|conference|conversations?|dashboards?|decks?|diagnos(?:is|es)|diar(?:y|ies)|documents?|docs?|drafts?|dms?|e-?mail(?:s|ed)?|files?|folders?|gave|gmail|imessages?|inbox|itinerar(?:y|ies)|journals?|lab results|let slip|lists?|looms?|mail|memos?|mentioned|messag(?:es?|ed)|meetings?|notes?|outlook|owes?|panels?|passcodes?|passwords?|pdfs?|photos?|pictures?|pins?|prescriptions?|projects?|promised|receipts?|recommended|remind(?:ers?)?|repl(?:y|ies|ied)|requested|revealed|said|says?|schedules?|screens?|screenshots?|sent|shared|signal|slack|slides?|specs?|spreadsheets?|standup|suggest(?:ed|ions?)|tasks?|telegram|text(?:s|ed)?|thinks?|thought|to-?dos?|told|transactions?|voice ?mails?|wants|whatsapp|wrote)\b/;

/** A request to make something in Common Fabric, or the fabric by name. */
const FABRIC =
  /\bcommon fabric\b|\bpattern index\b|^(?:please\s+|now\s+)*(?:author|build|code|create|design|generate|make|write)\s+(?:a|an|some)\b(?!\s+(?:booking|payment|reservation)\b)/;

/** A sign of something said before the task. */
const SAID_BEFORE =
  /\b(?:it|these|those)\b|\bthis\b(?!:|\s+(?:afternoon|evening|month|morning|summer|week|weekend|winter|year|(?:mon|tues|wednes|thurs|fri|satur|sun)day)\b)|\bthe (?:first|second|third|last|other|same|cheaper|cheapest) one\b/;

/**
 * What may stand between two groups of a card number's digits: white space,
 * zero-width spaces, dots, and hyphens, dashes and minus signs.
 */
const SEPARATOR = /[\s\u200b-\u200d.\u2010-\u2015\u2212-]+/;

/** A run of digits in groups, as a card number is written. */
const DIGIT_RUN = new RegExp(String.raw`\d+(?:${SEPARATOR.source}\d+)*`, "g");

/**
 * Whether `words`, one after another, hold a payment card number: 13 to 19
 * digits of a run, in whole groups of it, that start with a digit from 2 to 6,
 * as the major card networks' numbers do, and pass the Luhn check. Taking whole
 * groups finds a number written with its security code or another group after
 * it, and taking the words together finds one split between them. Digits of
 * other forms, such as fullwidth ones, count as their ASCII forms.
 */
const holdsCardNumber = (words: readonly string[]): boolean =>
  (words.join("\n").normalize("NFKC").match(DIGIT_RUN) ?? []).some((run) => {
    const groups = run.split(SEPARATOR);
    return groups.some((first, start) => {
      if (!/^[2-6]/.test(first)) return false;
      let digits = "";
      for (let end = start; end < groups.length; end++) {
        digits += groups[end];
        if (digits.length > 19) return false;
        if (digits.length >= 13 && passesLuhn(digits)) return true;
      }
      return false;
    });
  });

/** Whether the digits `digits` pass the Luhn check. */
const passesLuhn = (digits: string): boolean => {
  let sum = 0;
  for (let index = 0; index < digits.length; index++) {
    const digit = Number(digits[digits.length - 1 - index]);
    sum += index % 2 === 0 ? digit : digit * 2 - (digit > 4 ? 9 : 0);
  }
  return sum % 10 === 0;
};

/**
 * Whether `task`, the person's words, is for a run that browses, which holds
 * those words, the web, and none of the person's data. The words must hold no
 * payment card number, alone or after the words of the conversation's earlier
 * jobs that browsed (`earlier`), in order. They must hold a sign that they ask
 * for the web, and none that they are about the person's own, or about
 * something said before. What a site they name keeps for the
 * person is not such a sign, though what is on this device is. Words that
 * follow up a run that browsed (`followsBrowsing`) inherit its sign, and may
 * point at what was said. A task the rule is unsure of is not.
 */
export const isBrowsingTask = (
  task: string,
  followsBrowsing = false,
  earlier: readonly string[] = [],
): boolean => {
  if (holdsCardNumber([...earlier, task])) {
    return false;
  }
  const text = task.trim().toLowerCase().replaceAll("’", "'");
  const named = NAMED_SITE.test(text);
  const requested = WEB_REQUEST.test(text);
  let rest = text.replace(ASIDE, "");
  if (named) rest = rest.replace(KEPT_BY_SITE, "");
  if (requested) rest = rest.replace(FOR_ME, "");
  return !PERSONAL.test(rest) && !FABRIC.test(text) &&
    (followsBrowsing ||
      ((named || requested || WEB_WORD.test(text)) &&
        !SAID_BEFORE.test(rest)));
};
