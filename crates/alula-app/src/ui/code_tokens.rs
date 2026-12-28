//! Resolve additional tokens against a particular buffer, outside the render pass.
//! The input discards them immediately on edits (including IME composition).
use super::*;
use alula_code::{LanguageId, navigation::SourceId};

#[derive(Default)]
pub(super) struct Analysis {
    cancel: Arc<AtomicBool>,
    task: Option<Task<()>>,
}

impl Drop for Analysis {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Analysis {
    pub fn refresh(
        &mut self,
        input: &Entity<InputState>,
        source: &SourceId,
        settings: &Settings,
        snapshot: bool,
        typing: bool,
        cx: &mut Context<Workspace>,
    ) {
        use LanguageId::*;
        if !matches!(
            LanguageId::detect(source.path()),
            Go | Rust | Java | C | Python | Php | JavaScript | TypeScript | Tsx | Vue | Shell
        ) {
            *self = Self::default();
            return;
        }
        let project = (!snapshot && !matches!(source.origin(), navigation::Origin::Virtual(_)))
            .then(|| (source.root(), settings));
        self.analyze(input, source.path(), project, typing, cx);
    }

    pub fn vue_snapshot(
        &mut self,
        input: &Entity<InputState>,
        path: &Path,
        typing: bool,
        cx: &mut Context<Workspace>,
    ) {
        if LanguageId::detect(path) == LanguageId::Vue {
            self.analyze(input, path, None, typing, cx);
        }
    }

    fn analyze(
        &mut self,
        input: &Entity<InputState>,
        path: &Path,
        project: Option<(&Path, &Settings)>,
        typing: bool,
        cx: &mut Context<Workspace>,
    ) {
        *self = Self::default();
        let buffer = input.read(cx);
        let revision = buffer.code_revision();
        let text = buffer.text().clone();
        if text.len() == 0 || text.len() > 8 * 1024 * 1024 {
            return;
        }
        let path = path.to_owned();
        let root = project.map(|(root, _)| root.to_owned());
        let go_paths = project
            .filter(|_| LanguageId::detect(&path) == LanguageId::Go)
            .map(|(_, settings)| sdk::overrides(settings))
            .unwrap_or_default();
        let reader = input.downgrade();
        let cancel = self.cancel.clone();
        self.task = Some(cx.spawn(async move |_, cx| {
            if typing {
                cx.background_executor()
                    .timer(Duration::from_millis(140))
                    .await;
            }
            let result = cx
                .background_executor()
                .spawn(async move {
                    if cancel.load(Ordering::Relaxed) {
                        return None;
                    }
                    let project = root
                        .as_deref()
                        .map(|root| alula_code::HighlightProject { root, go_paths });
                    let bindings = alula_code::binding_highlights(
                        project.as_ref(),
                        &path,
                        &text.to_string(),
                        &cancel,
                    )
                    .ok()?;
                    Some(bindings.into_iter().map(|h| (h.range, h.kind)).collect())
                })
                .await;
            if let Some(tokens) = result {
                let _ = reader.update(cx, |r, cx| r.set_code_tokens(revision, tokens, cx));
            }
        }));
    }
}

impl Workspace {
    pub(super) fn refresh_code_tokens(&mut self, typing: bool, cx: &mut Context<Self>) {
        if self.has_source_view()
            && let Some(source) = self
                .selected
                .as_ref()
                .and_then(|p| self.reading.sources.get(p))
        {
            self.source_tokens
                .refresh(&self.reader, source, &self.settings, false, typing, cx);
        }
    }
}
