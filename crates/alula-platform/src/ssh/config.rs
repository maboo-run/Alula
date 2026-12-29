//! Read display hints from user SSH configs, without invoking SSH or evaluating
//! Match exec. The actual connection always uses the alias and system OpenSSH.
use crate::tf;
use anyhow::{Context, Result, ensure};
use glob::{MatchOptions, Pattern, glob_with};
use std::{
    collections::HashSet,
    fs,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Host {
    pub alias: String,
    pub hostname: String,
    pub user: String,
    pub port: String,
    pub identity_file: String,
}

pub fn default_path() -> Result<PathBuf> {
    let dirs = directories::BaseDirs::new()
        .context(tf!("找不到用户主目录", "Cannot locate the home directory"))?;
    Ok(dirs.home_dir().join(".ssh").join("config"))
}

fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && !s.starts_with('-')
        && (!s.contains(':') || s.parse::<std::net::Ipv6Addr>().is_ok())
        && s.chars().all(|c| c.is_alphanumeric() || "._-:".contains(c))
}

pub fn validate_alias(alias: &str) -> Result<()> {
    ensure!(
        safe_name(alias),
        tf!(
            "请输入有效的 SSH 别名，不含空格、通配符或前导短横线",
            "Enter an SSH alias without spaces, wildcards or a leading hyphen"
        )
    );
    Ok(())
}

// SSH config has its own quoting syntax. In particular, '=' separates the
// keyword from its argument only, and a quoted '#' belongs to the value.
fn directive(line: &str) -> (&str, &str) {
    let line = line.trim_start();
    let (key, rest) = line.split_at(line.find([' ', '\t', '=']).unwrap_or(line.len()));
    let rest = rest.trim_start();
    (key, rest.strip_prefix('=').unwrap_or(rest).trim_start())
}

fn words(args: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut chars = args.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars
                .peek()
                .is_some_and(|v| matches!(v, '"' | '\'' | '\\' | ' ' | '\t' | '#')) =>
            {
                word.push(chars.next().unwrap());
            }
            '\'' | '"' if quote.is_none() => quote = Some(c),
            _ if quote == Some(c) => quote = None,
            '#' if quote.is_none() && word.is_empty() => break,
            ' ' | '\t' if quote.is_none() => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            _ => word.push(c),
        }
    }
    if quote.is_none() && !word.is_empty() {
        words.push(word);
    }
    words
}

type Patterns = Vec<(bool, Pattern)>;

fn matches(patterns: &Patterns, name: &str) -> bool {
    let mut included = false;
    for (negative, pattern) in patterns {
        if pattern.matches_with(name, MatchOptions::default()) {
            if *negative {
                return false;
            }
            included = true;
        }
    }
    included
}

enum Rule {
    Scope(Patterns),
    Include(Vec<Rule>),
    Value(String, String),
}

// Includes inherit their parent's active scope; Host within an included file
// does not change the scope after returning to the including file.
fn apply(rules: &[Rule], host: &mut Host) -> bool {
    let mut declared = false;
    let mut active = true;
    for rule in rules {
        match rule {
            Rule::Scope(patterns) => {
                active = matches(patterns, &host.alias);
                declared |= active
                    && patterns.iter().any(|(negative, p)| {
                        !negative && p.as_str().eq_ignore_ascii_case(&host.alias)
                    });
            }
            Rule::Include(children) if active => declared |= apply(children, host),
            Rule::Value(key, value) if active => {
                let field = match key.as_str() {
                    "hostname" => &mut host.hostname,
                    "port" => &mut host.port,
                    "user" => &mut host.user,
                    _ => &mut host.identity_file,
                };
                if field.is_empty() {
                    field.clone_from(value);
                }
            }
            _ => {}
        }
    }
    declared
}

const MAX_SIZE: usize = 4 * 1024 * 1024;
const MAX_FILES: usize = 512;
const MAX_HOSTS: usize = 4096;

fn read(path: &Path, available: usize) -> Result<Option<String>> {
    // Config files can be symlinks into a dotfiles repository. Follow them
    // for discovery only. The regular-file check also rejects named pipes.
    let resolved = match fs::canonicalize(path) {
        Ok(p) => p,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let file = crate::fs::open_file(
        resolved
            .parent()
            .context("Invalid SSH configuration path")?,
        Path::new(
            resolved
                .file_name()
                .context("Invalid SSH configuration path")?,
        ),
    )?;
    let mut text = String::new();
    file.take(available as u64 + 1).read_to_string(&mut text)?;
    ensure!(
        text.len() <= available,
        tf!("SSH 配置文件过大", "SSH configuration is too large")
    );
    Ok(Some(text))
}

struct Config<'a> {
    root: &'a Path,
    remaining: usize,
    files: usize,
    aliases: Vec<String>,
    seen: HashSet<String>,
}

impl Config<'_> {
    fn parse(&mut self, text: &str, depth: usize) -> Result<Vec<Rule>> {
        self.files += 1;
        ensure!(
            depth < 16 && self.files <= MAX_FILES,
            tf!(
                "SSH 配置包含过多文件或存在循环引用",
                "Too many SSH includes or an include cycle"
            )
        );
        self.remaining -= text.len();
        let mut rules = Vec::new();
        for line in text.lines() {
            let (keyword, args) = directive(line);
            let keyword = keyword.to_ascii_lowercase();
            match keyword.as_str() {
                "host" => {
                    let names = words(args);
                    let patterns: Patterns = names
                        .iter()
                        .filter_map(|n| {
                            let value = n.strip_prefix('!').unwrap_or(n);
                            Some((n.starts_with('!'), Pattern::new(value).ok()?))
                        })
                        .collect();
                    for name in names {
                        if safe_name(&name) && self.seen.insert(name.to_ascii_lowercase()) {
                            ensure!(
                                self.aliases.len() < MAX_HOSTS,
                                tf!("SSH 主机数量过多", "Too many SSH hosts")
                            );
                            self.aliases.push(name);
                        }
                    }
                    rules.push(Rule::Scope(patterns));
                }
                "match" => {
                    // Never run configured commands or infer dynamic conditions.
                    let all = words(args)
                        .first()
                        .is_some_and(|v| v.eq_ignore_ascii_case("all"));
                    rules.push(Rule::Scope(if all {
                        vec![(false, Pattern::new("*")?)]
                    } else {
                        Vec::new()
                    }));
                }
                "include" => {
                    for pattern in words(args) {
                        self.include(&pattern, depth, &mut rules)?;
                    }
                }
                "user" | "hostname" | "port" | "identityfile" => {
                    if let Some(value) = words(args).into_iter().next() {
                        rules.push(Rule::Value(keyword, value));
                    }
                }
                _ => {}
            }
        }
        Ok(rules)
    }

    fn include(&mut self, pattern: &str, depth: usize, rules: &mut Vec<Rule>) -> Result<()> {
        // Relative paths always start at ~/.ssh, even in nested files.
        let pattern = if Path::new(pattern).is_absolute() {
            pattern.to_owned()
        } else {
            // Resolve only static home aliases, relative to the selected SSH
            // config. Never fetch arbitrary environment variables or run SSH.
            let (base, suffix) = match pattern.split_once(std::path::is_separator) {
                Some(("~" | "${HOME}" | "%d", suffix)) => {
                    (self.root.parent().unwrap_or(self.root), suffix)
                }
                _ => (self.root, pattern),
            };
            format!("{}/{}", Pattern::escape(&base.to_string_lossy()), suffix)
        };
        // OpenSSH has no recursive ** traversal.
        let mut pattern = pattern;
        while pattern.contains("**") {
            pattern = pattern.replace("**", "*");
        }
        let options = MatchOptions {
            require_literal_leading_dot: true,
            ..MatchOptions::new()
        };
        for path in glob_with(&pattern, options)? {
            let path = path?;
            if !path.is_file() {
                continue;
            }
            if let Some(text) = read(&path, self.remaining)? {
                rules.push(Rule::Include(self.parse(&text, depth + 1)?));
            }
        }
        Ok(())
    }
}

fn load<'a>(path: &'a Path, text: &str) -> Result<(Config<'a>, Vec<Rule>)> {
    let mut config = Config {
        root: path.parent().context("Invalid SSH configuration path")?,
        remaining: MAX_SIZE,
        files: 0,
        aliases: Vec::new(),
        seen: HashSet::new(),
    };
    let rules = config.parse(text, 0)?;
    Ok((config, rules))
}

pub fn hosts(path: &Path) -> Result<Vec<Host>> {
    let (config, rules) = load(path, &read(path, MAX_SIZE)?.unwrap_or_default())?;
    let mut hosts = Vec::new();
    for alias in config.aliases {
        let mut host = Host {
            alias,
            ..Host::default()
        };
        if !apply(&rules, &mut host) {
            continue;
        }
        if host.hostname.is_empty() {
            host.hostname.clone_from(&host.alias);
        }
        if host.port.is_empty() {
            host.port = "22".into();
        }
        hosts.push(host);
    }
    Ok(hosts)
}

fn stanza(host: &Host) -> Result<String> {
    validate_alias(&host.alias)?;
    ensure!(
        safe_name(&host.hostname),
        tf!("请输入主机名或 IP 地址", "Enter a host name or IP address")
    );
    ensure!(
        !host.user.starts_with('-')
            && host.user.len() <= 255
            && host
                .user
                .chars()
                .all(|c| c.is_alphanumeric() || "-_.@\\".contains(c)),
        tf!("请输入有效的 SSH 用户名", "Enter a valid SSH username")
    );
    ensure!(
        host.port.is_empty()
            || (host.port.bytes().all(|c| c.is_ascii_digit())
                && host.port.parse::<u16>().is_ok_and(|v| v > 0)),
        tf!("端口范围为 1 到 65535", "Port must be between 1 and 65535")
    );
    let key = &host.identity_file;
    ensure!(
        !key.chars().any(char::is_control) && !key.contains(['%', '$']) && key.len() <= 4096,
        tf!(
            "密钥路径不能包含控制字符、% 或 $",
            "The identity path cannot contain control characters, % or $"
        )
    );
    let mut text = format!("Host {}\n    HostName {}\n", host.alias, host.hostname);
    let quote = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    if !host.user.is_empty() {
        text.push_str(&format!("    User {}\n", quote(&host.user)));
    }
    if !host.port.is_empty() {
        text.push_str(&format!("    Port {}\n", host.port));
    }
    if !key.is_empty() {
        text.push_str(&format!("    IdentityFile \"{}\"\n", quote(key)));
    }
    Ok(text)
}

pub fn add_host(path: &Path, host: &Host) -> Result<()> {
    static WRITE: Mutex<()> = Mutex::new(());
    let mut text = stanza(host)?;
    let _write = WRITE.lock().unwrap_or_else(|p| p.into_inner());
    let root = path.parent().context("Invalid SSH configuration path")?;
    let mut dir = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dir.mode(0o700);
    }
    dir.recursive(true).create(root)?;
    ensure!(
        root.symlink_metadata()?.is_dir(),
        tf!(
            "SSH 配置目录为链接，请手动修改",
            "Edit the linked SSH configuration directory manually"
        )
    );
    let original = read(path, MAX_SIZE)?;
    if let Some(original) = original {
        let metadata = path.symlink_metadata()?;
        ensure!(
            metadata.is_file() && !metadata.permissions().readonly(),
            tf!(
                "SSH 配置为链接或只读，请手动修改",
                "Edit the linked or read-only SSH config manually"
            )
        );
        // An alias in an Include under a dynamic Match can be absent from
        // the display list and still apply at connection time.
        let (config, _) = load(path, &original)?;
        ensure!(
            !config.seen.contains(&host.alias.to_ascii_lowercase()),
            tf!("SSH 别名已存在", "This SSH alias already exists")
        );
        ensure!(
            config.aliases.len() < MAX_HOSTS,
            tf!("SSH 主机数量过多", "Too many SSH hosts")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            ensure!(
                metadata.permissions().mode() & 0o022 == 0,
                tf!(
                    "请先取消 SSH 配置文件的组或其他用户的写入权限",
                    "Remove group and other write permissions from the SSH config before saving"
                )
            );
        }
        // The first value wins in SSH. Put explicit settings before wildcards
        // and restore global scope for the user's existing options/Includes.
        let first = original
            .lines()
            .map(|s| directive(s).0)
            .find(|key| !key.is_empty() && !key.starts_with('#'));
        if first.is_some_and(|key| {
            !key.eq_ignore_ascii_case("host") && !key.eq_ignore_ascii_case("match")
        }) {
            text.push_str("\nHost *\n");
        }
        if original.contains("\r\n") {
            text = text.replace('\n', "\r\n");
        }
        // The prefix adds one alias and no Includes. Charge its exact encoded
        // length against the budget left after loading the entire include tree.
        ensure!(
            text.len() <= config.remaining,
            tf!("SSH 配置文件过大", "SSH configuration is too large")
        );
        text.push_str(&original);
        crate::fs::replace_checked(
            root,
            Path::new(path.file_name().context("Invalid SSH configuration path")?),
            original.as_bytes(),
            text.as_bytes(),
        )
        .context(tf!(
            "SSH 配置已变化或无法写入，请刷新后重试",
            "SSH configuration changed or could not be saved. Refresh and retry"
        ))
    } else {
        let mut file = tempfile::NamedTempFile::new_in(root)?;
        file.write_all(text.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist_noclobber(path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example(alias: &str) -> Host {
        Host {
            alias: alias.into(),
            hostname: "2001:db8::2".into(),
            user: "deploy".into(),
            port: "2222".into(),
            identity_file: "~/keys/测试 #1".into(),
        }
    }

    #[test]
    fn concrete_aliases_obey_negation_order_and_quoted_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        fs::write(
            &path,
            r#"
            # ignored
            HoSt = "web01" web02 !web02 *.invalid !bad
                IdentityFile = "~/private/Keys #1"
                User Alice
            Host web01 web02 !bad -bad ? *bad # skip
                User Bob
                HostName=shared.example
            Host WEB01
                User Carol
            Host web* !web02
                Port 2201
            Match exec "do not execute"
                Port 9999
            Host *
                Port 42
        "#,
        )
        .unwrap();
        let list = hosts(&path).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].alias, "web01");
        assert_eq!(list[0].hostname, "shared.example");
        assert_eq!(list[0].user, "Alice");
        assert_eq!(list[0].identity_file, "~/private/Keys #1");
        assert_eq!(list[0].port, "2201");
        assert_eq!(list[1].alias, "web02");
        assert_eq!(list[1].port, "42");
        assert_eq!(list[1].user, "Bob");
        assert_eq!(list[1].identity_file, "");
    }

    #[test]
    fn includes_preserve_scope_and_resolve_against_ssh_directory() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join(".ssh");
        let path = root.join("config");
        let files = root.join("config d");
        fs::create_dir_all(&files).unwrap();
        fs::write(
            &path,
            "Include \"config d/*.conf\" nonexistent\nHost single\nInclude ~/extra\nUser Jane\n",
        )
        .unwrap();
        fs::write(files.join("01.conf"), "Include parts\nHost db\nPort 1001\n").unwrap();
        fs::write(files.join("02.conf"), "Host db\nPort 1002\n").unwrap();
        fs::write(root.join("parts"), "Host nested\nHostName abc\n").unwrap();
        fs::write(
            dir.path().join("extra"),
            "Port 7272\nHost hidden\nUser Mary\n",
        )
        .unwrap();
        let list = hosts(&path).unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].alias, "nested");
        assert_eq!(list[0].hostname, "abc");
        assert_eq!(list[1].alias, "db");
        assert_eq!(list[1].port, "1001");
        assert_eq!(list[2].alias, "single");
        assert_eq!(list[2].port, "7272");
        assert_eq!(list[2].user, "Jane");
        assert!(add_host(&path, &example("DB")).is_err());
        fs::write(root.join("parts"), "Include config").unwrap();
        assert!(hosts(&path).is_err());
    }

    #[test]
    fn home_includes_glob_multiple_levels_and_do_not_shift_global_defaults() {
        let dir = tempfile::tempdir().unwrap();
        // The home directory itself contains literal glob metacharacters.
        let home = dir.path().join("home [local]");
        let root = home.join(".ssh");
        fs::create_dir_all(&root).unwrap();
        let config = root.join("config");
        let original = r#"Include "${HOME}/host sets/*/demo-?.conf" %d/more/*.conf
Port 2221
Host fallback
    User other
"#;
        fs::write(&config, original).unwrap();
        for (folder, user) in [("b", "second"), ("a", "first"), (".ignored", "hidden")] {
            let set = home.join("host sets").join(folder);
            fs::create_dir_all(&set).unwrap();
            fs::write(
                set.join("demo-1.conf"),
                format!("Host staging\nUser {user}\nHost {user}\n"),
            )
            .unwrap();
            fs::write(set.join("demo-11.conf"), "Host skipped").unwrap();
        }
        fs::create_dir(home.join("more")).unwrap();
        fs::write(home.join("more/cloud.conf"), "Host cloud\nPort 4422").unwrap();
        let before = hosts(&config).unwrap();
        assert_eq!(
            before.iter().map(|h| h.alias.as_str()).collect::<Vec<_>>(),
            ["staging", "first", "second", "cloud", "fallback"]
        );
        assert_eq!(before[0].user, "first");
        assert_eq!(before[0].port, "2221");
        assert_eq!(before[3].port, "4422");
        for duplicate in ["STAGING", "cloud"] {
            assert!(add_host(&config, &example(duplicate)).is_err());
            assert_eq!(fs::read_to_string(&config).unwrap(), original);
        }
        add_host(&config, &example("new")).unwrap();
        let after = hosts(&config).unwrap();
        assert_eq!(after[0], example("new"));
        assert_eq!(&after[1..], before);
        assert!(fs::read_to_string(&config).unwrap().ends_with(original));
    }

    #[test]
    fn dynamic_include_cannot_be_shadowed_by_a_new_host() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        let original = "Match exec \"do not run\"\nInclude conditional\nHost public\n";
        fs::write(&config, original).unwrap();
        fs::write(
            dir.path().join("conditional"),
            "Host conditional\nHostName private.example",
        )
        .unwrap();
        let visible = hosts(&config).unwrap();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].alias, "public");
        assert!(add_host(&config, &example("conditional")).is_err());
        assert_eq!(fs::read_to_string(&config).unwrap(), original);
    }

    #[test]
    fn add_host_counts_nested_includes_and_the_full_crlf_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        let included = dir.path().join("hosts.inc");
        let original = "Include group.inc\r\n";
        let group = "Include hosts.inc\n";
        fs::write(&path, original).unwrap();
        fs::write(dir.path().join("group.inc"), group).unwrap();
        let host = example("office");
        let prefix = format!("{}\nHost *\n", stanza(&host).unwrap()).replace('\n', "\r\n");
        let room = MAX_SIZE - original.len() - group.len() - prefix.len();
        let padding = "#".repeat(room + 1);
        fs::write(&included, &padding).unwrap();
        assert!(hosts(&path).unwrap().is_empty());
        assert!(add_host(&path, &host).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        assert!(hosts(&path).unwrap().is_empty());

        fs::write(&included, &padding[..room]).unwrap();
        add_host(&path, &host).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("{prefix}{original}")
        );
        assert_eq!(hosts(&path).unwrap(), [host]);
    }

    #[test]
    fn add_host_counts_conditional_includes_toward_the_host_limit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        fs::write(&path, "Match exec \"do not run\"\nInclude hosts.inc\n").unwrap();
        let aliases = (1..MAX_HOSTS)
            .map(|i| format!("host{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        fs::write(dir.path().join("hosts.inc"), format!("Host {aliases}\n")).unwrap();
        let last = example("last");
        add_host(&path, &last).unwrap();
        let full = fs::read(&path).unwrap();
        assert!(add_host(&path, &example("overflow")).is_err());
        assert_eq!(fs::read(&path).unwrap(), full);
        assert_eq!(hosts(&path).unwrap(), [last]);
    }

    #[test]
    fn add_host_private_creation_and_precedence() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".ssh").join("config");
        assert!(hosts(&path).unwrap().is_empty());
        let host = example("new-machine");
        add_host(&path, &host).unwrap();
        assert_eq!(hosts(&path).unwrap(), std::slice::from_ref(&host));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
            assert_eq!(
                path.parent()
                    .unwrap()
                    .metadata()
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o077,
                0
            );
        }
        let original =
            "# my hosts\r\nPort 1002\r\nHost other\r\n    User Sam\r\nHost *\r\n    User default";
        fs::write(&path, original).unwrap();
        add_host(&path, &host).unwrap();
        let contents = fs::read_to_string(&path).unwrap();
        assert!(contents.ends_with(original));
        assert!(!contents.replace("\r\n", "").contains('\n'));
        let list = hosts(&path).unwrap();
        assert_eq!(list[0], host);
        assert_eq!(list[1].port, "1002");
        assert_eq!(list[1].user, "Sam");
        assert!(add_host(&path, &host).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), contents);
    }

    #[test]
    fn input_cannot_inject_options_or_new_directives() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        for alias in [
            "",
            "-v",
            "one two",
            "user@host",
            "*",
            "a\nProxyCommand ignored",
            "x:444",
            "foo%h",
        ] {
            assert!(add_host(&path, &example(alias)).is_err());
        }
        let good = example("office");
        for bad in [
            Host {
                hostname: "myhost\nUser root".into(),
                ..good.clone()
            },
            Host {
                user: "-f".into(),
                ..good.clone()
            },
            Host {
                port: "65536".into(),
                ..good.clone()
            },
            Host {
                port: "0".into(),
                ..good.clone()
            },
            Host {
                identity_file: "id\rProxyCommand ignored".into(),
                ..good.clone()
            },
        ] {
            assert!(add_host(&path, &bad).is_err());
        }
        assert!(!path.exists());
        let quoted = Host {
            identity_file: r#"C:\Users\Alice\keys\foo "quoted" #2"#.into(),
            ..good
        };
        add_host(&path, &quoted).unwrap();
        assert_eq!(hosts(&path).unwrap(), [quoted]);
    }

    #[test]
    fn concurrent_adds_do_not_discard_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        std::thread::scope(|scope| {
            for name in ["east", "west", "south"] {
                let path = &path;
                scope.spawn(move || add_host(path, &example(name)).unwrap());
            }
        });
        assert_eq!(hosts(&path).unwrap().len(), 3);
    }

    #[cfg(unix)]
    #[test]
    fn linked_configs_are_readable_but_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        let source = dir.path().join("source");
        fs::write(&source, "Host original").unwrap();
        std::os::unix::fs::symlink(&source, &path).unwrap();
        assert_eq!(hosts(&path).unwrap()[0].alias, "original");
        assert!(add_host(&path, &example("office")).is_err());
        assert!(path.is_symlink());
        assert_eq!(fs::read_to_string(source).unwrap(), "Host original");
    }
}
