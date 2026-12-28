//! Parser and symbol queries are independent of the editor's highlight sources.
mod highlights;

use crate::LanguageId;
use anyhow::Result;
use std::sync::{LazyLock, OnceLock};
use tree_sitter::{Language, Query};

pub(crate) enum Symbols {
    HighlightOnly,
    Tags(&'static [&'static str]),
    Component,
    Mapper,
}

type QueryCache = OnceLock<std::result::Result<Query, String>>;

pub(crate) struct Grammar {
    pub id: LanguageId,
    pub language: Language,
    pub symbols: Symbols,
    compiled_tags: QueryCache,
    compiled_highlights: QueryCache,
}

impl Grammar {
    pub fn new(id: LanguageId, language: Language, symbols: Symbols) -> Self {
        Self {
            id,
            language,
            symbols,
            compiled_tags: OnceLock::new(),
            compiled_highlights: OnceLock::new(),
        }
    }

    fn query<'a>(
        &self,
        cell: &'a QueryCache,
        source: impl FnOnce() -> std::borrow::Cow<'static, str>,
    ) -> Result<&'a Query> {
        cell.get_or_init(|| Query::new(&self.language, &source()).map_err(|e| e.to_string()))
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))
    }

    pub fn tags(&self, sources: &'static [&'static str]) -> Result<&Query> {
        self.query(&self.compiled_tags, || match sources {
            [single] => (*single).into(),
            multiple => multiple.join("\n").into(),
        })
    }

    pub fn highlight_query(&self) -> Result<&Query> {
        // The registry emits LanguageId and REGISTERED in the same order.
        self.query(&self.compiled_highlights, || {
            syntax_profiles()[self.id as usize]
                .highlights
                .as_str()
                .into()
        })
    }
}

pub struct SyntaxProfile {
    pub id: LanguageId,
    pub language: Language,
    pub highlights: String,
}

pub fn syntax_profiles() -> &'static [SyntaxProfile] {
    static PROFILES: LazyLock<Vec<SyntaxProfile>> = LazyLock::new(|| {
        LanguageId::REGISTERED
            .iter()
            .map(|&id| SyntaxProfile {
                id,
                language: id.grammar().expect("registered parser").language.clone(),
                highlights: highlights::source(id),
            })
            .collect()
    });
    &PROFILES
}

pub(crate) fn get(id: LanguageId, require_symbols: bool) -> Option<&'static Grammar> {
    id.grammar()
        .filter(|g| !require_symbols || !matches!(g.symbols, Symbols::HighlightOnly))
}
