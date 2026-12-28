//! Resolve only the receiver being navigated. Keep names in the scope of the
//! file that declared them, including the results of imported factory calls.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use types::{Receiver, Shape};

const MAX_STEPS: usize = 32;

#[derive(Debug, Clone)]
enum Step {
    Import(String),
    Type(Shape),
    Element,
    Field(String),
    Call(String, usize),
}

#[derive(Debug, Clone, Default)]
pub(super) struct Chain(Vec<Step>);

pub(super) fn is_scope(scope: Node<'_>) -> bool {
    matches!(
        scope.kind(),
        "function_declaration"
            | "method_declaration"
            | "block"
            | "func_literal"
            | "method_elem"
            | "if_statement"
            | "for_statement"
            | "expression_switch_statement"
            | "type_switch_statement"
            | "function_type"
            | "expression_case"
            | "type_case"
            | "communication_case"
    )
}

impl Facts {
    fn expression(&self, node: Node<'_>, text: &str, slot: usize, depth: usize) -> Option<Chain> {
        if depth >= MAX_STEPS {
            return None;
        }
        let child = |key| node.child_by_field_name(key);
        let nested = |n| self.expression(n, text, 0, depth + 1);
        let (mut chain, step) = match node.kind() {
            "identifier" => {
                let name = value(node, text);
                if let Some(binding) = self.bindings.get(name) {
                    return binding.clone();
                }
                (
                    Chain::default(),
                    Step::Import(self.imports.get(name)?.clone()),
                )
            }
            "call_expression" => {
                let f = child("function")?;
                match f.kind() {
                    "identifier" => (Chain::default(), Step::Call(value(f, text).into(), slot)),
                    "selector_expression" => (
                        nested(f.child_by_field_name("operand")?)?,
                        Step::Call(field(f, "field", text).into(), slot),
                    ),
                    _ => return None,
                }
            }
            "index_expression" => (nested(child("operand")?)?, Step::Element),
            "selector_expression" => (
                nested(child("operand")?)?,
                Step::Field(field(node, "field", text).into()),
            ),
            "unary_expression" => return nested(child("operand")?),
            "parenthesized_expression" => {
                return self.expression(node.named_child(0)?, text, slot, depth + 1);
            }
            "composite_literal" | "type_assertion_expression" => (
                Chain::default(),
                Step::Type(Shape::read(child("type")?, text)),
            ),
            _ => return None,
        };
        if chain.0.len() >= MAX_STEPS {
            return None;
        }
        chain.0.push(step);
        Some(chain)
    }

    pub(super) fn record_binding(&mut self, node: Node<'_>, text: &str, at: usize) {
        // Bindings take effect at the end of a declaration, so a same-name
        // parameter or outer local is still visible in a short declaration RHS.
        if node.end_byte() > at {
            return;
        }
        let mut p = node.parent();
        while let Some(scope) = p {
            if is_scope(scope) && !scope.byte_range().contains(&at) {
                return;
            }
            p = scope.parent();
        }
        let updates = self.binding_updates(node, text);
        self.bindings.extend(updates);
    }

    fn binding_updates(&self, node: Node<'_>, text: &str) -> Vec<(String, Option<Chain>)> {
        let names = if let Some(left) = node.child_by_field_name("left") {
            left.named_children(&mut left.walk())
                .filter(|n| n.kind() == "identifier")
                .collect::<Vec<_>>()
        } else {
            node.children_by_field_name("name", &mut node.walk())
                .collect()
        };
        let values = node
            .child_by_field_name("right")
            .or_else(|| node.child_by_field_name("value"));
        let ty = node.child_by_field_name("type");
        let mut updates = Vec::new();
        for (i, name) in names.into_iter().enumerate() {
            let name = value(name, text);
            if name == "_" {
                continue;
            }
            let chain = if node.kind() == "range_clause" {
                values
                    .filter(|_| i == 1)
                    .and_then(|v| self.expression(v, text, 0, 0))
                    .filter(|c| c.0.len() < MAX_STEPS)
                    .map(|mut c| {
                        c.0.push(Step::Element);
                        c
                    })
            } else if let Some(ty) = ty {
                Some(Chain(vec![Step::Type(Shape::read(ty, text))]))
            } else {
                values.and_then(|v| {
                    let (index, slot) = if v.named_child_count() == 1 {
                        (0, i)
                    } else {
                        (i, 0)
                    };
                    self.expression(v.named_child(index)?, text, slot, 0)
                })
            };
            updates.push((name.to_owned(), chain));
        }
        updates
    }

    // Walk a caller file once for all its references. Bind at declaration exit
    // and unwind shadowed names at block exit, including short declarations.
    pub(super) fn caller_chains(
        &self,
        root: Node<'_>,
        text: &str,
        offsets: &HashSet<usize>,
        cancel: &AtomicBool,
    ) -> Result<HashMap<usize, Chain>> {
        let mut scope = Self {
            imports: self.imports.clone(),
            ..Default::default()
        };
        let mut chains = HashMap::new();
        let mut undo = Vec::new();
        let mut marks = Vec::new();
        let mut walker = root.walk();
        loop {
            let node = walker.node();
            if is_scope(node) {
                marks.push(undo.len());
            }
            if let Some((key, ty)) = locals::literal_key(node)
                && offsets.contains(&key.start_byte())
            {
                chains.insert(
                    key.start_byte(),
                    Chain(vec![Step::Type(Shape::read(ty, text))]),
                );
            }
            if node.kind() == "selector_expression"
                && let Some(field) = node.child_by_field_name("field")
                && offsets.contains(&field.start_byte())
                && let Some(base) = node.child_by_field_name("operand")
                && let Some(chain) = scope.expression(base, text, 0, 0)
            {
                chains.insert(field.start_byte(), chain);
            }
            if walker.goto_first_child() {
                continue;
            }
            loop {
                let node = walker.node();
                if matches!(
                    node.kind(),
                    "parameter_declaration" | "var_spec" | "short_var_declaration" | "range_clause"
                ) {
                    check_cancel(cancel)?;
                    for (name, binding) in scope.binding_updates(node, text) {
                        let before = scope.bindings.insert(name.clone(), binding);
                        undo.push((name, before));
                    }
                }
                if is_scope(node) {
                    for (name, previous) in undo.drain(marks.pop().unwrap()..).rev() {
                        if let Some(value) = previous {
                            scope.bindings.insert(name, value);
                        } else {
                            scope.bindings.remove(&name);
                        }
                    }
                }
                if walker.goto_next_sibling() {
                    break;
                }
                if !walker.goto_parent() {
                    return Ok(chains);
                }
            }
        }
    }

    // Keep only unambiguous, direct return expressions. Local control
    // flow and arbitrary assignments require data-flow analysis.
    pub(super) fn record_factory(&mut self, node: Node<'_>, text: &str) {
        let Some(result) = node
            .child_by_field_name("result")
            .filter(|n| n.kind() == "type_identifier")
        else {
            return;
        };
        let Some(body) = node.child_by_field_name("body") else {
            return;
        };
        let single = |n: Node<'_>| n.named_child_count() == 1;
        if !single(body) {
            return;
        }
        let Some(stmt) = body.named_child(0) else {
            return;
        };
        let stmt = if stmt.kind() == "statement_list" && single(stmt) {
            stmt.named_child(0)
        } else {
            Some(stmt)
        };
        let Some(ret) = stmt.filter(|n| n.kind() == "return_statement") else {
            return;
        };
        let Some(expr) = ret
            .named_child(0)
            .filter(|n| n.named_child_count() == 1)
            .and_then(|n| n.named_child(0))
        else {
            return;
        };
        if let Some(chain) = self.expression(expr, text, 0, 0) {
            self.factories.push((value(result, text).into(), chain));
        }
    }

    pub(super) fn record_selector(&mut self, node: Node<'_>, text: &str, at: usize) {
        if let Some((key, ty)) = locals::literal_key(node)
            && key.start_byte() == at
        {
            self.selector = Some(Chain(vec![Step::Type(Shape::read(ty, text))]));
        } else if node
            .child_by_field_name("field")
            .is_some_and(|f| f.start_byte() == at)
        {
            self.selector = node
                .child_by_field_name("operand")
                .and_then(|base| self.expression(base, text, 0, 0));
        }
    }
}

pub(super) fn results(node: Node<'_>, text: &str) -> Vec<Shape> {
    let Some(result) = node.child_by_field_name("result") else {
        return Vec::new();
    };
    if result.kind() != "parameter_list" {
        return vec![Shape::read(result, text)];
    }
    let mut fields = vec![];
    for decl in result.named_children(&mut result.walk()) {
        if let Some(ty) = decl.child_by_field_name("type") {
            let count = decl
                .children_by_field_name("name", &mut decl.walk())
                .count()
                .max(1);
            fields.extend(std::iter::repeat_n(Shape::read(ty, text), count));
        }
    }
    fields
}

impl Packages {
    pub(super) fn imported(
        &mut self,
        search: &mut Search<'_>,
        source: &SourceId,
        import: &str,
    ) -> Result<Package> {
        let pkg = Modules::read(source).resolve_import(source, import, &self.paths)?;
        self.scan(search, &pkg)?;
        Ok(pkg)
    }

    pub(super) fn receiver(
        &mut self,
        search: &mut Search<'_>,
        source: &SourceId,
        qualifier: &[&str],
    ) -> Result<Option<(Package, String)>> {
        let here = &self.files[source];
        let Some(chain) = here.selector.clone() else {
            // Qualified type nodes are distinct from value selectors.
            if let [alias] = qualifier
                && !here.bindings.contains_key(*alias)
                && let Some(import) = here.imports.get(*alias).cloned()
            {
                return Ok(Some((
                    self.imported(search, source, &import)?,
                    String::new(),
                )));
            }
            return Ok(None);
        };
        self.resolve_chain(search, source, chain).map(Some)
    }

    pub(super) fn resolve_chain(
        &mut self,
        search: &mut Search<'_>,
        source: &SourceId,
        chain: Chain,
    ) -> Result<(Package, String)> {
        let mut receiver = Receiver::namespace(Package::of(source));
        for step in chain.0 {
            check_cancel(search.q.cancel)?;
            let (owner, shape, params) = match step {
                Step::Import(import) => {
                    receiver = Receiver::namespace(self.imported(search, source, &import)?);
                    continue;
                }
                Step::Type(shape) => (source.clone(), shape, vec![]),
                Step::Element => {
                    receiver = receiver
                        .element
                        .as_deref()
                        .context(tr("集合元素类型未知"))?
                        .clone();
                    continue;
                }
                Step::Field(name) => {
                    let key = (receiver.name.clone(), name.clone());
                    let mut matches = self
                        .files
                        .iter()
                        .filter(|(id, _)| Package::of(id) == receiver.pkg)
                        .filter_map(|(id, f)| {
                            f.fields
                                .get(&key)
                                .map(|field| (id.clone(), field.shape.clone()))
                        });
                    let (owner, ty) = matches.next().with_context(|| {
                        tf!(
                            "无法确定字段 {name} 的类型",
                            "Can’t determine type of field {name}"
                        )
                    })?;
                    ensure!(
                        matches.next().is_none(),
                        tf!(
                            "字段 {name} 有多个声明",
                            "Multiple declarations of field {name}"
                        )
                    );
                    let params = self
                        .declarations(&receiver.pkg)
                        .find(|(_, _, d)| d.name == receiver.name && d.receiver.is_empty())
                        .map(|(_, _, d)| d.parameters.clone())
                        .unwrap_or_default();
                    (owner, ty, params)
                }
                Step::Call(name, index) => {
                    let mut matches = self
                        .declarations(&receiver.pkg)
                        .filter(|(_, _, d)| d.receiver == receiver.name && d.name == name)
                        .filter_map(|(id, _, d)| {
                            d.results
                                .get(index)
                                .map(|ty| (id.clone(), ty.clone(), d.parameters.clone()))
                        });
                    let result = matches.next();
                    ensure!(
                        matches.next().is_none(),
                        tf!(
                            "函数 {name} 有多个声明",
                            "Multiple declarations of function {name}"
                        )
                    );
                    drop(matches);
                    if let Some(result) = result {
                        result
                    } else {
                        self.promoted_member(search, &receiver.pkg, &receiver.name, &name)?
                            .and_then(promotion::Member::method)
                            .and_then(|m| {
                                Some((
                                    m.id.clone(),
                                    m.decl.results.get(index)?.clone(),
                                    m.decl.parameters.clone(),
                                ))
                            })
                            .with_context(|| {
                                tf!(
                                    "无法推断 {name} 的第 {} 个返回值",
                                    "Can’t infer return value #{} of {name}",
                                    index + 1
                                )
                            })?
                    }
                }
            };
            receiver = self.instantiate(search, &owner, &shape, &params, &receiver)?;
        }
        ensure!(receiver.element.is_none(), tr("请先定位集合中的元素"));
        Ok((receiver.pkg, receiver.name))
    }
}
