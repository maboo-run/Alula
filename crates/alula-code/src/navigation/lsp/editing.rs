//! One edit lease on the existing navigation session. Only the worker touches
//! the transport. Keep the previous end position, never the previous buffer.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use std::ops::Range;

mod items;
use items::*;
pub use items::{Completion, Signature};

#[derive(Default)]
pub(super) struct Capabilities {
    pub(super) sync: u64,
    pub(super) save: Option<bool>,
    pub(super) completion: Option<Vec<String>>,
    pub(super) signature: Option<Vec<String>>,
    pub(super) format: bool,
}
impl Capabilities {
    pub(super) fn parse(c: &Value) -> Self {
        let sync = &c["textDocumentSync"];
        let triggers = |provider: &Value| {
            provider.is_object().then(|| {
                provider["triggerCharacters"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|s| !s.is_empty() && s.len() <= 32)
                    .take(128)
                    .map(str::to_owned)
                    .collect()
            })
        };
        let save = &sync["save"];
        Self {
            sync: sync
                .as_u64()
                .or_else(|| sync["change"].as_u64())
                .unwrap_or(0),
            save: (save.is_object() || save == true || matches!(sync.as_u64(), Some(1 | 2)))
                .then(|| save["includeText"] == true),
            completion: triggers(&c["completionProvider"]),
            signature: triggers(&c["signatureHelpProvider"]),
            format: c["documentFormattingProvider"] == true
                || c["documentFormattingProvider"].is_object(),
        }
    }
}

pub(super) struct Document {
    owner: Arc<AtomicBool>,
    end: Value,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    Sync,
    Save,
    Typed,
    Complete,
    Format,
}

#[derive(Default)]
pub struct Reply {
    pub items: Vec<Completion>,
    pub signature: Option<Signature>,
    pub formatted: Option<(String, usize)>,
    pub format_supported: bool,
}

pub struct Editor {
    client: Arc<Client>,
    source: SourceId,
    go: [Option<PathBuf>; 3],
    roots: BTreeMap<String, PathBuf>,
    closed: Arc<AtomicBool>,
}

impl Editor {
    pub fn new(
        client: Arc<Client>,
        source: SourceId,
        go: [Option<PathBuf>; 3],
        roots: BTreeMap<String, PathBuf>,
        closed: Arc<AtomicBool>,
    ) -> Self {
        Self {
            client,
            source,
            go,
            roots,
            closed,
        }
    }
    fn owns(&self, s: &Session) -> bool {
        s.editing
            .as_ref()
            .is_some_and(|doc| Arc::ptr_eq(&self.closed, &doc.owner))
    }

    // Resolve SDKs and commands only on first use or after navigation replaced the session.
    fn connect(&self, slot: &mut Option<Session>, lang: LanguageId) -> Result<()> {
        let id = &self.source;
        let go = if lang == LanguageId::Go {
            GoPaths::detect(Some(id), self.go.clone())
        } else {
            GoPaths::default()
        };
        let sdk = sdk::Kind::for_language(lang)
            .and_then(|k| k.for_project(&self.roots, Some(id.project_root())));
        let (key, label, command) = self
            .client
            .prepare(id, &go, sdk.as_ref(), &self.roots)
            .context(tr("当前语言没有配置服务"))?;
        if slot
            .as_ref()
            .is_none_or(|s| s.key != key || s.memory.exceeded())
        {
            let command = command?;
            check_cancel(&self.closed)?;
            *slot = None;
            self.client.update(
                Phase::Starting,
                &key.language,
                tf!("正在启动 {label}", "Starting {label}"),
            );
            let language = key.language.clone();
            match Session::start(
                key,
                command,
                Instant::now() + self.client.timeout,
                &self.closed,
                self.client.limit_mib,
            ) {
                Ok(session) => {
                    *slot = Some(session);
                    self.client.update(
                        Phase::Ready,
                        &language,
                        tf!("{label} 已启动", "{label} started"),
                    );
                }
                Err(e) => {
                    self.client.update(Phase::Failed, &language, e.to_string());
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    pub fn request(
        &self,
        text: &str,
        at: usize,
        request: Request,
        cancel: &AtomicBool,
    ) -> Result<Reply> {
        let id = &self.source;
        ensure!(
            id.git_path().is_some() && self.client.enabled_for(id.path()),
            tr("当前文件未启用语言服务器")
        );
        ensure!(
            text.len() <= self.client.file_limit_bytes() && text.is_char_boundary(at),
            tr("文件过大或位置无效")
        );
        let lang = LanguageId::detect(id.path());
        let mut slot = self
            .client
            .session
            .lock()
            .map_err(|_| anyhow::anyhow!(tr("服务不可用")))?;
        // A checked save can finish on the same frame as "save and lock".
        // Flush it only to the existing lease, never start a server for a closed file.
        let flush = request == Request::Save && slot.as_ref().is_some_and(|s| self.owns(s));
        let lifetime = if flush { cancel } else { &self.closed };
        check_cancel(lifetime)?;
        if slot
            .as_ref()
            .is_none_or(|s| !self.owns(s) || s.memory.exceeded())
        {
            self.connect(&mut slot, lang)?;
        }
        let s = slot.as_mut().unwrap();
        check_cancel(lifetime)?;
        let projection = if lang == LanguageId::Vue && !s.key.custom {
            Some(crate::vue::edit_script(text, lifetime)?)
        } else {
            None
        };
        let (source, body, spans) = if let Some((doc, spans)) = &projection {
            (
                Session::script_source(id, doc)?,
                doc.text.as_str(),
                Some(spans.as_slice()),
            )
        } else {
            (id.clone(), text, None)
        };
        let url = s.sync_editor(&source, body, &self.closed)?;
        s.last_used = Instant::now();
        let caps = &s.capabilities;
        let mut reply = Reply {
            format_supported: caps.format,
            ..Default::default()
        };
        let document = json!({"uri":url});
        if request == Request::Save
            && let Some(include) = caps.save
        {
            let mut params = json!({"textDocument":document});
            if include {
                params["text"] = json!(body)
            }
            s.send(json!({"method":"textDocument/didSave","params":params}))?;
        }
        if matches!(request, Request::Sync | Request::Save) {
            return Ok(reply);
        }
        check_cancel(cancel)?;
        let end = Instant::now()
            + Duration::from_millis(if request == Request::Format {
                2500
            } else {
                900
            });
        if request == Request::Format {
            ensure!(caps.format, tr("当前语言服务器不支持格式化"));
            let options = json!({"tabSize":if lang==LanguageId::Rust {4}else{2},"insertSpaces":lang!=LanguageId::Go});
            let edits = s.call(
                "textDocument/formatting",
                json!({"textDocument":document,"options":options}),
                end,
                cancel,
            )?;
            if !edits.is_null() {
                reply.formatted = Some(apply_edits(text, body, at, &edits, spans)?);
            }
            return Ok(reply);
        }
        if spans.is_some_and(|ranges| !ranges.iter().any(|r| r.start <= at && at <= r.end)) {
            return Ok(reply);
        }
        let before = body.get(..at).context(tr("无效的脚本光标位置"))?;
        let trigger = |chars: &[String]| {
            chars
                .iter()
                .filter(|ch| before.ends_with(ch.as_str()))
                .max_by_key(|ch| ch.len())
                .cloned()
        };
        let mut params = json!({"textDocument":document,"position":document_position(before)});
        if request == Request::Typed
            && let Some(ch) = caps.signature.as_deref().and_then(trigger)
        {
            params["context"] =
                json!({"triggerKind":2,"triggerCharacter":ch,"isRetrigger":ch==","});
            reply.signature =
                signature(&s.call("textDocument/signatureHelp", params, end, cancel)?);
        } else if let Some(chars) = &caps.completion {
            if request == Request::Typed
                && let Some(ch) = trigger(chars)
            {
                params["context"] = json!({"triggerKind":2,"triggerCharacter":ch});
            } else if request == Request::Complete
                || before.chars().next_back().is_some_and(identifier)
            {
                params["context"] = json!({"triggerKind":1});
            } else {
                return Ok(reply);
            }
            let value = s.call("textDocument/completion", params, end, cancel)?;
            reply.items = completions(body, at, &value, spans);
        }
        Ok(reply)
    }
}
impl Drop for Editor {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.client.session.lock()
            && let Some(s) = slot.as_mut()
            && self.owns(s)
        {
            let _ = s.close_document();
        }
    }
}
impl Session {
    fn sync_editor(
        &mut self,
        id: &SourceId,
        text: &str,
        owner: &Arc<AtomicBool>,
    ) -> Result<String> {
        let url = uri(&id.root().join(id.path()))?;
        let revision = Revision::of(text);
        if let Some((current, old)) = &self.opened
            && current == &url
            && let Some(doc) = &self.editing
            && matches!(self.capabilities.sync, 1 | 2)
        {
            if *old != revision {
                self.serial += 1;
                let mut change = json!({"text":text});
                if self.capabilities.sync == 2 {
                    change["range"] = json!({"start":{"line":0,"character":0},"end":doc.end});
                }
                self.send(json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":url,"version":self.serial},"contentChanges":[change]}}))?;
                self.opened = Some((url.clone(), revision));
            }
        } else {
            self.open_document(id, text, LanguageId::detect(id.path()))?;
        }
        self.editing = Some(Document {
            owner: owner.clone(),
            end: document_position(text),
        });
        Ok(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snippet_choices_and_nested_defaults() {
        assert_eq!(
            snippet("call(${1|one,two|}, ${2:${3:name}})$0"),
            ("call(one, name)".into(), 5)
        );
    }

    #[test]
    fn invalid_edits_are_rejected_as_a_unit() {
        let edit = |a, b| json!({"range":{"start":{"line":0,"character":a},"end":{"line":0,"character":b}},"newText":"ok"});
        for edits in [
            json!([edit(0, 1)]),
            json!([edit(0, 3), edit(2, 3)]),
            json!([edit(0, 4)]),
        ] {
            assert!(apply_edits("📦x", "📦x", 0, &edits, None).is_err())
        }
    }

    #[test]
    fn editing_protocol() {
        let capabilities = json!({"textDocumentSync":{"change":2,"save":{"includeText":true}},
        "completionProvider":{"triggerCharacters":["::"]},"signatureHelpProvider":{"triggerCharacters":["(",","]},"documentFormattingProvider":{}});
        let caps = Capabilities::parse(&capabilities);
        assert!(caps.format);
        assert_eq!(caps.sync, 2);
        assert_eq!(caps.save, Some(true));
        assert_eq!(caps.completion.unwrap(), ["::"]);
        assert_eq!(caps.signature.unwrap(), ["(", ","]);
        assert_eq!(snippet("print(${1:arg}, $2)$0"), ("print(arg, )".into(), 6));
        let hint=signature(&json!({"signatures":[{"label":"📦(a, b)","parameters":[{"label":"a"},{"label":[6,7]}]},{"label":"other"}],"activeParameter":1})).unwrap();
        assert_eq!(&hint.label[hint.active.unwrap()], "b");
        assert_eq!(hint.count, 2);
        let edits = json!([{"range":{"start":{"line":0,"character":2},"end":{"line":0,"character":3}},"newText":"b"},{"range":{"start":{"line":1,"character":0},"end":{"line":1,"character":1}},"newText":"cc"}]);
        assert_eq!(
            apply_edits("📦a\nd", "📦a\nd", 5, &edits, None).unwrap(),
            ("📦b\ncc".into(), 5)
        );
    }
}
