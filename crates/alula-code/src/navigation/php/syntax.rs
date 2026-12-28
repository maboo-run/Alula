//! PHP names are relative to a namespace block and its imports, not a folder.
use super::*;
use tree_sitter::Node;

pub(super) fn children(n: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    (0..n.named_child_count()).filter_map(move |i| n.named_child(i))
}
pub(super) fn raw<'a>(n: Node<'_>, text: &'a str) -> &'a str {
    &text[n.byte_range()]
}
pub(super) fn name(n: Node<'_>, text: &str) -> Option<String> {
    Some(raw(n.child_by_field_name("name")?, text).to_ascii_lowercase())
}
pub(super) fn is_type(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "class_declaration" | "interface_declaration" | "trait_declaration" | "enum_declaration"
    )
}
pub(super) fn is_call(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "member_call_expression" | "nullsafe_member_call_expression" | "scoped_call_expression"
    )
}
fn is_name(n: Node<'_>) -> bool {
    matches!(n.kind(), "name" | "qualified_name" | "relative_name")
}
fn join(prefix: &str, local: &str) -> String {
    if prefix.is_empty() {
        local.to_owned()
    } else {
        format!("{prefix}\\{local}")
    }
}
#[derive(Default)]
pub(super) struct Scope {
    ns: String,
    imports: HashMap<String, String>,
}
impl Scope {
    fn import(&mut self, n: Node<'_>, text: &str) {
        if n.child_by_field_name("type").is_some() {
            return;
        }
        let group = n.child_by_field_name("body");
        let prefix = children(n)
            .find(|c| c.kind() == "namespace_name")
            .map_or("", |p| raw(p, text));
        for item in children(group.unwrap_or(n)).filter(|c| c.kind() == "namespace_use_clause") {
            if item.child_by_field_name("type").is_some() {
                continue;
            }
            let Some(path) = children(item).find(|c| is_name(*c)) else {
                continue;
            };
            let full = join(prefix, raw(path, text).trim_start_matches('\\')).to_ascii_lowercase();
            let alias = item
                .child_by_field_name("alias")
                .map(|a| raw(a, text).to_ascii_lowercase())
                .unwrap_or_else(|| short(&full).to_owned());
            self.imports.insert(alias, full);
        }
    }
    pub(super) fn local(&self, s: &str) -> String {
        join(&self.ns, &s.to_ascii_lowercase())
    }
    pub(super) fn resolve(&self, s: &str) -> String {
        let s = s.trim_start_matches('?').to_ascii_lowercase();
        if let Some(full) = s.strip_prefix('\\') {
            return full.into();
        }
        if let Some(local) = s.strip_prefix("namespace\\") {
            return self.local(local);
        }
        let first = s.split('\\').next().unwrap();
        if let Some(import) = self.imports.get(first) {
            return format!("{import}{}", &s[first.len()..]);
        }
        self.local(&s)
    }
}

pub(super) fn items<'a>(root: Node<'a>, text: &str, mut visit: impl FnMut(&Scope, Node<'a>)) {
    let mut scope = Scope::default();
    for item in children(root) {
        match item.kind() {
            "namespace_definition" => {
                scope = Scope {
                    ns: name(item, text).unwrap_or_default(),
                    ..Default::default()
                };
                if let Some(block) = item.child_by_field_name("body") {
                    for child in children(block) {
                        if child.kind() == "namespace_use_declaration" {
                            scope.import(child, text)
                        } else {
                            visit(&scope, child)
                        }
                    }
                    scope = Scope::default();
                }
            }
            "namespace_use_declaration" => scope.import(item, text),
            _ => visit(&scope, item),
        }
    }
}

pub(super) fn bases(scope: &Scope, n: Node<'_>, text: &str) -> Vec<String> {
    let clauses =
        children(n).filter(|c| matches!(c.kind(), "base_clause" | "class_interface_clause"));
    let traits = n
        .child_by_field_name("body")
        .into_iter()
        .flat_map(children)
        .filter(|c| c.kind() == "use_declaration");
    // PHP uses own members before traits, then the parent, then interfaces.
    traits
        .chain(clauses)
        .flat_map(children)
        .filter(|c| is_name(*c))
        .map(|c| scope.resolve(raw(c, text)))
        .collect()
}

pub(super) fn walk<'a>(
    root: Node<'a>,
    cancel: &AtomicBool,
    mut visit: impl FnMut(Node<'a>),
) -> Result<()> {
    let mut cursor = root.walk();
    loop {
        check_cancel(cancel)?;
        visit(cursor.node());
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Ok(());
            }
        }
    }
}

pub(crate) fn keys(root: Node<'_>, text: &str, cancel: &AtomicBool) -> Result<HashSet<String>> {
    let mut keys = HashSet::new();
    items(root, text, |scope, item| {
        if is_type(item)
            && let Some(n) = name(item, text)
        {
            keys.insert(format!("type:{}", scope.local(&n)));
            for base in bases(scope, item, text) {
                keys.insert(format!("base:{base}"));
            }
        }
        if item.kind() == "function_definition"
            && let Some(n) = name(item, text)
        {
            keys.insert(format!("fn:{}", scope.local(&n)));
        }
    });
    walk(root, cancel, |n| {
        if (is_call(n) || n.kind() == "method_declaration")
            && let Some(id) = n.child_by_field_name("name")
            && id.kind() == "name"
        {
            let prefix = if is_call(n) { "call" } else { "method" };
            keys.insert(format!("{prefix}:{}", raw(id, text).to_ascii_lowercase()));
        }
    })?;
    Ok(keys)
}

pub(super) fn typed(scope: &Scope, v: &str, owner: &str) -> Option<String> {
    let v = v.trim_start_matches('?');
    if v.is_empty() || v.contains(['|', '&', '(', ')']) {
        return None;
    }
    match v.to_ascii_lowercase().as_str() {
        "self" => Some(owner.into()),
        "static" | "$this" => Some("static".into()),
        "mixed" | "object" | "void" | "null" | "array" | "string" | "int" | "bool" | "float"
        | "callable" | "iterable" | "never" => None,
        _ => Some(scope.resolve(v)),
    }
}
pub(super) fn new_type<'a>(n: Node<'_>, text: &'a str) -> Option<&'a str> {
    if n.kind() != "object_creation_expression" {
        return None;
    }
    children(n).find(|c| is_name(*c)).map(|c| raw(c, text))
}
pub(super) fn annotation<'a>(
    comment: Node<'_>,
    text: &'a str,
    tag: &str,
    var: Option<&str>,
) -> Option<&'a str> {
    if comment.kind() != "comment" || !raw(comment, text).starts_with("/**") {
        return None;
    }
    let mut words = raw(comment, text).split_once(tag)?.1.split_whitespace();
    let ty = words.next()?;
    if var.is_some() && words.next() != var {
        return None;
    }
    Some(ty)
}
pub(super) fn singleton(name: &str) -> bool {
    matches!(name, "singleton" | "getinstance")
}

pub(super) fn returns(scope: &Scope, method: Node<'_>, text: &str, owner: &str) -> Option<String> {
    if let Some(ty) = method.child_by_field_name("return_type") {
        return typed(scope, raw(ty, text), owner);
    }
    if let Some(ty) = method
        .prev_named_sibling()
        .and_then(|doc| annotation(doc, text, "@return ", None))
    {
        return typed(scope, ty, owner);
    }
    direct_return(scope, method, text, owner).or_else(|| {
        name(method, text)
            .filter(|m| singleton(m))
            .map(|_| "static".to_owned())
    })
}
fn direct_return(scope: &Scope, method: Node<'_>, text: &str, owner: &str) -> Option<String> {
    let body = method.child_by_field_name("body")?;
    let mut result = children(body).filter(|c| c.kind() == "return_statement");
    let expr = result.next()?.named_child(0)?;
    if result.next().is_some() {
        return None;
    }
    if raw(expr, text) == "$this" {
        return Some("static".into());
    }
    typed(scope, new_type(expr, text)?, owner)
}

#[derive(Default)]
pub(super) struct Receiver {
    pub owner: String,
    pub steps: Vec<Step>,
}
pub(super) enum Step {
    Field(String),
    Method(String),
}

fn enclosing(n: Node<'_>, kind: impl Fn(Node<'_>) -> bool) -> Option<Node<'_>> {
    std::iter::successors(Some(n), |n| n.parent()).find(|n| kind(*n))
}
fn variable(scope: &Scope, n: Node<'_>, text: &str, depth: usize) -> Option<Receiver> {
    let var = raw(n, text);
    let mut node = n;
    // Only earlier direct assignments in the same lexical scope are bindings.
    while let Some(parent) = node.parent() {
        if matches!(parent.kind(), "compound_statement" | "program") {
            let mut prev = node.prev_named_sibling();
            while let Some(stmt) = prev {
                if let Some(ty) = annotation(stmt, text, "@var ", Some(var)) {
                    return Some(Receiver {
                        owner: typed(scope, ty, "")?,
                        steps: vec![],
                    });
                }
                if stmt.kind() == "expression_statement"
                    && let Some(assign) = stmt.named_child(0)
                    && assign.kind() == "assignment_expression"
                    && assign
                        .child_by_field_name("left")
                        .is_some_and(|l| raw(l, text) == var)
                {
                    return receiver(scope, assign.child_by_field_name("right")?, text, depth + 1);
                }
                prev = stmt.prev_named_sibling();
            }
        }
        if let Some(params) = parent.child_by_field_name("parameters") {
            let param = children(params).find(|p| {
                p.child_by_field_name("name")
                    .is_some_and(|v| raw(v, text) == var)
            })?;
            let ty = param.child_by_field_name("type")?;
            return receiver(scope, ty, text, depth + 1);
        }
        node = parent;
    }
    None
}
pub(super) fn receiver(scope: &Scope, n: Node<'_>, text: &str, depth: usize) -> Option<Receiver> {
    if depth >= 20 {
        return None;
    }
    if n.kind() == "parenthesized_expression" {
        return receiver(scope, n.named_child(0)?, text, depth + 1);
    }
    if is_call(n)
        || matches!(
            n.kind(),
            "member_access_expression" | "nullsafe_member_access_expression"
        )
    {
        let mut r = receiver(scope, object(n)?, text, depth + 1)?;
        let id = n.child_by_field_name("name")?;
        if id.kind() != "name" {
            return None;
        }
        r.steps.push(if is_call(n) {
            Step::Method(raw(id, text).to_ascii_lowercase())
        } else {
            Step::Field(raw(id, text).into())
        });
        return Some(r);
    }
    let v = new_type(n, text).unwrap_or_else(|| raw(n, text));
    if n.kind() == "variable_name" && v != "$this" {
        return variable(scope, n, text, depth);
    }
    let owner = match v.to_ascii_lowercase().as_str() {
        "self" | "static" | "$this" => scope.local(&name(enclosing(n, is_type)?, text)?),
        "parent" => {
            let clause = children(enclosing(n, is_type)?).find(|c| c.kind() == "base_clause")?;
            scope.resolve(raw(clause.named_child(0)?, text))
        }
        _ if is_name(n)
            || matches!(
                n.kind(),
                "named_type" | "optional_type" | "object_creation_expression"
            ) =>
        {
            typed(scope, v, "")?
        }
        _ => return None,
    };
    Some(Receiver {
        owner,
        steps: vec![],
    })
}
pub(super) fn object(n: Node<'_>) -> Option<Node<'_>> {
    n.child_by_field_name("object")
        .or_else(|| n.child_by_field_name("scope"))
}

// Reject structurally impossible implementations without attempting PHP's
// full type-variance analysis. Optional parameters may widen the call range.
#[derive(Default)]
pub(super) struct Signature {
    required: usize,
    capacity: usize,
    is_static: bool,
    visibility: u8,
}
impl Signature {
    pub(super) fn parse(method: Node<'_>, text: &str) -> Self {
        let mut sig = Self::default();
        for n in children(method) {
            match n.kind() {
                "static_modifier" => sig.is_static = true,
                "visibility_modifier" => {
                    sig.visibility = match raw(n, text).to_ascii_lowercase().as_str() {
                        "private" => 2,
                        "protected" => 1,
                        _ => 0,
                    }
                }
                "formal_parameters" => {
                    for param in children(n) {
                        match param.kind() {
                            "variadic_parameter" => sig.capacity = usize::MAX,
                            "simple_parameter" | "property_promotion_parameter" => {
                                sig.capacity = sig.capacity.saturating_add(1);
                                if param.child_by_field_name("default_value").is_none() {
                                    sig.required = sig.capacity
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        sig
    }
    pub(super) fn accepts(&self, contract: &Self) -> bool {
        self.is_static == contract.is_static
            && self.visibility <= contract.visibility
            && self.required <= contract.required
            && self.capacity >= contract.capacity
    }
}
