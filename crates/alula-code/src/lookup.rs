//! Only rank paths from the open project. Never treat user input as an
//! absolute filename, a pathspec or an instruction to walk a parent directory.
use crate::{
    SearchHit, SearchOptions, SearchReport,
    files::{check_cancel, search_listed},
};
use alula_platform::i18n::tr;
use alula_platform::tf;
use anyhow::{Result, ensure};
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum SearchMode {
    #[default]
    Smart,
    Files,
    Text,
}

#[derive(Default)]
pub struct Lookup {
    pub report: SearchReport,
    pub path_hits: usize,
    /// Definition hits follow paths and use the index’s one-based byte columns.
    pub symbol_hits: usize,
}

fn location(query: &str) -> Result<(&str, usize, usize)> {
    fn number(s: &str) -> Result<Option<(&str, usize)>> {
        if let Some((path, n)) = s.rsplit_once(':')
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
        {
            let value = n.parse::<usize>()?;
            ensure!(value > 0, tr("行和列从 1 开始"));
            return Ok(Some((path, value)));
        }
        Ok(None)
    }
    if let Some((prefix, end)) = query.rsplit_once('-')
        && !end.is_empty()
        && end.bytes().all(|b| b.is_ascii_digit())
        && let Some((path, first)) = number(prefix)?
    {
        ensure!(end.parse::<usize>()? >= first, tr("结束行不能早于起始行"));
        return Ok((path, first, 1));
    }
    let Some((path, tail)) = number(query)? else {
        return Ok((query, 1, 1));
    };
    if let Some((path, line)) = number(path)? {
        Ok((path, line, tail))
    } else {
        Ok((path, tail, 1))
    }
}

pub fn project_lookup(
    root: &Path,
    files: &[PathBuf],
    query: &str,
    mode: SearchMode,
    options: &SearchOptions,
    cancel: &AtomicBool,
) -> Result<Lookup> {
    check_cancel(cancel)?;
    let mut result = Lookup::default();
    if query.is_empty() {
        return Ok(result);
    }
    if mode != SearchMode::Text && !(mode == SearchMode::Smart && options.regex) {
        let raw = query.trim().trim_matches('"');
        let raw = raw.strip_prefix("file://").unwrap_or(raw);
        let (path, line, column) = location(raw)?;
        let absolute = Path::new(path).is_absolute();
        let located = path.len() != raw.len() || absolute;
        // Never open a pasted path directly. Match against project inventory.
        let path = if absolute {
            let Ok(rel) = Path::new(path).strip_prefix(root) else {
                return Ok(result);
            };
            rel.to_str().unwrap_or_default()
        } else {
            path
        };
        let normalized = path
            .trim_start_matches("./")
            .replace('\\', "/")
            .to_lowercase();
        let budget = if mode == SearchMode::Smart && !located {
            options.max_results.min(30)
        } else {
            options.max_results
        };
        // A common fragment can match every file. Keep only the top page.
        let mut ranked = std::collections::BinaryHeap::new();
        let mut scratch = String::new();
        if !normalized.is_empty() {
            for file in files {
                check_cancel(cancel)?;
                if !options.scope.contains(file) {
                    continue;
                }
                if absolute && file != Path::new(path) {
                    continue;
                }
                let raw = file.to_string_lossy();
                if raw.is_ascii() && !raw.contains('\\') {
                    scratch.clear();
                    scratch.push_str(&raw);
                    scratch.make_ascii_lowercase();
                } else {
                    scratch = raw.replace('\\', "/").to_lowercase();
                }
                let s = scratch.as_str();
                let name = s.rsplit('/').next().unwrap_or_default();
                let score = if s == normalized {
                    0
                } else if name == normalized
                    || s.strip_suffix(&normalized)
                        .is_some_and(|pre| pre.ends_with('/'))
                {
                    1
                } else if located {
                    continue;
                } else if name.starts_with(&normalized) {
                    2
                } else if name.contains(&normalized) {
                    3
                } else if s.contains(&normalized) {
                    4
                } else {
                    continue;
                };
                let candidate = (score, s.len(), file);
                if ranked.len() < budget {
                    ranked.push(candidate);
                } else {
                    result.report.result_limit_reached = true;
                    if let Some(mut worst) = ranked.peek_mut()
                        && candidate < *worst
                    {
                        *worst = candidate;
                    }
                }
            }
        }
        for (_, _, path) in ranked.into_sorted_vec() {
            result.report.hits.push(SearchHit {
                kind: crate::HitKind::Path,
                byte: 0,
                revision: None,
                matched: 0..0,
                path: path.clone(),
                line,
                column,
                text: if located {
                    tf!(
                        "定位到第 {line} 行，第 {column} 列",
                        "Line {line}, column {column}"
                    )
                } else {
                    tr("项目文件").into()
                },
            });
        }
        result.path_hits = result.report.hits.len();
        if mode == SearchMode::Files || located {
            return Ok(result);
        }
    }
    let mut remaining = options.clone();
    remaining.max_results -= result.path_hits;
    // Search the same inventory as the file tree, including folders without Git.
    let text = search_listed(root, files, query, &remaining, cancel)?;
    result.report.file_limit_reached = text.file_limit_reached;
    result.report.result_limit_reached |= text.result_limit_reached;
    result.report.hits.extend(text.hits);
    Ok(result)
}

/// A missing or rebuilding index must not prevent path or content matches.
pub fn project_search(
    root: &Path,
    files: &[PathBuf],
    query: &str,
    index: Option<&Path>,
    options: &SearchOptions,
    cancel: &AtomicBool,
) -> Result<Lookup> {
    let mut result = project_lookup(root, files, query, SearchMode::Smart, options, cancel)?;
    check_cancel(cancel)?;
    if options.regex || query.is_empty() || !query.chars().all(|c| c.is_alphanumeric() || c == '_')
    {
        return Ok(result);
    }
    let Some(snapshot) = index.and_then(|db| crate::navigation::open_index(db, root).ok()) else {
        // Without an index, a page of calls from one repository can hide
        // the declaration in a later one. Only pay for this on a full page.
        if result.report.result_limit_reached
            && result.report.hits.len() == options.max_results
            && result.path_hits < options.max_results
        {
            let definitions = overflow_definitions(root, files, query, options, cancel)?;
            merge_definitions(&mut result, definitions, options.max_results);
        }
        return Ok(result);
    };
    let Ok(symbols) = snapshot.search(query, Some(crate::SymbolKind::Definition), 100) else {
        return Ok(result);
    };
    let mut definitions = Vec::new();
    let content: std::collections::HashMap<_, _> = result
        .report
        .hits
        .iter()
        .filter_map(|hit| hit.revision.map(|r| (&hit.path, r)))
        .collect();
    let mut current = std::collections::HashMap::new();
    for s in symbols {
        check_cancel(cancel)?;
        if !options.scope.contains(&s.path)
            || options.case_sensitive && !s.name.contains(query)
            || options.whole_word && !s.name.eq_ignore_ascii_case(query)
        {
            continue;
        }
        // A stale definition must never displace a live content hit.
        let Some(revision) = *current.entry(s.path.clone()).or_insert_with(|| {
            let revision = content.get(&s.path).copied().or_else(|| {
                crate::read_text(root, &s.path, options.max_file_bytes)
                    .ok()
                    .map(|text| crate::navigation::Revision::of(&text))
            })?;
            snapshot
                .matches_digest(&s.path, revision.bytes())
                .unwrap_or(false)
                .then_some(revision)
        }) else {
            continue;
        };
        definitions.push(SearchHit {
            kind: crate::HitKind::Definition,
            byte: s.column - 1,
            revision: Some(revision),
            path: s.path,
            line: s.line,
            column: s.column,
            matched: 0..s.name.len(),
            text: s.name,
        });
    }
    merge_definitions(&mut result, definitions, options.max_results);
    Ok(result)
}

fn overflow_definitions(
    root: &Path,
    files: &[PathBuf],
    query: &str,
    options: &SearchOptions,
    cancel: &AtomicBool,
) -> Result<Vec<SearchHit>> {
    // Skip ordinary calls and generated text before invoking the parser.
    // Only the language's symbol provider can promote a hit to a definition.
    let name = regex::escape(query);
    let keyword = r"\b(?:func(?:[ \t]*\([^\n)]*\))?|function|def|fn)[ \t]+&?";
    let body = r"[ \t]*\([^;\n{}]*\)[^;\n{}]*\{";
    let candidate =
        regex::RegexBuilder::new(&format!(r"(?m){keyword}{name}\b|(?:^|[ \t*&]){name}{body}"))
            .case_insensitive(!options.case_sensitive)
            .build()?;
    let exact = regex::RegexBuilder::new(&format!("^{name}$"))
        .case_insensitive(!options.case_sensitive)
        .build()?;
    let mut limits = options.clone();
    limits.max_results = limits.max_results.min(100);
    let limit = limits.max_results;
    let report = crate::files::scan_listed(
        root,
        files,
        &limits,
        cancel,
        Some(query),
        move |path, text, hits| {
            if !candidate.is_match(text) {
                return Ok(());
            }
            let Some(grammar) = crate::syntax::grammar(path) else {
                return Ok(());
            };
            let mut revision = None;
            // Unsupported or malformed documents still have usable text matches.
            let _ = crate::syntax::walk_symbols(
                grammar,
                text,
                cancel,
                |_| Ok(()),
                |name, kind, point, _| {
                    if hits.len() <= limit
                        && kind == crate::SymbolKind::Definition
                        && exact.is_match(name)
                    {
                        hits.push(SearchHit {
                            kind: crate::HitKind::Definition,
                            byte: point.column,
                            revision: Some(
                                *revision
                                    .get_or_insert_with(|| crate::navigation::Revision::of(text)),
                            ),
                            path: path.to_owned(),
                            line: point.row + 1,
                            column: point.column + 1,
                            matched: 0..name.len(),
                            text: name.to_owned(),
                        });
                    }
                    Ok(())
                },
            );
            check_cancel(cancel)
        },
    )?;
    Ok(report.hits)
}

fn merge_definitions(result: &mut Lookup, mut definitions: Vec<SearchHit>, limit: usize) {
    if definitions.is_empty() {
        return;
    }
    let mut seen = std::collections::HashSet::new();
    definitions.retain(|s| seen.insert((s.path.clone(), s.line, s.byte)));
    let hits = &mut result.report.hits;
    let mut text = hits.split_off(result.path_hits);
    // A single line can contain a definition, a call and a comment. Only
    // replace matches inside the indexed symbol, even for partial queries.
    let mut by_line = std::collections::HashMap::new();
    for (i, d) in definitions.iter().enumerate() {
        by_line
            .entry((d.path.clone(), d.line))
            .or_insert_with(Vec::new)
            .push((d.byte..d.byte + d.text.len(), i));
    }
    text.retain(|hit| {
        let Some((_, index)) = by_line
            .get(&(hit.path.clone(), hit.line))
            .and_then(|line| line.iter().find(|(range, _)| range.contains(&hit.byte)))
        else {
            return true;
        };
        let def = &mut definitions[*index];
        if def.revision != hit.revision {
            return true;
        }
        def.text.clone_from(&hit.text);
        def.matched = hit.matched.clone();
        false
    });
    result.symbol_hits = definitions.len().min(limit - result.path_hits);
    hits.extend(definitions);
    hits.append(&mut text);
    result.report.result_limit_reached |= hits.len() > limit;
    hits.truncate(limit);
}

#[cfg(test)]
mod category_tests {
    use super::*;
    use crate::{
        HitKind::{Comment, Definition, Reference},
        navigation::Role,
    };

    #[test]
    fn workbench_index_merges_only_the_definition_occurrence() {
        let repo = tempfile::tempdir().unwrap();
        assert!(
            std::process::Command::new("git")
                .current_dir(repo.path())
                .args(["init", "-q"])
                .status()
                .unwrap()
                .success()
        );
        let db = tempfile::tempdir().unwrap();
        let db = db.path().join("symbols.sqlite");
        let text = "fn target() { target(); /* target */ }";
        std::fs::write(repo.path().join("main.rs"), text).unwrap();
        let cancel = AtomicBool::new(false);
        let options = SearchOptions::default();
        crate::SymbolIndex::open(&db)
            .unwrap()
            .refresh(repo.path(), &options, &cancel)
            .unwrap();
        let page = project_search(
            repo.path(),
            &["main.rs".into()],
            "target",
            Some(&db),
            &options,
            &cancel,
        )
        .unwrap();
        assert_eq!(page.symbol_hits, 1);
        assert_eq!(
            page.report.hits.iter().map(|h| h.kind).collect::<Vec<_>>(),
            [Definition, Reference, Comment]
        );
        assert_eq!(
            page.report.hits.iter().map(|h| h.byte).collect::<Vec<_>>(),
            text.match_indices("target")
                .map(|(i, _)| i)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn workbench_categories_use_exact_match_even_in_mixed_lines() {
        let temp = tempfile::tempdir().unwrap();
        for (name, text) in [
            (
                "src.go",
                "package p\nfunc target() { target() /* target */ }",
            ),
            ("src.rs", "fn target() { target(); // target\n}"),
            ("src.js", "function target() { target(); /*\n target */ }"),
            ("src.ts", "function target() { target(); /* target */ }"),
            (
                "Src.java",
                "class Src { void target() { target(); // target\n} }",
            ),
            ("src.py", "def target():\n    target() # target"),
        ] {
            std::fs::write(temp.path().join(name), text).unwrap();
            let page = project_search(
                temp.path(),
                &[name.into()],
                "target",
                None,
                &SearchOptions::default(),
                &AtomicBool::new(false),
            )
            .unwrap();
            assert_eq!(
                page.report.hits.iter().map(|h| h.kind).collect::<Vec<_>>(),
                [Definition, Reference, Comment],
                "{name}"
            );
        }
        for path in [
            "src/a_test.go",
            "test_mod.py",
            "tests/run.rs",
            "x.spec.ts",
            "AppTest.java",
        ] {
            assert_eq!(Role::for_path(Path::new(path)), Some(Role::Test));
        }
        for path in [
            "generated/clientMockStore.ts",
            "mocks/foo.go",
            "mockThing.py",
        ] {
            assert_eq!(Role::for_path(Path::new(path)), Some(Role::Mock));
        }
    }
}
