//! Resolve the subset of CSS that maps to native Markdown elements.
use alula_platform::i18n::tr;
use anyhow::{Result, ensure};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Rules<'a>(BTreeMap<String, BTreeMap<&'a str, Value<'a>>>);
#[derive(Clone, Copy)]
struct Value<'a> {
    priority: (bool, usize),
    text: &'a str,
}

pub(super) fn tree(text: &str) -> Result<tree_sitter::Tree> {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&tree_sitter_css::LANGUAGE.into())?;
    parser
        .parse(text, None)
        .ok_or_else(|| anyhow::anyhow!(tr("无法解析 CSS")))
}

fn normalize(raw: &str) -> Option<String> {
    let raw = raw.replace('>', " ");
    let mut parts = raw.split_whitespace().peekable();
    let mut container = None;
    while let Some(&part) = parts.peek() {
        container = Some(match part {
            "body" | "html" | ":root" => part,
            ".markdown-body" | ".markdown" | "article" | "#write" | ".markdown-preview-view" => {
                ".markdown-body"
            }
            _ => break,
        });
        parts.next();
    }
    let name = parts.collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return container.map(str::to_owned);
    }
    let key = match name.as_str() {
        "a" | "p a" => "a",
        "p"
        | "blockquote"
        | "code"
        | "mark"
        | "pre"
        | ".md-fences"
        | "table"
        | "thead"
        | "th"
        | "td"
        | "table tr"
        | "table td"
        | "table th"
        | "table tr td"
        | "table tr th"
        | "table tr:nth-child(2n)"
        | "table tr:nth-child(even)"
        | "h1"
        | "h2"
        | "h3"
        | "h4"
        | "h5"
        | "h6" => name.as_str(),
        "table thead tr th" | "thead tr th" | "thead th" | "table thead th" => "table tr th",
        "table tbody tr td" | "tbody tr td" | "table tbody td" => "table tr td",
        "table tbody tr:nth-child(even)"
        | "tbody tr:nth-child(even)"
        | "table tbody tr:nth-child(2n)" => "table tr:nth-child(even)",
        "p code" | "code:not(pre code)" => "code",
        "pre code" => "pre",
        "blockquote p" => "blockquote",
        _ => return None,
    };
    Some(key.to_owned())
}

fn selectors(node: tree_sitter::Node, text: &str, parents: &[String]) -> Result<Vec<String>> {
    let mut out = vec![];
    for sel in node.named_children(&mut node.walk()) {
        let raw = &text[sel.byte_range()];
        ensure!(raw.len() <= 4096, tr("主题选择器过长"));
        for parent in parents {
            let s = if raw.contains('&') {
                raw.replace('&', parent)
            } else {
                format!("{parent} {raw}")
            };
            ensure!(s.len() <= 8192, tr("嵌套选择器过长"));
            let s = s.trim();
            if let Some((prefix, group)) = s.split_once(":is(").or_else(|| s.split_once(":where("))
                && let Some(group) = group.strip_suffix(')')
            {
                for tag in group.split(',') {
                    ensure!(out.len() < 128, tr("选择器组合过多"));
                    out.push(format!("{prefix}{}", tag.trim()));
                }
            } else {
                ensure!(out.len() < 128, tr("选择器组合过多"));
                out.push(s.to_owned());
            }
        }
    }
    Ok(out)
}

impl<'a> Rules<'a> {
    pub(super) fn parse(text: &'a str, dark: bool) -> Result<Self> {
        let mut out = Self::default();
        out.walk(tree(text)?.root_node(), text, &[String::new()], dark, 0)?;
        Ok(out)
    }
    fn walk(
        &mut self,
        node: tree_sitter::Node,
        text: &'a str,
        parents: &[String],
        dark: bool,
        depth: usize,
    ) -> Result<()> {
        ensure!(depth < 24, tr("CSS 嵌套层级过多"));
        let targets = parents
            .iter()
            .filter_map(|s| {
                let rank = s.matches('#').count() * 100
                    + s.matches(['.', ':']).count() * 10
                    + s.split_whitespace().count();
                Some((normalize(s)?, rank))
            })
            .collect::<Vec<_>>();
        for item in node.named_children(&mut node.walk()) {
            match item.kind() {
                "declaration" if !item.has_error() => {
                    let Some((key, v)) = text[item.byte_range()].split_once(':') else {
                        continue;
                    };
                    let v = v.trim_end_matches(';').trim();
                    let val = Value {
                        priority: (v.ends_with("!important"), 0),
                        text: v.trim_end_matches("!important").trim(),
                    };
                    if val.text.is_empty() || val.text.contains("url(") {
                        continue;
                    }
                    for (selector, rank) in &targets {
                        let map = self.0.entry(selector.clone()).or_default();
                        let mut val = val;
                        val.priority.1 = *rank;
                        if map
                            .get(key.trim())
                            .is_none_or(|old| old.priority <= val.priority)
                        {
                            map.insert(key.trim(), val);
                        }
                    }
                }
                "rule_set" => {
                    if let (Some(names), Some(block)) = (item.named_child(0), item.named_child(1)) {
                        self.walk(
                            block,
                            text,
                            &selectors(names, text, parents)?,
                            dark,
                            depth + 1,
                        )?;
                    }
                }
                "media_statement" | "at_rule" => {
                    let Some(block) = item
                        .named_children(&mut item.walk())
                        .find(|n| n.kind() == "block")
                    else {
                        continue;
                    };
                    let query = text[item.start_byte()..block.start_byte()]
                        .split_whitespace()
                        .collect::<String>()
                        .to_ascii_lowercase();
                    if matches!(query.as_str(), "@mediascreen" | "@mediaall")
                        || query.starts_with("@layer")
                        || ["@media", "@mediascreenand"].iter().any(|prefix| {
                            query.strip_prefix(prefix)
                                == Some(if dark {
                                    "(prefers-color-scheme:dark)"
                                } else {
                                    "(prefers-color-scheme:light)"
                                })
                        })
                    {
                        self.walk(block, text, parents, dark, depth + 1)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub(super) fn get(&self, selectors: &[&str], keys: &[&str]) -> Option<String> {
        let (scope, value) = selectors.iter().find_map(|s| {
            let map = self.0.get(*s)?;
            keys.iter().find_map(|k| map.get(k).map(|v| (*s, v.text)))
        })?;
        let mut v = value.to_owned();
        for _ in 0..16 {
            let Some(start) = v.rfind("var(") else {
                return Some(v);
            };
            let end = v[start..].find(')')? + start;
            let args = &v[start + 4..end];
            let (key, fallback) = args
                .split_once(',')
                .map_or((args, None), |(k, d)| (k, Some(d.trim())));
            let repl = [scope, ".markdown-body", "body", ":root", "html"]
                .iter()
                .find_map(|s| self.0.get(*s)?.get(key.trim()).map(|v| v.text))
                .or(fallback)?
                .to_owned();
            if v.len() + repl.len() > 16384 {
                return None;
            }
            v.replace_range(start..=end, &repl);
        }
        None
    }
}
