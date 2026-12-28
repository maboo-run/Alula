//! TypeScript sees a virtual sibling of a Vue component. Never write it to the
//! checkout or turn a location in that sibling into a reader or history entry.
use super::*;
use alula_platform::i18n::tr;

const SOURCE_DEFINITION: &str = "_typescript.goToSourceDefinition";

impl Session {
    // Reuse the open document, deadline and validated npm paths. The server
    // locates the import, while the package source supplies the returned value.
    pub(super) fn factory_targets(
        &mut self,
        search: &mut Search<'_>,
        params: Value,
        end: Instant,
    ) -> Result<Vec<Target>> {
        let Some(reply) =
            optional_reply(self.call("textDocument/definition", params, end, search.q.cancel))?
        else {
            return Ok(vec![]);
        };
        let mut targets = locations(search, reply, None, self, end)?;
        targets.retain(|t| {
            ecma::npm::is_dependency(&t.source)
                && search.docs[&t.source].text.len() <= crate::syntax::MAX_SOURCE_BYTES
        });
        if targets.len() != 1 {
            return Ok(vec![]);
        }
        values::factory_member(search, targets)
    }

    pub(super) fn open_script(
        &mut self,
        source: &SourceId,
        doc: &crate::vue::ScriptDocument,
    ) -> Result<String> {
        let script = Self::script_source(source, doc)?;
        self.open_document(&script, &doc.text, LanguageId::detect(script.path()))
    }
    pub(super) fn script_source(
        source: &SourceId,
        doc: &crate::vue::ScriptDocument,
    ) -> Result<SourceId> {
        let mut path = source.path().as_os_str().to_owned();
        path.push(format!(".__alula.{}", doc.extension));
        let path = PathBuf::from(path);
        ensure!(
            !source.root().join(&path).try_exists()?,
            tr("Vue 脚本临时路径与已有文件冲突")
        );
        source.at(source.origin().clone(), &path)
    }

    pub(super) fn script_targets(
        &mut self,
        search: &mut Search<'_>,
        params: Value,
        end: Instant,
    ) -> Result<(Vec<Target>, bool)> {
        let cancel = search.q.cancel;
        let implementation = search.q.intent == Intent::Implementations;
        let definition = self.call("textDocument/definition", params.clone(), end, cancel)?;
        let returned =
            definition.is_object() || definition.as_array().is_some_and(|a| !a.is_empty());
        let mut hits = locations(search, definition, None, self, end)?;
        if !hits.is_empty()
            && (!implementation
                || hits
                    .iter()
                    .all(|t| implementations::body(search, t).is_some()))
        {
            if !implementation
                && hits.len() > 1
                && let Some(index) = constructor(search, &hits)
            {
                return Ok((vec![hits.swap_remove(index)], true));
            }
            return Ok((hits, true));
        }
        // Inferred TS projects often resolve plain JS only to the local import.
        // When supported, ask for source in the same open document and budget.
        if self.source_definition {
            let args = json!({"command":SOURCE_DEFINITION,"arguments":[params["textDocument"]["uri"],params["position"]]});
            if let Some(reply) =
                optional_reply(self.call("workspace/executeCommand", args, end, cancel))?
            {
                let hits = locations(search, reply, None, self, end)?;
                if !hits.is_empty() {
                    return Ok((hits, true));
                }
            }
        }
        if implementation {
            let reply = self.call("textDocument/implementation", params, end, cancel)?;
            return Ok((locations(search, reply, None, self, end)?, returned));
        }
        Ok((vec![], returned))
    }
}

// TS merges standard-library interfaces across several lib.*.d.ts files.
// Only narrow a construction site when one construct signature is unambiguous.
fn constructor(search: &Search<'_>, hits: &[Target]) -> Option<usize> {
    let before = search.q.text[..search.start]
        .trim_end()
        .strip_suffix("new")?;
    if before.ends_with(is_identifier) {
        return None;
    }
    let mut found = None;
    for (i, t) in hits.iter().enumerate() {
        let path = t.source.root().join(t.source.path());
        let file = path.file_name()?.to_str()?;
        if t.source.git_path().is_some()
            || !path.parent()?.ends_with("typescript/lib")
            || !file.starts_with("lib.")
            || !file.ends_with(".d.ts")
        {
            return None;
        }
        let text = &search.docs.get(&t.source)?.text;
        if let Some(rest) = text[t.position.offset(text)?..].strip_prefix("new")
            && rest.trim_start().starts_with(['<', '('])
            && found.replace(i).is_some()
        {
            return None;
        }
    }
    found
}

pub(super) fn supports_source_definition(init: &Value) -> bool {
    init["capabilities"]["executeCommandProvider"]["commands"]
        .as_array()
        .is_some_and(|commands| commands.iter().any(|v| v == SOURCE_DEFINITION))
}
