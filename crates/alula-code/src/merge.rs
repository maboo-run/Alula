use anyhow::{Context, Result, ensure};
use std::{ops::Range, path::Path};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConflictChoice {
    Ours,
    Theirs,
    Both,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConflictBlock {
    pub range: Range<usize>,
    pub ours: Range<usize>,
    pub base: Option<Range<usize>>,
    pub theirs: Range<usize>,
}

pub fn conflicts(text: &str) -> Result<Vec<ConflictBlock>> {
    let mut blocks = Vec::new();
    let mut open = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let end = offset + line.len();
        let marker = line.trim_end_matches(['\r', '\n']);
        let kind = marker.as_bytes().first().copied().unwrap_or_default();
        let width = marker.bytes().take_while(|&byte| byte == kind).count();
        let delimiter = width >= 7
            && matches!(kind, b'<' | b'|' | b'=' | b'>')
            && (marker.len() == width || (kind != b'=' && marker.as_bytes()[width] == b' '));
        if delimiter {
            if kind == b'<' {
                ensure!(open.is_none(), "nested conflict marker at byte {offset}");
                open = Some((
                    width,
                    ConflictBlock {
                        range: offset..0,
                        ours: end..0,
                        base: None,
                        theirs: 0..0,
                    },
                ));
            } else if kind != b'=' || open.is_some() {
                let (opening_width, block) = open
                    .as_mut()
                    .with_context(|| format!("unexpected conflict marker at byte {offset}"))?;
                ensure!(
                    *opening_width == width,
                    "conflict marker width mismatch at byte {offset}"
                );
                match kind {
                    b'|' => {
                        ensure!(
                            block.base.is_none() && block.theirs.start == 0,
                            "misplaced base marker at byte {offset}"
                        );
                        block.ours.end = offset;
                        block.base = Some(end..0);
                    }
                    b'=' => {
                        ensure!(
                            block.theirs.start == 0,
                            "duplicate separator at byte {offset}"
                        );
                        if let Some(base) = &mut block.base {
                            base.end = offset;
                        } else {
                            block.ours.end = offset;
                        }
                        block.theirs.start = end;
                    }
                    b'>' => {
                        ensure!(
                            block.theirs.start != 0,
                            "missing separator before byte {offset}"
                        );
                        block.theirs.end = offset;
                        block.range.end = end;
                        blocks.push(open.take().unwrap().1);
                    }
                    _ => unreachable!(),
                }
            }
        }
        offset = end;
    }
    ensure!(open.is_none(), "unterminated conflict");
    Ok(blocks)
}

pub fn resolve_conflict(
    text: &str,
    block: &ConflictBlock,
    choice: ConflictChoice,
) -> Result<String> {
    ensure!(
        conflicts(text)?.contains(block),
        "conflict block no longer matches the source"
    );
    let mut resolved = String::with_capacity(text.len());
    resolved.push_str(&text[..block.range.start]);
    if matches!(choice, ConflictChoice::Ours | ConflictChoice::Both) {
        resolved.push_str(&text[block.ours.clone()]);
    }
    if matches!(choice, ConflictChoice::Theirs | ConflictChoice::Both) {
        resolved.push_str(&text[block.theirs.clone()]);
    }
    resolved.push_str(&text[block.range.end..]);
    Ok(resolved)
}

pub fn save_checked(path: &Path, original: &str, replacement: &str) -> Result<()> {
    let path = std::path::absolute(path)?;
    let (anchor, relative) = path
        .ancestors()
        .last()
        .and_then(|root| {
            path.strip_prefix(root)
                .ok()
                .map(|relative| (root, relative))
        })
        .context("missing path root")?;
    save_checked_in(anchor, relative, original, replacement)
}

pub fn save_checked_in(root: &Path, path: &Path, original: &str, replacement: &str) -> Result<()> {
    use std::path::Component;
    for part in path.components() {
        let Component::Normal(name) = part else {
            anyhow::bail!("path must be repository relative");
        };
        ensure!(!name.eq_ignore_ascii_case(".git"), "Git metadata path");
    }
    alula_platform::fs::replace_checked(root, path, original.as_bytes(), replacement.as_bytes())
}
