/// Living languages catalog (major, regional, and minority languages in active modern use).
/// Excludes extinct, ancient, and dead languages (e.g. Latin, Ancient Greek, Sanskrit).
#[derive(Clone, Copy, Debug)]
pub struct Language {
   pub code:   &'static str,
   pub en:     &'static str,
   pub native: &'static str,
}

impl Language {
   pub fn display_label(&self) -> String {
      if self.en.eq_ignore_ascii_case(self.native) {
         format!("{} ({})", self.en, self.code)
      } else {
         format!("{} - {} ({})", self.en, self.native, self.code)
      }
   }
}

/// Default translation target language: Spanish ("es").
pub const DEFAULT_LANG_CODE: &str = "es";

pub const LIVING_LANGUAGES: &[Language] = &[
   // Global & major European / Americas languages
   Language { code: "es", en: "Spanish", native: "Español" },
   Language { code: "en", en: "English", native: "English" },
   Language { code: "pt", en: "Portuguese", native: "Português" },
   Language { code: "fr", en: "French", native: "Français" },
   Language { code: "de", en: "German", native: "Deutsch" },
   Language { code: "it", en: "Italian", native: "Italiano" },
   Language { code: "nl", en: "Dutch", native: "Nederlands" },
   Language { code: "ru", en: "Russian", native: "Русский" },
   Language { code: "uk", en: "Ukrainian", native: "Українська" },
   Language { code: "pl", en: "Polish", native: "Polski" },
   Language { code: "ro", en: "Romanian", native: "Română" },
   Language { code: "el", en: "Modern Greek", native: "Ελληνικά" },
   Language { code: "cs", en: "Czech", native: "Čeština" },
   Language { code: "sk", en: "Slovak", native: "Slovenčina" },
   Language { code: "hu", en: "Hungarian", native: "Magyar" },
   Language { code: "bg", en: "Bulgarian", native: "Български" },
   Language { code: "sr", en: "Serbian", native: "Српски" },
   Language { code: "hr", en: "Croatian", native: "Hrvatski" },
   Language { code: "bs", en: "Bosnian", native: "Bosanski" },
   Language { code: "sl", en: "Slovenian", native: "Slovenščina" },
   Language { code: "mk", en: "Macedonian", native: "Македонски" },
   Language { code: "sq", en: "Albanian", native: "Shqip" },
   Language { code: "be", en: "Belarusian", native: "Беларуская" },
   Language { code: "sv", en: "Swedish", native: "Svenska" },
   Language { code: "no", en: "Norwegian", native: "Norsk" },
   Language { code: "da", en: "Danish", native: "Dansk" },
   Language { code: "fi", en: "Finnish", native: "Suomi" },
   Language { code: "is", en: "Icelandic", native: "Íslenska" },
   Language { code: "et", en: "Estonian", native: "Eesti" },
   Language { code: "lv", en: "Latvian", native: "Latviešu" },
   Language { code: "lt", en: "Lithuanian", native: "Lietuvių" },
   Language { code: "tr", en: "Turkish", native: "Türkçe" },
   Language { code: "mt", en: "Maltese", native: "Malti" },

   // European regional & minority living languages
   Language { code: "ca", en: "Catalan", native: "Català" },
   Language { code: "eu", en: "Basque", native: "Euskara" },
   Language { code: "gl", en: "Galician", native: "Galego" },
   Language { code: "ast", en: "Asturian", native: "Asturianu" },
   Language { code: "an", en: "Aragonese", native: "Aragonés" },
   Language { code: "oc", en: "Occitan", native: "Occitan" },
   Language { code: "cy", en: "Welsh", native: "Cymraeg" },
   Language { code: "ga", en: "Irish", native: "Gaeilge" },
   Language { code: "gd", en: "Scottish Gaelic", native: "Gàidhlig" },
   Language { code: "br", en: "Breton", native: "Brezhoneg" },
   Language { code: "kw", en: "Cornish", native: "Kernewek" },
   Language { code: "co", en: "Corsican", native: "Corsu" },
   Language { code: "sc", en: "Sardinian", native: "Sardu" },
   Language { code: "scn", en: "Sicilian", native: "Sicilianu" },
   Language { code: "vec", en: "Venetian", native: "Vèneto" },
   Language { code: "lmo", en: "Lombard", native: "Lombard" },
   Language { code: "nap", en: "Neapolitan", native: "Napulitano" },
   Language { code: "fur", en: "Friulian", native: "Furlan" },
   Language { code: "rm", en: "Romansh", native: "Rumantsch" },
   Language { code: "lb", en: "Luxembourgish", native: "Lëtzebuergesch" },
   Language { code: "fy", en: "Western Frisian", native: "Frysk" },
   Language { code: "fo", en: "Faroese", native: "Føroyskt" },
   Language { code: "se", en: "Northern Sami", native: "Davvisámegiella" },
   Language { code: "hsb", en: "Upper Sorbian", native: "Hornjoserbšćina" },
   Language { code: "csb", en: "Kashubian", native: "Kaszëbsczi" },
   Language { code: "yi", en: "Yiddish", native: "ייִדיש" },
   Language { code: "lad", en: "Ladino", native: "Ladino" },
   Language { code: "rom", en: "Romani", native: "Romani čhib" },
   Language { code: "eo", en: "Esperanto", native: "Esperanto" },

   // Indigenous & regional living languages of the Americas
   Language { code: "qu", en: "Quechua", native: "Runa Simi" },
   Language { code: "gn", en: "Guarani", native: "Avañe'ẽ" },
   Language { code: "ay", en: "Aymara", native: "Aymar aru" },
   Language { code: "nah", en: "Nahuatl", native: "Nāhuatl" },
   Language { code: "yua", en: "Yucatec Maya", native: "Maaya t'aan" },
   Language { code: "quc", en: "K'iche'", native: "K'iche'" },
   Language { code: "arn", en: "Mapudungun", native: "Mapuzugun" },
   Language { code: "ht", en: "Haitian Creole", native: "Kreyòl ayisyen" },
   Language { code: "pap", en: "Papiamento", native: "Papiamentu" },
   Language { code: "nv", en: "Navajo", native: "Diné bizaad" },
   Language { code: "chr", en: "Cherokee", native: "ᏣᎳᎩ" },
   Language { code: "iu", en: "Inuktitut", native: "ᐃᓄᒃᑎᑐᑦ" },
   Language { code: "kl", en: "Greenlandic", native: "Kalaallisut" },
   Language { code: "cr", en: "Cree", native: "ᓀᐦᐃᔭᐍᐏᐣ" },
   Language { code: "oj", en: "Ojibwe", native: "Anishinaabemowin" },

   // Middle East, Caucasus & Central Asia
   Language { code: "ar", en: "Arabic", native: "العربية" },
   Language { code: "he", en: "Hebrew", native: "עברית" },
   Language { code: "fa", en: "Persian (Farsi)", native: "فارسی" },
   Language { code: "ku", en: "Kurdish (Kurmanji)", native: "Kurdî" },
   Language { code: "ckb", en: "Kurdish (Sorani)", native: "سۆرانی" },
   Language { code: "ps", en: "Pashto", native: "پښتو" },
   Language { code: "bal", en: "Balochi", native: "بلوچی" },
   Language { code: "ka", en: "Georgian", native: "ქართული" },
   Language { code: "hy", en: "Armenian", native: "Հայերեն" },
   Language { code: "az", en: "Azerbaijani", native: "Azərbaycan" },
   Language { code: "kk", en: "Kazakh", native: "Қазақша" },
   Language { code: "uz", en: "Uzbek", native: "Oʻzbekcha" },
   Language { code: "ky", en: "Kyrgyz", native: "Кыргызча" },
   Language { code: "tk", en: "Turkmen", native: "Türkmençe" },
   Language { code: "tg", en: "Tajik", native: "Тоҷикӣ" },
   Language { code: "ug", en: "Uyghur", native: "ئۇيغۇرچە" },
   Language { code: "tt", en: "Tatar", native: "Татарча" },
   Language { code: "ba", en: "Bashkir", native: "Башҡортса" },
   Language { code: "ce", en: "Chechen", native: "Нохчийн" },
   Language { code: "os", en: "Ossetian", native: "Ирон" },
   Language { code: "mn", en: "Mongolian", native: "Монгол" },

   // South Asia
   Language { code: "hi", en: "Hindi", native: "हिन्दी" },
   Language { code: "ur", en: "Urdu", native: "اردو" },
   Language { code: "bn", en: "Bengali", native: "বাংলা" },
   Language { code: "pa", en: "Punjabi", native: "ਪੰਜਾਬੀ" },
   Language { code: "mr", en: "Marathi", native: "मराठी" },
   Language { code: "gu", en: "Gujarati", native: "ગુજરાતી" },
   Language { code: "ta", en: "Tamil", native: "தமிழ்" },
   Language { code: "te", en: "Telugu", native: "తెలుగు" },
   Language { code: "kn", en: "Kannada", native: "ಕನ್ನಡ" },
   Language { code: "ml", en: "Malayalam", native: "മലയാളം" },
   Language { code: "or", en: "Odia", native: "ଓଡ଼ିଆ" },
   Language { code: "as", en: "Assamese", native: "অসমীয়া" },
   Language { code: "ne", en: "Nepali", native: "नेपाली" },
   Language { code: "si", en: "Sinhala", native: "සිංහල" },
   Language { code: "sd", en: "Sindhi", native: "سنڌي" },
   Language { code: "ks", en: "Kashmiri", native: "كٲشُر" },
   Language { code: "mai", en: "Maithili", native: "मैथिली" },
   Language { code: "bho", en: "Bhojpuri", native: "भोजपुरी" },
   Language { code: "sat", en: "Santali", native: "ᱥᱟᱱᱛᱟᱲᱤ" },
   Language { code: "dv", en: "Dhivehi", native: "ދިވެހި" },
   Language { code: "bo", en: "Tibetan", native: "བོད་སྐད" },
   Language { code: "dz", en: "Dzongkha", native: "རྫོང་ཁ" },

   // East & Southeast Asia
   Language { code: "zh-CN", en: "Chinese (Simplified)", native: "简体中文" },
   Language { code: "zh-TW", en: "Chinese (Traditional)", native: "繁體中文" },
   Language { code: "yue", en: "Cantonese", native: "粵語" },
   Language { code: "ja", en: "Japanese", native: "日本語" },
   Language { code: "ko", en: "Korean", native: "한국어" },
   Language { code: "vi", en: "Vietnamese", native: "Tiếng Việt" },
   Language { code: "th", en: "Thai", native: "ไทย" },
   Language { code: "lo", en: "Lao", native: "ລາວ" },
   Language { code: "km", en: "Khmer", native: "ខ្មែរ" },
   Language { code: "my", en: "Burmese", native: "မြန်မာဘာသာ" },
   Language { code: "id", en: "Indonesian", native: "Bahasa Indonesia" },
   Language { code: "ms", en: "Malay", native: "Bahasa Melayu" },
   Language { code: "tl", en: "Tagalog (Filipino)", native: "Tagalog" },
   Language { code: "ceb", en: "Cebuano", native: "Sinugboanon" },
   Language { code: "ilo", en: "Ilocano", native: "Ilokano" },
   Language { code: "hil", en: "Hiligaynon", native: "Hiligaynon" },
   Language { code: "jv", en: "Javanese", native: "Basa Jawa" },
   Language { code: "su", en: "Sundanese", native: "Basa Sunda" },
   Language { code: "ban", en: "Balinese", native: "Basa Bali" },
   Language { code: "min", en: "Minangkabau", native: "Baso Minangkabau" },
   Language { code: "hmn", en: "Hmong", native: "Hmoob" },
   Language { code: "tet", en: "Tetum", native: "Tetun" },

   // Africa
   Language { code: "sw", en: "Swahili", native: "Kiswahili" },
   Language { code: "af", en: "Afrikaans", native: "Afrikaans" },
   Language { code: "am", en: "Amharic", native: "አማርኛ" },
   Language { code: "ti", en: "Tigrinya", native: "ትግርኛ" },
   Language { code: "om", en: "Oromo", native: "Afaan Oromoo" },
   Language { code: "so", en: "Somali", native: "Soomaali" },
   Language { code: "ha", en: "Hausa", native: "Hausa" },
   Language { code: "yo", en: "Yoruba", native: "Yorùbá" },
   Language { code: "ig", en: "Igbo", native: "Asụsụ Igbo" },
   Language { code: "zu", en: "Zulu", native: "isiZulu" },
   Language { code: "xh", en: "Xhosa", native: "isiXhosa" },
   Language { code: "st", en: "Southern Sotho", native: "Sesotho" },
   Language { code: "tn", en: "Tswana", native: "Setswana" },
   Language { code: "sn", en: "Shona", native: "chiShona" },
   Language { code: "ny", en: "Chichewa", native: "Chichewa" },
   Language { code: "rw", en: "Kinyarwanda", native: "Ikinyarwanda" },
   Language { code: "rn", en: "Kirundi", native: "Ikirundi" },
   Language { code: "lg", en: "Luganda", native: "Luganda" },
   Language { code: "ln", en: "Lingala", native: "Lingála" },
   Language { code: "wo", en: "Wolof", native: "Wolof" },
   Language { code: "bm", en: "Bambara", native: "Bamanankan" },
   Language { code: "ak", en: "Akan (Twi)", native: "Twi" },
   Language { code: "ee", en: "Ewe", native: "Eʋegbe" },
   Language { code: "ff", en: "Fula", native: "Fulfulde" },
   Language { code: "mg", en: "Malagasy", native: "Malagasy" },
   Language { code: "ber", en: "Amazigh (Berber)", native: "Tamaziɣt" },
   Language { code: "ts", en: "Tsonga", native: "Xitsonga" },
   Language { code: "nso", en: "Northern Sotho", native: "Sepedi" },

   // Oceania & Pacific
   Language { code: "mi", en: "Maori", native: "Te Reo Māori" },
   Language { code: "haw", en: "Hawaiian", native: "ʻŌlelo Hawaiʻi" },
   Language { code: "sm", en: "Samoan", native: "Gagana Sāmoa" },
   Language { code: "to", en: "Tongan", native: "Lea faka-Tonga" },
   Language { code: "fj", en: "Fijian", native: "Na Vosa Vakaviti" },
   Language { code: "ty", en: "Tahitian", native: "Reo Tahiti" },
   Language { code: "tpi", en: "Tok Pisin", native: "Tok Pisin" },
   Language { code: "bi", en: "Bislama", native: "Bislama" },
];

pub fn find_by_code(code: &str) -> Option<&'static Language> {
   LIVING_LANGUAGES
      .iter()
      .find(|l| l.code.eq_ignore_ascii_case(code))
}

fn fold_ascii_diacritics(s: &str) -> String {
   let mut out = String::with_capacity(s.len());
   for ch in s.chars() {
      match ch {
         'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' | 'Á' | 'À' | 'Ä' | 'Â' | 'Ã' | 'Å' => out.push('a'),
         'é' | 'è' | 'ë' | 'ê' | 'É' | 'È' | 'Ë' | 'Ê' => out.push('e'),
         'í' | 'ì' | 'ï' | 'î' | 'Í' | 'Ì' | 'Ï' | 'Î' => out.push('i'),
         'ó' | 'ò' | 'ö' | 'ô' | 'õ' | 'ø' | 'Ó' | 'Ò' | 'Ö' | 'Ô' | 'Õ' | 'Ø' => out.push('o'),
         'ú' | 'ù' | 'ü' | 'û' | 'Ú' | 'Ù' | 'Ü' | 'Û' => out.push('u'),
         'ñ' | 'Ñ' => out.push('n'),
         'ç' | 'Ç' => out.push('c'),
         'ý' | 'ÿ' | 'Ý' => out.push('y'),
         other => {
            for lc in other.to_lowercase() {
               out.push(lc);
            }
         },
      }
   }
   out
}

pub fn filter_languages(query: &str) -> Vec<&'static Language> {
   let q = fold_ascii_diacritics(query.trim());
   if q.is_empty() {
      return LIVING_LANGUAGES.iter().collect();
   }
   let mut prefix_matches = Vec::new();
   let mut substr_matches = Vec::new();
   for lang in LIVING_LANGUAGES {
      let en_norm = fold_ascii_diacritics(lang.en);
      let nat_norm = fold_ascii_diacritics(lang.native);
      let code_norm = lang.code.to_ascii_lowercase();
      if code_norm == q || en_norm.starts_with(&q) || nat_norm.starts_with(&q) {
         prefix_matches.push(lang);
      } else if en_norm.contains(&q) || nat_norm.contains(&q) || code_norm.contains(&q) {
         substr_matches.push(lang);
      }
   }
   prefix_matches.extend(substr_matches);
   prefix_matches
}

/// Build an internal English prompt for summarizing a Discord message.
/// The prompt itself is always in English, while strictly instructing the AI
/// to write the summary in the globally selected language `lang`.
pub fn build_summary_prompt(content: &str, lang: &Language) -> String {
   let char_len = content.chars().count();
   let length_guidance = if char_len < 160 {
      "The message is short: summarize it in one clear, direct sentence."
   } else if char_len < 600 {
      "The message is medium-length: summarize it in 2 to 3 concise sentences."
   } else {
      "The message is long: provide a brief synthesis followed by 3 to 5 concise bullet points covering the key details."
   };
   format!(
      "Produce a faithful, high-quality summary of the following Discord message.\n\
      Strict rules:\n\
      1. Identify the main ideas and preserve all relevant details, dates, numbers, names, and decisions.\n\
      2. Remove repetition, filler, and redundancies.\n\
      3. Preserve the original context, tone, and meaning. Do NOT invent or assume any information not present in the message.\n\
      4. {length_guidance}\n\
      5. Write the entire summary strictly in {} ({}, code {}).\n\
      6. Return only the final summary, with no preface or meta-commentary.",
      lang.en, lang.native, lang.code
   )
}

/// Build an internal English prompt for explaining a Discord message in `lang`.
pub fn build_explain_prompt(lang: &Language) -> String {
   format!(
      "Briefly and clearly explain what the following Discord message means, preserving its original context without inventing information.\n\
      Write the entire explanation strictly in {} ({}, code {}).\n\
      Return only the final explanation, with no preface or meta-commentary.",
      lang.en, lang.native, lang.code
   )
}

/// Build an internal English prompt for summarizing recent messages from a Discord channel.
pub fn build_channel_digest_prompt(lang: &Language) -> String {
   format!(
      "Summarize the main topics, announcements, decisions, dates, and useful links from the following recent Discord channel messages.\n\
      Strict rules:\n\
      1. Group related points cleanly and avoid repetition.\n\
      2. Preserve exact dates, deadlines, and URLs present in the messages.\n\
      3. Never invent information not present in the messages.\n\
      4. Keep the summary concise, structured, and easy to scan.\n\
      5. Write the entire response strictly in {} ({}, code {}).",
      lang.en, lang.native, lang.code
   )
}

pub fn build_translate_prompt(lang: &Language) -> String {
   format!(
      "Automatically detect the source language of the following Discord message and translate it naturally and accurately into the target language: {} ({}, code {}).\n\
      Strict rules:\n\
      1. Faithfully preserve the meaning, context, tone, register (formal/informal), technical terminology, and intent of the original message.\n\
      2. Avoid stiff or overly literal translations; adapt idioms and phrasing so they sound natural in the target language.\n\
      3. Preserve Markdown formatting, line breaks, mentions, URLs, code blocks, and emojis as they appear.\n\
      4. If the message is already completely in the target language, state that briefly or return the clean text unchanged.\n\
      5. Return only the final translation, with no preface, notes, or extra commentary.",
      lang.en, lang.native, lang.code
   )
}

#[cfg(test)]
mod tests {
   use super::*;
   use std::collections::HashSet;

   #[test]
   fn catalog_has_unique_codes_and_no_extinct_languages() {
      let mut seen = HashSet::new();
      for lang in LIVING_LANGUAGES {
         assert!(seen.insert(lang.code), "Duplicate language code: {}", lang.code);
         assert!(!lang.en.is_empty());
         assert!(!lang.native.is_empty());
      }
      for extinct in ["la", "grc", "sa", "ang", "egy", "arc"] {
         assert!(find_by_code(extinct).is_none(), "Extinct language present: {extinct}");
      }
      assert_eq!(DEFAULT_LANG_CODE, "es");
   }

   #[test]
   fn filter_matches_english_native_and_accent_insensitive() {
      assert!(filter_languages("japanese").iter().any(|l| l.code == "ja"));
      assert!(filter_languages("日本語").iter().any(|l| l.code == "ja"));
      assert!(filter_languages("euskara").iter().any(|l| l.code == "eu"));
      assert!(filter_languages("spanish").iter().any(|l| l.code == "es"));
      assert!(filter_languages("espanol").iter().any(|l| l.code == "es"));
      assert!(filter_languages("runa simi").iter().any(|l| l.code == "qu"));
      assert_eq!(filter_languages("").len(), LIVING_LANGUAGES.len());
   }

   #[test]
   fn summary_prompt_adapts_to_length() {
      let es = find_by_code("es").unwrap();
      assert!(build_summary_prompt("Short", es).contains("one clear, direct sentence"));
      assert!(build_summary_prompt("Short", es).contains("Spanish (Español, code es)"));
      assert!(build_summary_prompt(&"a".repeat(250), es).contains("2 to 3 concise sentences"));
      assert!(build_summary_prompt(&"a".repeat(800), es).contains("3 to 5 concise bullet points"));
   }
}
