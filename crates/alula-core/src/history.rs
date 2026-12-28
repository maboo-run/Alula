use crate::{Repository, path_args, validate_path};
use alula_platform::i18n::tr;
use alula_platform::tf;
use anyhow::{Context, Result, ensure};
use std::path::Path;

pub(super) const LOG_FORMAT: &str = "--format=%H%x00%P%x00%an%x00%ae%x00%aI%x00%s%x00%b";

#[derive(Clone, Debug)]
pub struct Commit {
    pub id: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    pub date: String,
    pub subject: String,
    pub body: String,
}

#[derive(Clone, Debug, Default)]
pub struct BlameLine {
    pub line: usize,
    pub original_line: usize,
    pub original_path: Option<std::path::PathBuf>,
    pub id: String,
    pub author: String,
    pub date: String,
    pub summary: String,
    pub uncommitted: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Comparison {
    pub old: String,
    pub new: String,
    pub merge_base: Option<String>,
    pub ahead: usize,
    pub behind: usize,
}

impl Repository {
    pub fn history(&self, skip: usize, limit: usize) -> Result<Vec<Commit>> {
        self.history_at("HEAD", skip, limit)
    }

    pub fn history_at(&self, revision: &str, skip: usize, limit: usize) -> Result<Vec<Commit>> {
        let Some(revision_id) = self.optional_resolve(revision, "commit")? else {
            ensure!(revision == "HEAD", "Git history revision does not exist");
            return Ok(Vec::new());
        };
        let skip = format!("--skip={skip}");
        let count = format!("--max-count={}", limit.min(1000));
        let output = self.git(&["log", "-z", LOG_FORMAT, &skip, &count, &revision_id, "--"])?;
        parse_log(&output)
    }

    /// Track the inclusive, one-based range backwards through the selected
    /// revision. Git supplies the original coordinates for each historical hunk.
    pub fn line_changes(
        &self,
        revision: &str,
        path: &Path,
        start: usize,
        end: usize,
    ) -> Result<Vec<(Commit, String)>> {
        validate_path(path)?;
        ensure!(start > 0 && end >= start, tr("行号超出文件范围"));
        let id = self.resolve(revision, "commit")?;
        let lines = format!(
            "{start},{end}:{}",
            path.to_str().context(tr("文件路径不是 UTF-8"))?
        );
        // NUL framing keeps commit messages independent of patch syntax.
        let format = format!(
            "--format=%x00{}%x00",
            LOG_FORMAT.trim_start_matches("--format=")
        );
        let bytes = self.git(&[
            "-c",
            "core.quotePath=false",
            "log",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-notes",
            "--no-show-signature",
            &format,
            "-p",
            "-L",
            &lines,
            &id,
        ])?;
        let fields: Vec<_> = bytes.split(|b| *b == 0).skip(1).collect();
        fields
            .chunks(8)
            .map(|record| {
                ensure!(record.len() == 8, "Invalid Git line history");
                Ok((
                    commit_from_fields(&record[..7])?,
                    String::from_utf8_lossy(record[7]).into_owned(),
                ))
            })
            .collect()
    }

    pub fn commit_details(&self, revision: &str) -> Result<Commit> {
        self.history_at(revision, 0, 1)?
            .into_iter()
            .next()
            .context("Commit does not exist")
    }

    /// Check both tips before reusing a previously pinned file list and diff.
    pub fn comparison_is_current(&self, saved: &Comparison, old: &str, new: &str) -> Result<bool> {
        Ok(self.resolve(old, "commit")? == saved.old && self.resolve(new, "commit")? == saved.new)
    }

    pub fn compare(&self, old: &str, new: &str) -> Result<Comparison> {
        let old = self.resolve(old, "commit")?;
        let new = self.resolve(new, "commit")?;
        let base = self.run(&["merge-base", &old, &new], None, &[0, 1])?;
        let (behind, ahead) = self.commit_counts(&old, &new)?;
        Ok(Comparison {
            old,
            new,
            merge_base: if base.is_empty() {
                None
            } else {
                Some(String::from_utf8(base)?.trim().into())
            },
            ahead,
            behind,
        })
    }

    /// Both revisions are object IDs pinned by the caller. Return the number
    /// of commits exclusive to each side in the order supplied.
    pub(super) fn commit_counts(&self, old: &str, new: &str) -> Result<(usize, usize)> {
        if old == new {
            return Ok((0, 0));
        }
        let range = format!("{old}...{new}");
        let counts =
            String::from_utf8(self.git(&["rev-list", "--left-right", "--count", &range, "--"])?)?;
        let (behind, ahead) = counts
            .trim_end()
            .split_once('\t')
            .context("Invalid Git comparison count")?;
        Ok((behind.parse()?, ahead.parse()?))
    }

    /// Attribute one row of the exact displayed bytes, including unsaved or
    /// uncommitted lines, without changing the index or reading a newer edit.
    pub fn blame_line(&self, path: &Path, displayed: &[u8], line: usize) -> Result<BlameLine> {
        self.validate_worktree_path(path)?;
        ensure!(
            line > 0 && line <= displayed.split_inclusive(|b| *b == b'\n').count(),
            tr("行号超出文件范围")
        );
        let range = format!("{line},{line}");
        let args = path_args(
            &[
                "-c",
                "core.quotePath=false",
                "blame",
                "--porcelain",
                "--encoding=UTF-8",
                "--contents",
                "-",
                "-L",
                &range,
                "--",
            ],
            path,
        );
        let output = self.run_os(&args, Some(displayed), &[0])?;
        parse_blame(&output.stdout)?
            .into_iter()
            .find(|item| item.line == line)
            .context(tr("未找到当前行的提交记录"))
    }

    pub fn blame(&self, path: &Path, revision: Option<&str>) -> Result<Vec<BlameLine>> {
        validate_path(path)?;
        let revision = revision
            .map(|value| self.resolve(value, "commit"))
            .transpose()?;
        let mut args = vec![
            "-c",
            "core.quotePath=false",
            "blame",
            "--porcelain",
            "--encoding=UTF-8",
        ];
        if let Some(revision) = revision.as_deref() {
            args.push(revision);
        } else {
            self.validate_worktree_path(path)?;
        }
        args.push("--");
        let output = self.run_os(&path_args(&args, path), None, &[0])?.stdout;
        parse_blame(&output)
    }
}

pub(super) fn parse_log(output: &[u8]) -> Result<Vec<Commit>> {
    if output.is_empty() {
        return Ok(Vec::new());
    }
    let fields: Vec<_> = output
        .strip_suffix(&[0])
        .unwrap_or(output)
        .split(|&byte| byte == 0)
        .collect();
    fields.chunks(7).map(commit_from_fields).collect()
}

fn commit_from_fields(fields: &[&[u8]]) -> Result<Commit> {
    ensure!(fields.len() == 7, "Invalid Git commit record");
    let field = |index: usize| String::from_utf8_lossy(fields[index]).into_owned();
    Ok(Commit {
        id: field(0),
        parents: field(1).split_whitespace().map(str::to_owned).collect(),
        author: field(2),
        email: field(3),
        date: field(4),
        subject: field(5),
        body: field(6),
    })
}

fn parse_blame(output: &[u8]) -> Result<Vec<BlameLine>> {
    let text = String::from_utf8_lossy(output);
    let mut lines = text.split_terminator('\n');
    // --porcelain emits metadata once per commit, even across disjoint
    // groups. Keep only the last row index, including its original filename.
    let mut previous = std::collections::HashMap::new();
    let mut blame: Vec<BlameLine> = Vec::new();
    while let Some(header) = lines.next() {
        let mut fields = header.split_ascii_whitespace();
        let id = fields.next().context("Missing blame object id")?;
        let original_line = fields.next().context("Missing original line")?.parse()?;
        let line = fields
            .next()
            .context("Missing blame line number")?
            .parse()?;
        let mut record = match previous.insert(id, blame.len()) {
            Some(i) => blame[i].clone(),
            None => BlameLine {
                id: id.to_owned(),
                uncommitted: id.bytes().all(|byte| byte == b'0'),
                ..Default::default()
            },
        };
        record.line = line;
        record.original_line = original_line;
        for field in lines.by_ref() {
            if field.starts_with('\t') {
                break;
            }
            if let Some(author) = field.strip_prefix("author ") {
                record.author = author.to_owned();
            } else if let Some(name) = field.strip_prefix("filename ") {
                // Quoted control characters and opaque names require byte dequoting.
                // Leave them unknown instead of routing to another file.
                record.original_path = (!name.starts_with('"')
                    && !name.contains(char::REPLACEMENT_CHARACTER)
                    && validate_path(Path::new(name)).is_ok())
                .then(|| name.into());
            } else if let Some(time) = field.strip_prefix("author-time ") {
                record.date = time.to_owned();
            } else if let Some(summary) = field.strip_prefix("summary ") {
                record.summary = summary.to_owned();
            }
        }
        blame.push(record);
    }
    Ok(blame)
}

impl Repository {
    /// Authors belong to the file on each side, not necessarily to the
    /// tip commit. The index and worktree have no author until committed.
    pub fn file_authors(&self, target: &crate::DiffTarget, path: &Path) -> Result<[String; 2]> {
        use crate::DiffTarget::*;
        validate_path(path)?;
        let author = |rev: &str| -> Result<String> {
            let Some(id) = self.optional_resolve(rev, "commit")? else {
                return Ok(tr("无此文件").into());
            };
            let out = self.git_path(
                &["log", "-1", "--no-renames", "--format=%an", &id, "--"],
                path,
            )?;
            let name = String::from_utf8_lossy(&out).trim_end().to_owned();
            Ok(if name.is_empty() {
                tr("无此文件").into()
            } else {
                name
            })
        };
        Ok(match target {
            Between { old, new } => [author(old)?, author(new)?],
            Commit(rev) => {
                let id = self.resolve(rev, "commit")?;
                [author(&format!("{id}^1"))?, author(&id)?]
            }
            Working | Staged => {
                let pending = matches!(target, Working)
                    && self
                        .status()?
                        .iter()
                        .any(|c| c.path == path && c.in_scope(true));
                [
                    if pending {
                        tr("未提交").into()
                    } else {
                        author("HEAD")?
                    },
                    tr("未提交").into(),
                ]
            }
        })
    }
}

impl Repository {
    pub fn blame_displayed(&self, path: &Path, displayed: &[u8]) -> Result<Vec<BlameLine>> {
        self.validate_worktree_path(path)?;
        let args = path_args(
            &[
                "-c",
                "core.quotePath=false",
                "blame",
                "--porcelain",
                "--no-textconv",
                "--encoding=UTF-8",
                "--contents",
                "-",
                "--",
            ],
            path,
        );
        parse_blame(&self.run_os(&args, Some(displayed), &[0])?.stdout)
    }
    fn identity(&self, key: &str) -> Result<String> {
        let line = String::from_utf8(self.git(&["var", key])?)?;
        // Git appends the unix time and timezone to each ident.
        let end = line.rfind('>').context(tr("Git 身份不可用"))?;
        Ok(line[..=end].to_owned())
    }

    pub fn user_identities(&self) -> [Option<String>; 2] {
        ["GIT_AUTHOR_IDENT", "GIT_COMMITTER_IDENT"].map(|key| self.identity(key).ok())
    }

    pub fn personal_branch_base(&self) -> Result<Option<String>> {
        let default = String::from_utf8(self.run(
            &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
            None,
            &[0, 1],
        )?)?;
        let refs = self.references()?;
        Ok([
            default.trim(),
            "refs/remotes/origin/main",
            "refs/remotes/origin/master",
            "refs/heads/main",
            "refs/heads/master",
        ]
        .into_iter()
        .find(|name| refs.iter().any(|r| r.name == *name))
        .map(str::to_owned))
    }

    /// Match the configured identity on commits introduced by this branch.
    pub fn personal_branch_commits(&self) -> Result<std::collections::HashSet<String>> {
        let identity = self.identity("GIT_AUTHOR_IDENT")?;
        let email = identity
            .rsplit_once('<')
            .and_then(|(_, v)| v.strip_suffix('>'))
            .context(tr("Git 作者邮箱不可用"))?;
        let Some(base) = self.personal_branch_base()? else {
            return Ok(Default::default());
        };
        let output = self.git(&[
            "log",
            "--format=%H%x00%ae",
            "HEAD",
            &format!("^{base}"),
            "--",
        ])?;
        Ok(String::from_utf8_lossy(&output)
            .lines()
            .filter_map(|line| {
                let (id, author) = line.split_once('\0')?;
                author.eq_ignore_ascii_case(email).then(|| id.to_owned())
            })
            .collect())
    }
}

/// A log page must use the same roots as the first page, even after a fetch.
/// Never walk internal refs such as notes, stash or bisect.
#[derive(Debug, Default)]
pub struct HistoryScope {
    tips: Vec<String>,
    labels: std::collections::HashMap<String, Vec<String>>,
}
impl HistoryScope {
    pub fn labels(&self, id: &str) -> &[String] {
        self.labels.get(id).map_or(&[], Vec::as_slice)
    }
}
impl Repository {
    pub fn history_scope(&self, revision: Option<&str>) -> Result<HistoryScope> {
        let mut scope = HistoryScope::default();
        let refs=self.git(&[
            "for-each-ref",
            "--format=%(objecttype) %(objectname) %(*objecttype) %(*objectname) %(refname) %(symref)",
            "refs/heads","refs/remotes","refs/tags",
        ])?;
        for line in String::from_utf8_lossy(&refs).lines() {
            let fields = line.split(' ').collect::<Vec<_>>();
            let [kind, id, peeled_kind, peeled, name, ""] = fields.as_slice() else {
                continue;
            };
            let oid = match (*kind, *peeled_kind) {
                ("commit", _) => *id,
                (_, "commit") => *peeled,
                _ => continue,
            };
            let label = name
                .strip_prefix("refs/heads/")
                .or_else(|| name.strip_prefix("refs/remotes/"))
                .map(str::to_owned)
                .unwrap_or_else(|| tf!("标签 {}", "Tag {}", name.trim_start_matches("refs/tags/")));
            scope.labels.entry(oid.into()).or_default().push(label);
        }
        if revision == Some("HEAD") {
            scope.tips.extend(self.optional_resolve("HEAD", "commit")?);
        } else if let Some(rev) = revision {
            scope.tips.push(self.resolve(rev, "commit")?);
        } else {
            if let Some(id) = self.optional_resolve("HEAD", "commit")? {
                scope.tips.push(id);
            }
            scope.tips.extend(scope.labels.keys().cloned());
            scope.tips.sort();
            scope.tips.dedup();
        }
        Ok(scope)
    }

    pub fn history_page(
        &self,
        scope: &HistoryScope,
        skip: usize,
        limit: usize,
        query: &str,
    ) -> Result<Vec<Commit>> {
        if scope.tips.is_empty() || limit == 0 {
            return Ok(vec![]);
        }
        let query = query.trim();
        if let Some(filter) = query.strip_prefix("lines:") {
            let (range, path) = filter.split_once(':').context(tr("请指定行号和文件路径"))?;
            validate_path(Path::new(path))?;
            let (start, end) = range.split_once('-').context(tr("请指定起止行号"))?;
            let (start, end) = (start.parse::<usize>()?, end.parse::<usize>()?);
            ensure!(start > 0 && end >= start, tr("行号范围无效"));
            ensure!(scope.tips.len() == 1, tr("行历史需要选定一个分支或提交"));
            let output = self.git(&[
                "log",
                "-z",
                LOG_FORMAT,
                "--no-patch",
                &format!("--skip={skip}"),
                &format!("--max-count={}", limit.min(1000)),
                "-L",
                &format!("{start},{end}:{path}"),
                &scope.tips[0],
            ])?;
            return parse_log(&output);
        }
        if !query.is_empty()
            && !["author:", "since:", "path:"]
                .iter()
                .any(|prefix| query.starts_with(prefix))
        {
            return self.search_history(scope, skip, limit.min(1000), query);
        }
        let skip = format!("--skip={skip}");
        let count = format!("--max-count={}", limit.min(1000));
        let mut args = vec![
            "log",
            "--date-order",
            "-z",
            LOG_FORMAT,
            &skip,
            &count,
            "--stdin",
            "--fixed-strings",
            "--regexp-ignore-case",
        ];
        let option;
        if let Some(path) = query.strip_prefix("path:") {
            validate_path(Path::new(path))?;
            args.extend(["--", path]);
        } else {
            if !query.is_empty() {
                option = if let Some(author) = query.strip_prefix("author:") {
                    format!("--author={author}")
                } else if let Some(date) = query.strip_prefix("since:") {
                    format!("--since={date}")
                } else {
                    format!("--grep={query}")
                };
                args.push(&option);
            }
            args.push("--");
        }
        let input = scope.tips.join("\n") + "\n";
        let output = self.run(&args, Some(input.as_bytes()), &[0])?;
        parse_log(&output)
    }

    // Git combines --author and --grep with AND. Union their IDs, then
    // paginate once in the same frozen graph order as the unfiltered list.
    fn search_history(
        &self,
        scope: &HistoryScope,
        skip: usize,
        limit: usize,
        query: &str,
    ) -> Result<Vec<Commit>> {
        use std::collections::HashSet;
        let input = scope.tips.join("\n") + "\n";
        let count = format!("--max-count={}", skip.saturating_add(limit));
        let mut ids = HashSet::new();
        let mut longest = (0, Vec::new());
        for filter in [format!("--author={query}"), format!("--grep={query}")] {
            let output = self.run(
                &[
                    "log",
                    "--date-order",
                    "--format=%H",
                    "--fixed-strings",
                    "--regexp-ignore-case",
                    &count,
                    &filter,
                    "--stdin",
                    "--",
                ],
                Some(input.as_bytes()),
                &[0],
            )?;
            let mut matches = 0;
            for id in std::str::from_utf8(&output)?.lines() {
                ids.insert(id.to_owned());
                matches += 1;
            }
            if matches > longest.0 {
                longest = (matches, output);
            }
        }
        let prefix =
            (4..=64).contains(&query.len()) && query.bytes().all(|c| c.is_ascii_hexdigit());
        if ids.is_empty() && !prefix {
            return Ok(vec![]);
        }
        let q = query.to_ascii_lowercase();
        // If one sorted result covers the other, avoid materializing all
        // reachable hashes. This is common for name-only or email searches.
        let order = if !prefix && longest.0 == ids.len() {
            longest.1
        } else {
            self.run(
                &["rev-list", "--date-order", "--stdin"],
                Some(input.as_bytes()),
                &[0],
            )?
        };
        let selected = std::str::from_utf8(&order)?
            .lines()
            .filter(|id| ids.contains(*id) || (prefix && id.starts_with(&q)))
            .skip(skip)
            .take(limit)
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return Ok(vec![]);
        }
        let input = selected.join("\n") + "\n";
        parse_log(&self.run(
            &[
                "log",
                "--no-walk=unsorted",
                "-z",
                LOG_FORMAT,
                "--stdin",
                "--",
            ],
            Some(input.as_bytes()),
            &[0],
        )?)
    }

    pub fn diff_blame(
        &self,
        target: &crate::DiffTarget,
        path: &Path,
        bytes: [&[u8]; 2],
    ) -> [Result<Vec<BlameLine>>; 2] {
        use crate::DiffTarget::*;
        let revisions = match target {
            Between { old, new } => [Some(old.clone()), Some(new.clone())],
            Commit(id) => [Some(format!("{id}^1")), Some(id.clone())],
            Staged => [Some("HEAD".into()), None],
            Working => [None, None],
        };
        [0, 1].map(|side| {
            if bytes[side].is_empty() {
                return Ok(vec![]);
            }
            if let Some(rev) = &revisions[side] {
                self.blame(path, Some(rev))
            } else {
                let lines = self.blame_displayed(path, bytes[side]);
                // With no HEAD blob, Git has no base to blame. Only then is
                // every displayed line known to be uncommitted.
                if lines.is_err() && self.object_content("HEAD", path)?.is_none() {
                    return Ok(bytes[side]
                        .split_inclusive(|b| *b == b'\n')
                        .enumerate()
                        .map(|(i, _)| BlameLine {
                            line: i + 1,
                            original_line: i + 1,
                            uncommitted: true,
                            ..Default::default()
                        })
                        .collect());
                }
                lines
            }
        })
    }
}

impl Repository {
    /// Conflict labels are not revisions. Resolve the operation's commit and
    /// verify its blob against the displayed index stage before blaming it.
    pub fn conflict_blame(
        &self,
        path: &Path,
        incoming: bool,
        text: &[u8],
    ) -> Result<Vec<BlameLine>> {
        if text.is_empty() {
            return Ok(Vec::new());
        }
        let refs: &[&str] = if incoming {
            &["MERGE_HEAD", "REBASE_HEAD", "CHERRY_PICK_HEAD"]
        } else {
            &["HEAD"]
        };
        for name in refs {
            if let Some(id) = self.optional_resolve(name, "commit")?
                && self.object_content(&id, path)?.as_deref() == Some(text)
            {
                return self.blame(path, Some(&id));
            }
        }
        // Index stages can also come from a stash or a manually assembled
        // merge. Only attribute an exact, unambiguous blob at the same path.
        let hash = self.run(&["hash-object", "--stdin"], Some(text), &[0])?;
        let hash = std::str::from_utf8(&hash)?.trim();
        let log = self.git_path(
            &[
                "log",
                "--all",
                "-64",
                "--format=%H",
                "--raw",
                "--no-abbrev",
                "--no-renames",
                "--no-color",
                "--",
            ],
            path,
        )?;
        let mut commit = None;
        let mut found = None;
        for line in String::from_utf8_lossy(&log).lines() {
            if line.len() == hash.len() && line.bytes().all(|b| b.is_ascii_hexdigit()) {
                commit = Some(line);
            } else if line.starts_with(':')
                && line.split_ascii_whitespace().nth(3) == Some(hash)
                && let Some(id) = commit.take()
            {
                anyhow::ensure!(found.is_none(), tr("此版本对应多个提交"));
                found = Some(id.to_owned());
            }
        }
        if let Some(id) = found
            && self.object_content(&id, path)?.as_deref() == Some(text)
        {
            return self.blame(path, Some(&id));
        }
        anyhow::bail!(tr("无法核对此侧的提交版本"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_blame_reuses_commit_metadata_across_groups_but_respects_file_changes() {
        let rows = parse_blame(
            b"a 8 1 2\nauthor A\nauthor-time 123\nsummary first\nfilename old.txt\n\t1\na 9 2\n\t2\n\
              b 1 3 1\nauthor B\nfilename new.txt\n\t3\na 12 4 1\n\t4\n\
              a 4 5 1\nfilename next.txt\n\t5\na 6 6 1\nfilename \"quoted\"\n\t6\n",
        ).unwrap();
        assert_eq!(rows.len(), 6);
        for i in [0, 1, 3, 4, 5] {
            assert_eq!(rows[i].author, "A");
            assert_eq!(rows[i].date, "123");
            assert_eq!(rows[i].summary, "first");
            assert_eq!(rows[i].line, i + 1);
        }
        assert_eq!(rows[2].author, "B");
        assert_eq!(rows[3].original_line, 12);
        assert_eq!(rows[3].original_path.as_deref(), Some(Path::new("old.txt")));
        assert_eq!(
            rows[4].original_path.as_deref(),
            Some(Path::new("next.txt"))
        );
        assert_eq!(rows[5].original_path, None);
    }
}
