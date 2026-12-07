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

impl SearchMode {
    /// String key used to persist the active mode in `app_config`.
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
                .map(Self::Stemmed)
                .map_err(|_| {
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
