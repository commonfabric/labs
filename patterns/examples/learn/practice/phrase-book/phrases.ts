/** The languages and situations of the book, and its first phrases. */

export type Language = "Japanese" | "Spanish";
export type Situation = "Hello" | "Eating" | "Travel" | "Help";

export interface Phrase {
  language: Language;
  situation: Situation;

  /** What it means in English. */
  meaning: string;

  /** The phrase as it is written. */
  text: string;

  /** How to say it, for somebody who reads English. */
  sound: string;
}

/** Tells a screen reader in which language to read a phrase. */
export function codeOf(language: Language): string {
  return language === "Japanese" ? "ja" : "es";
}

/** How to read the line below a phrase. */
export function soundRule(language: Language): string {
  return language === "Japanese"
    ? "Give each syllable the same weight. ō and ū are long, and the u at the end of desu and masu is almost silent."
    : "As in Latin America. Stress the syllable in capitals.";
}

/** The phrases that a new book holds. */
export type FirstPhrases = [
  {
    language: "Japanese";
    situation: "Hello";
    meaning: "Good morning";
    text: "おはようございます";
    sound: "Ohayō gozaimasu";
  },
  {
    language: "Japanese";
    situation: "Hello";
    meaning: "Nice to meet you";
    text: "はじめまして";
    sound: "Hajimemashite";
  },
  {
    language: "Japanese";
    situation: "Hello";
    meaning: "Excuse me";
    text: "すみません";
    sound: "Sumimasen";
  },
  {
    language: "Japanese";
    situation: "Hello";
    meaning: "Thank you very much";
    text: "ありがとうございます";
    sound: "Arigatō gozaimasu";
  },
  {
    language: "Japanese";
    situation: "Hello";
    meaning: "Do you speak English?";
    text: "英語は話せますか。";
    sound: "Eigo wa hanasemasu ka";
  },
  {
    language: "Japanese";
    situation: "Eating";
    meaning: "There are two of us";
    text: "二人です。";
    sound: "Futari desu";
  },
  {
    language: "Japanese";
    situation: "Eating";
    meaning: "What do you recommend?";
    text: "おすすめは何ですか。";
    sound: "Osusume wa nan desu ka";
  },
  {
    language: "Japanese";
    situation: "Eating";
    meaning: "I cannot eat meat";
    text: "肉は食べられません。";
    sound: "Niku wa taberaremasen";
  },
  {
    language: "Japanese";
    situation: "Eating";
    meaning: "The bill, please";
    text: "お会計をお願いします。";
    sound: "Okaikei o onegai shimasu";
  },
  {
    language: "Japanese";
    situation: "Eating";
    meaning: "Thank you for the meal";
    text: "ごちそうさまでした。";
    sound: "Gochisōsama deshita";
  },
  {
    language: "Japanese";
    situation: "Travel";
    meaning: "Where is the station?";
    text: "駅はどこですか。";
    sound: "Eki wa doko desu ka";
  },
  {
    language: "Japanese";
    situation: "Travel";
    meaning: "To the airport, please";
    text: "空港までお願いします。";
    sound: "Kūkō made onegai shimasu";
  },
  {
    language: "Japanese";
    situation: "Travel";
    meaning: "Does this train go to Kyoto?";
    text: "この電車は京都に行きますか。";
    sound: "Kono densha wa Kyōto ni ikimasu ka";
  },
  {
    language: "Japanese";
    situation: "Travel";
    meaning: "How much is it?";
    text: "いくらですか。";
    sound: "Ikura desu ka";
  },
  {
    language: "Japanese";
    situation: "Help";
    meaning: "Please help me";
    text: "助けてください。";
    sound: "Tasukete kudasai";
  },
  {
    language: "Japanese";
    situation: "Help";
    meaning: "I do not understand";
    text: "わかりません。";
    sound: "Wakarimasen";
  },
  {
    language: "Japanese";
    situation: "Help";
    meaning: "Where is the restroom?";
    text: "トイレはどこですか。";
    sound: "Toire wa doko desu ka";
  },
  {
    language: "Japanese";
    situation: "Help";
    meaning: "Please call an ambulance";
    text: "救急車を呼んでください。";
    sound: "Kyūkyūsha o yonde kudasai";
  },
  {
    language: "Japanese";
    situation: "Help";
    meaning: "I lost my passport";
    text: "パスポートをなくしました。";
    sound: "Pasupōto o nakushimashita";
  },
  {
    language: "Spanish";
    situation: "Hello";
    meaning: "Good morning";
    text: "Buenos días";
    sound: "BWEH-nohs DEE-ahs";
  },
  {
    language: "Spanish";
    situation: "Hello";
    meaning: "Nice to meet you";
    text: "Mucho gusto";
    sound: "MOO-choh GOOS-toh";
  },
  {
    language: "Spanish";
    situation: "Hello";
    meaning: "Please";
    text: "Por favor";
    sound: "pohr fah-VOHR";
  },
  {
    language: "Spanish";
    situation: "Hello";
    meaning: "Thank you very much";
    text: "Muchas gracias";
    sound: "MOO-chahs GRAH-syahs";
  },
  {
    language: "Spanish";
    situation: "Hello";
    meaning: "Do you speak English?";
    text: "¿Habla inglés?";
    sound: "AH-blah een-GLEHS";
  },
  {
    language: "Spanish";
    situation: "Eating";
    meaning: "A table for two, please";
    text: "Una mesa para dos, por favor";
    sound: "OO-nah MEH-sah PAH-rah dohs, pohr fah-VOHR";
  },
  {
    language: "Spanish";
    situation: "Eating";
    meaning: "What do you recommend?";
    text: "¿Qué me recomienda?";
    sound: "keh meh reh-koh-MYEHN-dah";
  },
  {
    language: "Spanish";
    situation: "Eating";
    meaning: "I do not eat meat";
    text: "No como carne";
    sound: "noh KOH-moh KAHR-neh";
  },
  {
    language: "Spanish";
    situation: "Eating";
    meaning: "The bill, please";
    text: "La cuenta, por favor";
    sound: "lah KWEHN-tah, pohr fah-VOHR";
  },
  {
    language: "Spanish";
    situation: "Eating";
    meaning: "It was delicious";
    text: "Estaba delicioso";
    sound: "ehs-TAH-bah deh-lee-SYOH-soh";
  },
  {
    language: "Spanish";
    situation: "Travel";
    meaning: "Where is the station?";
    text: "¿Dónde está la estación?";
    sound: "DOHN-deh ehs-TAH lah ehs-tah-SYOHN";
  },
  {
    language: "Spanish";
    situation: "Travel";
    meaning: "To the airport, please";
    text: "Al aeropuerto, por favor";
    sound: "ahl ah-eh-roh-PWEHR-toh, pohr fah-VOHR";
  },
  {
    language: "Spanish";
    situation: "Travel";
    meaning: "Does this bus go to the center?";
    text: "¿Este autobús va al centro?";
    sound: "EHS-teh ow-toh-BOOS bah ahl SEHN-troh";
  },
  {
    language: "Spanish";
    situation: "Travel";
    meaning: "How much does it cost?";
    text: "¿Cuánto cuesta?";
    sound: "KWAHN-toh KWEHS-tah";
  },
  {
    language: "Spanish";
    situation: "Help";
    meaning: "Can you help me?";
    text: "¿Me puede ayudar?";
    sound: "meh PWEH-deh ah-yoo-DAHR";
  },
  {
    language: "Spanish";
    situation: "Help";
    meaning: "I do not understand";
    text: "No entiendo";
    sound: "noh ehn-TYEHN-doh";
  },
  {
    language: "Spanish";
    situation: "Help";
    meaning: "Where is the restroom?";
    text: "¿Dónde está el baño?";
    sound: "DOHN-deh ehs-TAH ehl BAH-nyoh";
  },
  {
    language: "Spanish";
    situation: "Help";
    meaning: "I need a doctor";
    text: "Necesito un médico";
    sound: "neh-seh-SEE-toh oon MEH-dee-koh";
  },
  {
    language: "Spanish";
    situation: "Help";
    meaning: "I lost my passport";
    text: "Perdí mi pasaporte";
    sound: "pehr-DEE mee pah-sah-POHR-teh";
  },
];
