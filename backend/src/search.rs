use rust_stemmers::{Algorithm, Stemmer};

#[derive(Clone, Debug, PartialEq)]
pub enum SearchMode {
    /// Unicode-aware prefix matching — best baseline for any language (default).
    Default,
    /// SQLite trigram tokenizer: language-agnostic substring matching.
    Trigram,
    /// Snowball stemmer for the given language algorithm.
    Stemmed(Algorithm),
}

/// The stemmer's generation: its stems are stored in the search index, so a version of `rust-stemmers` that stems some
/// words differently (its README says so; 2 did) needs another one here, and everything is indexed again. The test
/// `stems_are_those_of_the_stored_index` fails when that was forgotten.
const STEMS: u32 = 2;

/// At the end of an `index_key`: what is indexed of a mail besides its text. Another one, and all of that is indexed
/// again, the texts left alone.
const FIELDS: &str = "+cc";

/// The languages `SEARCH_MODE` may name: those the wiki's search knows too (hazel-cms).
pub const LANGUAGES: &[Algorithm] = &[
    Algorithm::Arabic,
    Algorithm::Danish,
    Algorithm::Dutch,
    Algorithm::English,
    Algorithm::Finnish,
    Algorithm::French,
    Algorithm::German,
    Algorithm::Greek,
    Algorithm::Hungarian,
    Algorithm::Italian,
    Algorithm::Norwegian,
    Algorithm::Portuguese,
    Algorithm::Romanian,
    Algorithm::Russian,
    Algorithm::Spanish,
    Algorithm::Swedish,
    Algorithm::Tamil,
    Algorithm::Turkish,
];

impl SearchMode {
    /// What the search index is made with, kept in `app_config`: another one, and it is made again.
    pub fn index_key(&self) -> String {
        match self {
            Self::Stemmed(_) => format!("{}/{STEMS}{FIELDS}", self.as_str()),
            _ => format!("{}{FIELDS}", self.as_str()),
        }
    }

    /// Whether texts indexed under `key` (an `index_key`, or the bare name earlier versions kept) read as this
    /// mode's: `default` and `trigram` both index a text as it is.
    pub fn indexes_as(&self, key: &str) -> bool {
        let key = key.strip_suffix(FIELDS).unwrap_or(key);
        match self {
            Self::Stemmed(_) => key == format!("{}/{STEMS}", self.as_str()),
            _ => matches!(key, "default" | "trigram"),
        }
    }

    /// The mode's name, as `SEARCH_MODE` gives it.
    pub fn as_str(&self) -> String {
        match self {
            Self::Default => "default".to_owned(),
            Self::Trigram => "trigram".to_owned(),
            Self::Stemmed(algo) => serde_json::to_string(algo)
                .unwrap()
                .trim_matches('"')
                .to_owned(),
        }
    }

    /// The language whose stems it compares, in lower case.
    pub fn language(&self) -> Option<String> {
        matches!(self, Self::Stemmed(_)).then(|| self.as_str().to_lowercase())
    }

    pub fn fts_tokenizer(&self) -> &'static str {
        match self {
            Self::Trigram => "trigram",
            _ => "unicode61 remove_diacritics 2",
        }
    }

    /// Normalize text for FTS indexing — applies stemming for Stemmed mode, passthrough otherwise.
    pub fn normalize_text(&self, text: &str) -> String {
        match self {
            Self::Stemmed(algo) => stem_tokens(text, *algo),
            _ => text.to_owned(),
        }
    }

    /// Build an FTS5 MATCH expression from a raw user query string.
    pub fn build_fts_query(&self, q: &str) -> String {
        match self {
            // trigram doesn't support prefix queries; terms must be ≥3 chars. Each one quoted: a string, never
            // FTS5 syntax (a column filter, NEAR, a dangling AND).
            Self::Trigram => q
                .split_whitespace()
                .filter(|t| t.chars().count() >= 3)
                .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
                .collect::<Vec<_>>()
                .join(" "),
            Self::Stemmed(algo) => stem_query(q, *algo),
            Self::Default => {
                let normalized = q.replace(['@', '-', '.'], " ");
                normalized
                    .split_whitespace()
                    .map(|t| format!("\"{}\"*", t.replace('"', "\"\"")))
                    .collect::<Vec<_>>()
                    .join(" ")
            }
        }
    }
}

impl std::str::FromStr for SearchMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "" | "default" => Ok(Self::Default),
            "trigram" => Ok(Self::Trigram),
            name => serde_json::from_str::<Algorithm>(&format!("\"{name}\""))
                .ok()
                .filter(|algo| LANGUAGES.contains(algo))
                .map(Self::Stemmed)
                .ok_or_else(|| {
                    format!(
                        "unknown search mode '{name}' — use 'default', 'trigram', or a Snowball \
                     algorithm name: Arabic, Danish, Dutch, English, Finnish, French, German, \
                     Greek, Hungarian, Italian, Norwegian, Portuguese, Romanian, Russian, \
                     Spanish, Swedish, Tamil, Turkish"
                    )
                }),
        }
    }
}

fn stem_tokens(text: &str, algo: Algorithm) -> String {
    let stemmer = Stemmer::create(algo);
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(|word| stemmer.stem(&word.to_lowercase()).into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

fn stem_query(q: &str, algo: Algorithm) -> String {
    let stemmer = Stemmer::create(algo);
    q.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(|t| {
            let stemmed = stemmer.stem(&t.to_lowercase()).into_owned();
            format!("\"{}\"*", stemmed.replace('"', "\"\""))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::SearchMode;
    use sqlx::SqlitePool;

    /// Two documents in an FTS5 table of the mode's tokenizer, and what a query finds in it (subjects, sorted),
    /// or the error SQLite gave.
    async fn find(mode: &SearchMode, q: &str) -> Result<Vec<String>, String> {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE VIRTUAL TABLE t USING fts5(subject_idx, body_idx, tokenize = '{}')",
            mode.fts_tokenizer()
        )))
        .execute(&pool)
        .await
        .unwrap();
        for (subject, body) in [
            (
                "Quarterly report",
                "numbers AND NEAR(the end) subject_idx:x",
            ),
            ("Lunch plans", "see you at noon"),
        ] {
            sqlx::query("INSERT INTO t (subject_idx, body_idx) VALUES (?, ?)")
                .bind(mode.normalize_text(subject))
                .bind(mode.normalize_text(body))
                .execute(&pool)
                .await
                .unwrap();
        }
        let fts = mode.build_fts_query(q);
        if fts.is_empty() {
            // no words: the callers search without MATCH
            return Ok(vec![]);
        }
        let mut found: Vec<String> =
            sqlx::query_scalar("SELECT subject_idx FROM t WHERE t MATCH ?")
                .bind(fts)
                .fetch_all(&pool)
                .await
                .map_err(|e| e.to_string())?;
        found.sort();
        Ok(found)
    }

    /// Fails when `rust-stemmers` stems words differently than before: then raise `STEMS`, which has every server
    /// index its texts again, and write the new stems here.
    #[test]
    fn stems_are_those_of_the_stored_index() {
        for (mode, text, stems) in [
            (
                "German",
                "Köln Koeln Lehrer Lehrerinnen Artikeln arbeitet System Internet Verträge",
                "koln koln lehr lehr artikel arbeit system internet vertrag",
            ),
            (
                "English",
                "Quarterly reports running universities generously",
                "quarter report run universiti generous",
            ),
            ("French", "Les réunions annuelles", "le réunion annuel"),
            ("Dutch", "De vergaderingen morgen", "de vergader morg"),
        ] {
            let mode: SearchMode = mode.parse().unwrap();
            assert_eq!(mode.normalize_text(text), stems, "{mode:?}");
        }
    }

    /// An index from before the Cc was in it is made again, the texts only where their stems changed.
    #[test]
    fn what_an_index_from_before_needs() {
        let german: SearchMode = "German".parse().unwrap();
        for (mode, before) in [(&SearchMode::Default, "default"), (&german, "German/2")] {
            assert_ne!(mode.index_key(), before);
            assert!(mode.indexes_as(before) && mode.indexes_as(&mode.index_key()));
        }
        assert!(!german.indexes_as("German/1") && !german.indexes_as("default+cc"));
        assert!(SearchMode::Trigram.indexes_as("default+cc"));
    }

    #[test]
    fn the_pages_are_told_the_language() {
        let of = |mode: &str| mode.parse::<SearchMode>().unwrap().language();
        assert_eq!(of("German").as_deref(), Some("german"));
        assert_eq!(of("default"), None);
        assert_eq!(of("trigram"), None);
    }

    #[test]
    fn a_language_the_wiki_does_not_know_is_refused() {
        assert!("German".parse::<SearchMode>().is_ok());
        assert!("Polish".parse::<SearchMode>().is_err());
        assert!("DutchPorter".parse::<SearchMode>().is_err());
    }

    #[tokio::test]
    async fn queries_are_words_never_fts5_syntax() {
        for mode in [
            SearchMode::Default,
            SearchMode::Trigram,
            "English".parse().unwrap(),
        ] {
            let report = mode.normalize_text("Quarterly report");
            let lunch = mode.normalize_text("Lunch plans");
            // what was found before
            assert_eq!(
                find(&mode, "quarterly").await,
                Ok(vec![report.clone()]),
                "{mode:?}"
            );
            assert_eq!(
                find(&mode, "noon").await,
                Ok(vec![lunch.clone()]),
                "{mode:?}"
            );
            assert_eq!(find(&mode, "report noon").await, Ok(vec![]), "{mode:?}");
            // syntax characters are text: no error, no column filter
            for q in [
                "subject_idx:lunch",
                "NEAR(",
                "numbers AND",
                "\"unbalanced",
                "a OR",
            ] {
                let found = find(&mode, q).await;
                assert!(found.is_ok(), "{mode:?} {q}: {found:?}");
                assert!(!found.unwrap().contains(&lunch), "{mode:?} {q}");
            }
        }
        // the trigram mode finds substrings, syntax characters included
        for q in ["arterl", "subject_idx:x", "NEAR(the"] {
            assert_eq!(
                find(&SearchMode::Trigram, q).await,
                Ok(vec!["Quarterly report".to_owned()]),
                "{q}"
            );
        }
    }
}
