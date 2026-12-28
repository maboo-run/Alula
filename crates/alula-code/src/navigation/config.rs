//! Explicit user preferences only. Never discover commands in a workspace.
use super::{Origin, SourceId, source, toolchain::HOST};
use alula_platform::i18n::tr;
use alula_platform::tf;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::HashSet,
    fs,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    process::Command,
};

const EXAMPLE: &str = r#"{
  "languages": [
    {
      "enabled": false,
      "id": "lua",
      "extensions": ["lua"],
      "command": "lua-language-server",
      "args": [],
      "sdk": {
        "root": "~/sdk/lua",
        "env": "LUA_HOME",
        "sources": ["src"]
      }
    }
  ]
}
"#;

#[derive(Clone, Default)]
pub struct LanguageConfig(Vec<Language>);

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Language {
    #[serde(default = "enabled")]
    enabled: bool,
    pub id: String,
    extensions: Vec<String>,
    command: String,
    #[serde(default)]
    args: Vec<String>,
    sdk: Option<Sdk>,
    pub virtual_documents: Option<VirtualDocuments>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct VirtualDocuments {
    pub scheme: String,
    pub method: String,
}
fn enabled() -> bool {
    true
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sdk {
    root: PathBuf,
    env: Option<String>,
    #[serde(default)]
    sources: Vec<PathBuf>,
}

fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b))
}

impl LanguageConfig {
    pub fn create_example(path: &Path) -> Result<()> {
        fs::create_dir_all(path.parent().context(tr("设置目录不可用"))?)?;
        fs::File::create_new(path)?.write_all(EXAMPLE.as_bytes())?;
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self> {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            meta => ensure!(
                meta?.is_file(),
                tr("语言配置须为普通文件，不能使用符号链接")
            ),
        }
        const MAX: u64 = 256 * 1024;
        let mut text = String::new();
        fs::File::open(path)?
            .take(MAX + 1)
            .read_to_string(&mut text)?;
        ensure!(text.len() as u64 <= MAX, tr("语言配置超过 256 KiB"));
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct File {
            languages: Vec<Language>,
        }
        let mut entries = serde_json::from_str::<File>(text)?.languages;
        entries.retain(|l| l.enabled);
        let mut ids = HashSet::new();
        let mut extensions = HashSet::new();
        for entry in &mut entries {
            let id = &entry.id;
            ensure!(
                identifier(id) && ids.insert(id.to_ascii_lowercase()),
                tf!(
                    "语言 id 无效或重复：{id}",
                    "Invalid or duplicate language ID: {id}"
                )
            );
            ensure!(
                !entry.extensions.is_empty(),
                tf!("{id} 缺少文件扩展名", "Missing file extension for {id}")
            );
            for ext in &mut entry.extensions {
                *ext = ext.strip_prefix('.').unwrap_or(ext).to_ascii_lowercase();
                ensure!(
                    identifier(ext) && extensions.insert(ext.clone()),
                    tf!(
                        "{id} 扩展名无效或重复：{ext}",
                        "Invalid or duplicate extension for {id}: {ext}"
                    )
                );
            }
            let file = Path::new(&entry.command);
            ensure!(
                !entry.command.contains('\0')
                    && (file.is_absolute()
                        || (file.file_name() == Some(file.as_os_str())
                            && !entry.command.contains(char::is_whitespace))),
                tf!(
                    "{id} 的 command 请填写程序名或绝对路径，参数放在 args 中",
                    "Use a program name or absolute path for {id} command. Put arguments in args"
                )
            );
            ensure!(
                entry
                    .args
                    .iter()
                    .all(|a| !a.contains('\0') && (entry.sdk.is_some() || !a.contains("${sdk}"))),
                tf!(
                    "{id} 的参数无效或引用了未配置的 SDK",
                    "Invalid arguments or unconfigured SDK for {id}"
                )
            );
            if let Some(v) = &entry.virtual_documents {
                ensure!(
                    v.scheme.starts_with(|c: char| c.is_ascii_lowercase())
                        && v.scheme.bytes().all(|b| b.is_ascii_lowercase()
                            || b.is_ascii_digit()
                            || b"+-.".contains(&b))
                        && !matches!(
                            v.scheme.as_str(),
                            "file" | "http" | "https" | "data" | "ftp" | "ws" | "wss"
                        )
                        && v.method.split('/').all(identifier),
                    tf!(
                        "{id} 虚拟文档需要独立的 URI scheme 和读取方法",
                        "Virtual documents for {id} require a dedicated URI scheme and read method"
                    )
                );
            }
            if let Some(sdk) = &mut entry.sdk {
                if let Ok(sub) = sdk.root.strip_prefix("~") {
                    sdk.root = std::env::home_dir()
                        .context(tr("未找到用户目录"))?
                        .join(sub);
                }
                ensure!(
                    sdk.root.is_absolute() && sdk.root.parent().is_some(),
                    tf!(
                        "{id} 的 SDK 需指定绝对目录",
                        "SDK for {id} requires an absolute directory"
                    )
                );
                ensure!(
                    sdk.sources.iter().all(|p| source::safe(p)),
                    tf!(
                        "{id} 的 sources 需为 SDK 内的相对目录",
                        "Sources for {id} must be relative directories within the SDK"
                    )
                );
                if let Some(var) = &sdk.env {
                    ensure!(
                        var.starts_with(|c: char| c.is_ascii_uppercase())
                            && var
                                .bytes()
                                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                            && var != "PATH",
                        tf!(
                            "{id} 的 SDK 环境变量名无效",
                            "Invalid SDK environment variable for {id}"
                        )
                    );
                }
            }
        }
        Ok(Self(entries))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn descriptions(&self) -> impl Iterator<Item = (&str, String)> {
        self.0.iter().map(|l| {
            let sdk = l
                .sdk
                .as_ref()
                .map_or(String::new(), |s| format!(" · SDK {}", s.root.display()));
            (
                l.id.as_str(),
                format!(
                    "{} (.{}) · {}{sdk}",
                    l.id,
                    l.extensions.join("、."),
                    l.command
                ),
            )
        })
    }

    pub fn language_for(&self, path: &Path) -> Option<&str> {
        self.matching(path).map(|l| l.id.as_str())
    }

    pub(super) fn matching(&self, path: &Path) -> Option<&Language> {
        self.0.iter().find(|l| l.matches(path))
    }
}

impl Language {
    pub(super) fn matches(&self, file: &Path) -> bool {
        file.extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| self.extensions.iter().any(|e| e.eq_ignore_ascii_case(s)))
    }

    pub(super) fn prepare(&self, project: &Path) -> Result<(Command, Option<PathBuf>)> {
        let bin = HOST.find(&self.command, &Default::default(), false)?;
        let directory = bin.parent().context(tr("无效的程序路径"))?.canonicalize()?;
        ensure!(
            !bin.starts_with(project)
                && !directory.starts_with(project)
                && !bin.canonicalize()?.starts_with(project),
            tr("不自动执行项目目录内的程序")
        );
        let mut cmd = Command::new(&bin);
        // Even relative arguments of an interpreter must not resolve in a checkout.
        cmd.current_dir(directory);
        if let Some(sdk) = &self.sdk {
            let root = sdk.root.canonicalize().context(tr("找不到指定的 SDK"))?;
            ensure!(
                root.is_dir() && root.parent().is_some() && !root.starts_with(project),
                tr("SDK 目录无效或位于项目目录内")
            );
            cmd.env(sdk.env.as_deref().unwrap_or("ALULA_SDK_ROOT"), &root);
            cmd.args(
                self.args
                    .iter()
                    .map(|arg| arg.replace("${sdk}", &root.to_string_lossy())),
            );
            Ok((cmd, Some(root)))
        } else {
            cmd.args(&self.args);
            Ok((cmd, None))
        }
    }

    pub(super) fn source(&self, root: &Path, src: &SourceId, file: &Path) -> Option<SourceId> {
        let path = file.strip_prefix(root).ok()?;
        if !self.matches(path)
            || !self
                .sdk
                .as_ref()?
                .sources
                .iter()
                .any(|dir| path.starts_with(dir))
        {
            return None;
        }
        src.at(
            Origin::Dependency {
                root: root.to_owned(),
                module: self.id.clone(),
                version: "SDK".into(),
            },
            path,
        )
        .ok()
    }
}

#[test]
fn sdk_environment_defaults_to_alula_and_respects_custom_names() {
    use std::ffi::OsStr;
    let project = tempfile::tempdir().unwrap();
    let sdk = tempfile::tempdir().unwrap();
    let root = sdk.path().canonicalize().unwrap();
    for (name, expected) in [(None, "ALULA_SDK_ROOT"), (Some("LUA_HOME"), "LUA_HOME")] {
        let settings = serde_json::json!({"languages": [{
            "id": "lua", "extensions": ["lua"],
            "command": std::env::current_exe().unwrap(),
            "sdk": {"root": root, "env": name}
        }]});
        let config = LanguageConfig::parse(&settings.to_string()).unwrap();
        let language = config.matching(Path::new("main.lua")).unwrap();
        let (command, _) = language.prepare(project.path()).unwrap();
        assert_eq!(
            command.get_envs().collect::<Vec<_>>(),
            [(OsStr::new(expected), Some(root.as_os_str()))]
        );
    }
}
