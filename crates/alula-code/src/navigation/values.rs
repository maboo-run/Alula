//! Follow only the value bound to a registration, import or object key.
//! In particular, descendants of the returned object are not its members.
use super::*;
use crate::vue::{Component, access, key, returned_object, returned_value, visit};
use ecma::{bindings, members};
use tree_sitter::Node;

#[derive(Clone, Copy)]
pub(super) enum Goal<'a> {
    Callable,
    Path(&'a [&'a str]),
    Store(&'a [&'a str]),
    Access(&'a str, &'a Goal<'a>),
    Element(&'a Goal<'a>),
    Return(&'a Goal<'a>),
    Construct(&'a Goal<'a>),
    Mixin(&'a str, Option<&'a str>),
}

pub(super) fn field<'t>(obj: Node<'t>, text: &str, name: &str) -> Option<Node<'t>> {
    obj.named_children(&mut obj.walk())
        .find(|&n| key(n).is_some_and(|k| &text[k.byte_range()] == name))
}

impl<'a> Goal<'a> {
    fn member(self) -> Option<(&'a str, Option<Self>)> {
        match self {
            Goal::Path([name]) => Some((name, None)),
            Goal::Path([name, rest @ ..]) => Some((name, Some(Goal::Path(rest)))),
            Goal::Access(name, inner) => Some((name, Some(*inner))),
            _ => None,
        }
    }
}

fn declaration<'t>(node: Node<'t>, text: &str, name: &str) -> Option<Node<'t>> {
    bindings::local(node, text, name).map(|local| local.owner)
}

fn unwrap(mut node: Node<'_>) -> Node<'_> {
    while matches!(
        node.kind(),
        "parenthesized_expression"
            | "as_expression"
            | "satisfies_expression"
            | "non_null_expression"
    ) && let Some(first) = node.named_child(0)
    {
        node = first;
    }
    node
}

fn factory<'t>(call: Node<'t>, text: &str, cancel: &AtomicBool) -> Result<Option<Node<'t>>> {
    let Some(func) = call.child_by_field_name("function").map(unwrap) else {
        return Ok(None);
    };
    let method = match func.kind() {
        "arrow_function" | "function_expression" => func,
        "identifier" => {
            let Some(decl) = declaration(func, text, &text[func.byte_range()]) else {
                return Ok(None);
            };
            decl.child_by_field_name("value").unwrap_or(decl)
        }
        "member_expression" => {
            let Some(owner) = func.child_by_field_name("object") else {
                return Ok(None);
            };
            let Some(method) = func
                .child_by_field_name("property")
                .and_then(|name| {
                    declaration(owner, text, &text[owner.byte_range()])
                        .and_then(|c| c.child_by_field_name("body"))
                        .and_then(|body| field(body, text, &text[name.byte_range()]))
                })
                .filter(|m| m.children(&mut m.walk()).any(|n| n.kind() == "static"))
            else {
                return Ok(None);
            };
            method
        }
        _ => return Ok(None),
    };
    let Some(value) = returned_value(method) else {
        return Ok(None);
    };
    // Singleton factories often initialize this.cache once and then return
    // it. Only accept one assignment to the exact returned property.
    if value.kind() == "member_expression"
        && value
            .child_by_field_name("object")
            .is_some_and(|n| n.kind() == "this")
    {
        let mut assignments = vec![];
        visit(method, cancel, |n| {
            if n.kind() == "assignment_expression"
                && n.child_by_field_name("left")
                    .is_some_and(|lhs| text[lhs.byte_range()] == text[value.byte_range()])
                && let Some(rhs) = n.child_by_field_name("right")
            {
                assignments.push(rhs);
            }
        })?;
        return Ok((assignments.len() == 1).then(|| assignments[0]));
    }
    Ok(Some(value))
}

fn at(search: &Search<'_>, id: &SourceId, label: Node<'_>) -> Vec<Target> {
    search.docs[id]
        .at_offset(id.clone(), members::offset(label), Evidence::Package)
        .into_iter()
        .collect()
}

pub(super) fn property(
    search: &mut Search<'_>,
    id: &SourceId,
    root: Node<'_>,
    label: Node<'_>,
    value: Node<'_>,
    member: Option<&str>,
) -> Result<Vec<Target>> {
    if let Some(name) = member {
        return follow(search, id, root, value, Goal::Path(&[name]), 0);
    }
    if matches!(value.kind(), "identifier" | "shorthand_property_identifier") {
        let targets = follow(search, id, root, value, Goal::Callable, 0)?;
        if !targets.is_empty() {
            return Ok(targets);
        }
    }
    if search.q.intent == Intent::Implementations
        && !matches!(
            value.kind(),
            "method_definition" | "function_expression" | "arrow_function"
        )
    {
        return Ok(vec![]);
    }
    Ok(at(search, id, label))
}

pub(super) fn member(
    search: &mut Search<'_>,
    component: &Component<'_>,
    pos: usize,
    name: &str,
) -> Result<Vec<Target>> {
    let root = component.script.root_node();
    let Some(node) = root.named_descendant_for_byte_range(pos, pos + 1) else {
        return Ok(vec![]);
    };
    let parent = node.parent();
    let value = parent
        .and_then(|p| p.child_by_field_name("value"))
        .unwrap_or(node);
    // A computed property can return a different callback in each branch.
    // Returns owned by a nested function belong to a different object.
    if let Some(entry) = parent
        && entry
            .parent()
            .and_then(|n| n.parent())
            .and_then(key)
            .is_some_and(|k| &search.q.text[k.byte_range()] == "computed")
    {
        let function = entry.child_by_field_name("value").unwrap_or(entry);
        let mut values = vec![];
        visit(function, search.q.cancel, |n| {
            if n.kind() != "return_statement" {
                return;
            }
            let mut ancestor = n.parent();
            while let Some(owner) = ancestor {
                if owner == function {
                    values.extend(n.named_child(0));
                    return;
                }
                if matches!(
                    owner.kind(),
                    "arrow_function"
                        | "method_definition"
                        | "function_expression"
                        | "function_declaration"
                ) {
                    return;
                }
                ancestor = owner.parent();
            }
        })?;
        if values.is_empty() {
            values.extend(returned_value(function));
        }
        let mut targets = vec![];
        for value in values {
            targets.extend(follow(
                search,
                search.q.source,
                root,
                value,
                Goal::Path(&[name]),
                0,
            )?);
        }
        return Ok(targets);
    }
    follow(search, search.q.source, root, value, Goal::Path(&[name]), 0)
}

pub(super) fn follow(
    search: &mut Search<'_>,
    id: &SourceId,
    root: Node<'_>,
    node: Node<'_>,
    goal: Goal<'_>,
    depth: usize,
) -> Result<Vec<Target>> {
    let cancel = search.q.cancel;
    check_cancel(cancel)?;
    // Limit total work too: a cycle of repeated spreads has many shallow branches.
    if depth >= 32 || search.value_steps >= 1024 {
        search.truncated = true;
        return Ok(vec![]);
    }
    search.value_steps += 1;
    let text = &search.docs[id].text;
    let node = unwrap(node);
    let next = depth + 1;
    match node.kind() {
        "identifier"
        | "type_identifier"
        | "shorthand_property_identifier"
        | "shorthand_property_identifier_pattern" => {
            let name = &text[node.byte_range()];
            if let Some(binding) = bindings::local(node, text, name) {
                let decl = binding.owner;
                if decl.kind() == "variable_declarator" {
                    if let Some(label) = binding.key
                        && let Some(value) = decl.child_by_field_name("value")
                    {
                        let key = text[label.byte_range()].to_owned();
                        return follow(search, id, root, value, Goal::Access(&key, &goal), next);
                    }
                    if let Some(ty) = type_name(decl)
                        && decl.child_by_field_name("value").is_none()
                    {
                        return follow(search, id, root, ty, Goal::Construct(&goal), next);
                    }
                } else if decl.kind() == "for_in_statement" {
                    if let Some(iter) = decl.child_by_field_name("right") {
                        return follow(search, id, root, iter, Goal::Element(&goal), next);
                    }
                } else if decl.child_by_field_name("name") != Some(binding.label) {
                    if let Some(ty) = binding.label.parent().and_then(type_name) {
                        return follow(search, id, root, ty, Goal::Construct(&goal), next);
                    }
                    if let Some(array) = callback_array(binding, text) {
                        return follow(search, id, root, array, Goal::Element(&goal), next);
                    }
                    return Ok(vec![]);
                }
                return follow(search, id, root, decl, goal, next);
            }
            let name = name.to_owned();
            return imported(search, id, root, &name, goal, next);
        }
        "function_declaration" | "arrow_function" | "function_expression" | "method_definition"
            if matches!(goal, Goal::Return(_)) =>
        {
            if let Goal::Return(inner) = goal
                && let Some(value) = returned_value(node)
            {
                return follow(search, id, root, value, *inner, next);
            }
        }
        "function_declaration" if matches!(goal, Goal::Callable) => {
            return Ok(at(
                search,
                id,
                node.child_by_field_name("name").unwrap_or(node),
            ));
        }
        "variable_declarator" => {
            if goal.member().is_some()
                && node
                    .child_by_field_name("value")
                    .is_none_or(|n| matches!(n.kind(), "null" | "undefined"))
                && let Some(name) = node
                    .child_by_field_name("name")
                    .filter(|n| n.kind() == "identifier")
            {
                // A pair of aliases may assign each other before setup. Skip
                // just the active edge, leaving other initializers searchable.
                let binding = (id.clone(), name.start_byte());
                if search.initializing.contains(&binding) {
                    return Ok(vec![]);
                }
                search.initializing.push(binding);
                let result = initialized_member(search, id, root, name, goal, next);
                search.initializing.pop();
                return result;
            }
            if let Some(value) = node.child_by_field_name("value") {
                if matches!(goal, Goal::Callable)
                    && matches!(
                        unwrap(value).kind(),
                        "function_expression" | "arrow_function"
                    )
                {
                    return Ok(at(
                        search,
                        id,
                        node.child_by_field_name("name").unwrap_or(node),
                    ));
                }
                return follow(search, id, root, value, goal, next);
            }
        }
        "arrow_function" | "function_expression" if matches!(goal, Goal::Callable) => {
            return Ok(at(search, id, node));
        }
        "new_expression" | "call_expression" if matches!(goal, Goal::Store(_)) => {
            if let Goal::Store(path) = goal
                && let Some(options) = vue::store::store_options(root, node, text, cancel)?
            {
                return follow(search, id, root, options, Goal::Path(path), next);
            }
        }
        "new_expression" => {
            if let Some(constructor) = node.child_by_field_name("constructor") {
                return follow(search, id, root, constructor, Goal::Construct(&goal), next);
            }
        }
        "this" | "super" => {
            let Some((body, is_static)) = members::receiver(node) else {
                return Ok(vec![]);
            };
            if body.kind() == "object" {
                let direct = follow(search, id, root, body, goal, next)?;
                if !direct.is_empty() {
                    return Ok(direct);
                }
                if let Some(options) = members::options(body, &search.docs[id].text)
                    && let Goal::Path([name]) = goal
                {
                    let hits = follow(search, id, root, options, Goal::Mixin(name, None), next)?;
                    if hits.is_empty() && id == search.q.source {
                        if search.lang.compatible(LanguageId::JavaScript)
                            && search.q.intent == Intent::Declaration
                            && options
                                .parent()
                                .is_some_and(|p| p.kind() == "export_statement")
                        {
                            let users = vue::relations::mixin_users(search, name)?;
                            if !users.is_empty() {
                                return Ok(users);
                            }
                        }
                        return vue::instance::globals(search, root, name, None);
                    }
                    return Ok(hits);
                }
                return Ok(vec![]);
            }
            if let Some(class) = body.parent() {
                let receiver = if node.kind() == "super" {
                    members::base(class)
                } else {
                    Some(class)
                };
                if let Some(receiver) = receiver {
                    let goal = if is_static {
                        goal
                    } else {
                        Goal::Construct(&goal)
                    };
                    return follow(search, id, root, receiver, goal, next);
                }
            }
        }
        "class_declaration" | "class" | "abstract_class_declaration" | "interface_declaration" => {
            let (is_static, member) = match goal {
                Goal::Construct(inner) => (false, inner.member()),
                _ => (true, goal.member()),
            };
            let Some((name, rest)) = member else {
                return Ok(vec![]);
            };
            if let Some(body) = node.child_by_field_name("body")
                && let Some((label, value)) =
                    members::class_entry(body, text, name, is_static, cancel)?
            {
                if let Some(rest) = rest {
                    if let Some(ty) = type_name(value) {
                        return follow(search, id, root, ty, Goal::Construct(&rest), next);
                    }
                    let value = if value.kind() == "method_definition"
                        && value.children(&mut value.walk()).any(|c| c.kind() == "get")
                    {
                        returned_value(value).unwrap_or(value)
                    } else {
                        value
                    };
                    return follow(search, id, root, value, rest, next);
                }
                return Ok(at(search, id, label));
            }
            if let Some(base) = members::base(node) {
                return follow(search, id, root, base, goal, next);
            }
        }
        "member_expression" | "subscript_expression" => {
            if let Goal::Path([name]) = goal
                && id == search.q.source
                && vue::instance::global(root, node, text)
            {
                return vue::instance::globals(search, root, name, None);
            }
            if let Some((obj, prop)) = access(node) {
                let name = text[prop.byte_range()].to_owned();
                return follow(search, id, root, obj, Goal::Access(&name, &goal), next);
            }
            if node
                .child_by_field_name("index")
                .is_some_and(|index| index.kind() == "number")
                && let Some(object) = node.child_by_field_name("object")
            {
                return follow(search, id, root, object, Goal::Element(&goal), next);
            }
        }
        "binary_expression"
            if node
                .child_by_field_name("operator")
                .is_some_and(|op| matches!(op.kind(), "||" | "??" | "&&")) =>
        {
            let mut hits = vec![];
            for value in ["left", "right"]
                .into_iter()
                .filter_map(|f| node.child_by_field_name(f))
            {
                hits.extend(follow(search, id, root, value, goal, next)?);
            }
            return Ok(hits);
        }
        "array" => {
            if let Goal::Element(inner) = goal {
                let mut hits = vec![];
                for v in node
                    .named_children(&mut node.walk())
                    .filter(|n| !n.is_extra())
                {
                    if hits.len() >= LIMIT || search.value_steps >= 1024 {
                        search.truncated = true;
                        hits.truncate(LIMIT);
                        break;
                    }
                    if v.kind() == "spread_element"
                        && let Some(array) = v.named_child(0)
                    {
                        hits.extend(follow(search, id, root, array, goal, next)?);
                    } else {
                        hits.extend(follow(search, id, root, v, *inner, next)?);
                    }
                }
                return Ok(hits);
            }
        }
        "call_expression" if !matches!(goal, Goal::Callable) => {
            let Some(func) = node.child_by_field_name("function") else {
                return Ok(vec![]);
            };
            let Some(args) = node.child_by_field_name("arguments") else {
                return Ok(vec![]);
            };
            match &text[func.byte_range()] {
                "defineStore" if matches!(goal, Goal::Return(_)) => {
                    let Some(options) = args.named_child(1).or_else(|| args.named_child(0)) else {
                        return Ok(vec![]);
                    };
                    if let Goal::Return(inner) = goal
                        && options.kind() == "object"
                    {
                        if let Some(actions) = field(options, text, "actions")
                            .and_then(|a| a.child_by_field_name("value"))
                        {
                            return follow(search, id, root, actions, *inner, next);
                        }
                        return Ok(vec![]);
                    }
                    return follow(search, id, root, options, goal, next);
                }
                "defineComponent" | "Vue.extend" | "reactive" | "shallowReactive"
                | "Object.freeze" => {
                    if let Some(value) = args.named_child(0) {
                        return follow(search, id, root, value, goal, next);
                    }
                }
                _ => {}
            }
            if let Some((array, op)) = access(func) {
                match &text[op.byte_range()] {
                    "find" | "findLast" | "at" => {
                        return follow(search, id, root, array, Goal::Element(&goal), next);
                    }
                    "filter" | "slice" | "sort" | "reverse" if matches!(goal, Goal::Element(_)) => {
                        return follow(search, id, root, array, goal, next);
                    }
                    _ => {}
                }
            }
            if let Some(value) = factory(node, text, cancel)? {
                return follow(search, id, root, value, goal, next);
            }
            if matches!(
                func.kind(),
                "identifier" | "member_expression" | "subscript_expression"
            ) {
                return follow(search, id, root, func, Goal::Return(&goal), next);
            }
        }
        "object" => match goal {
            Goal::Path([_, ..]) | Goal::Access(..) => {
                let (name, rest) = goal.member().unwrap();
                if let Some(entry) = field(node, text, name)
                    && let Some(label) = key(entry)
                {
                    let value = entry.child_by_field_name("value").unwrap_or(entry);
                    let Some(rest) = rest else {
                        return property(search, id, root, label, value, None);
                    };
                    // Vuex state may be a factory rather than an object literal.
                    let value = if name == "state" {
                        returned_value(value).unwrap_or(value)
                    } else {
                        value
                    };
                    return follow(search, id, root, value, rest, next);
                }
                let spreads = node
                    .named_children(&mut node.walk())
                    .filter(|n| n.kind() == "spread_element")
                    .filter_map(|n| n.named_child(0))
                    .collect::<Vec<_>>();
                for spread in spreads.into_iter().rev() {
                    let found = follow(search, id, root, spread, goal, next)?;
                    if !found.is_empty() {
                        return Ok(found);
                    }
                }
            }
            Goal::Mixin(name, member) => {
                let mut groups = vec![];
                for section in ["methods", "computed", "data", "setup", "props", "inject"] {
                    let Some(entry) = field(node, text, section) else {
                        continue;
                    };
                    let group = match section {
                        "data" | "setup" => returned_object(entry),
                        _ => entry.child_by_field_name("value"),
                    };
                    groups.extend(group);
                }
                let inherited = inherited(node, text);
                let mut assigned = vec![];
                if member.is_none() && text[node.byte_range()].contains(name) {
                    visit(node, cancel, |n| {
                        if n.kind() == "assignment_expression"
                            && let Some((obj, prop)) =
                                n.child_by_field_name("left").and_then(crate::vue::access)
                            && obj.kind() == "this"
                            && &text[prop.byte_range()] == name
                            && n.child_by_field_name("right").is_some_and(|v| {
                                matches!(
                                    v.kind(),
                                    "call_expression" | "arrow_function" | "function_expression"
                                )
                            })
                        {
                            assigned.push(prop);
                        }
                    })?;
                }
                let mut path = vec![name];
                path.extend(member);
                for group in groups {
                    let found = follow(search, id, root, group, Goal::Path(&path), next)?;
                    if !found.is_empty() {
                        return Ok(found);
                    }
                }
                if !assigned.is_empty() {
                    return Ok(assigned
                        .into_iter()
                        .flat_map(|label| at(search, id, label))
                        .collect());
                }
                for base in inherited.into_iter().rev() {
                    let found = follow(search, id, root, base, goal, next)?;
                    if !found.is_empty() {
                        return Ok(found);
                    }
                }
            }
            _ => {}
        },
        _ => {}
    }
    Ok(vec![])
}

// Singletons are often assigned by setup() and read by a separate getter.
// Follow writes to that exact lexical binding. A catch block may supply a
// no-op object; consult it only when normal initialization has no target.
fn initialized_member(
    search: &mut Search<'_>,
    id: &SourceId,
    root: Node<'_>,
    label: Node<'_>,
    goal: Goal<'_>,
    next: usize,
) -> Result<Vec<Target>> {
    let text = &search.docs[id].text;
    let name = &text[label.byte_range()];
    let mut writes = [vec![], vec![]];
    visit(root, search.q.cancel, |n| {
        if n.kind() == "assignment_expression"
            && let Some(lhs) = n.child_by_field_name("left")
            && lhs.kind() == "identifier"
            && &text[lhs.byte_range()] == name
            && let Some(rhs) = n.child_by_field_name("right")
            && !matches!(rhs.kind(), "null" | "undefined")
            && bindings::local(lhs, text, name).is_some_and(|b| b.label == label)
        {
            let fallback = std::iter::successors(n.parent(), |p| p.parent())
                .any(|p| p.kind() == "catch_clause");
            writes[usize::from(fallback)].push(rhs);
        }
    })?;
    for group in writes {
        let mut hits = vec![];
        for value in group {
            if hits.len() >= LIMIT || search.value_steps >= 1024 {
                search.truncated = true;
                break;
            }
            hits.extend(follow(search, id, root, value, goal, next)?);
        }
        if !hits.is_empty() {
            return Ok(hits);
        }
    }
    Ok(vec![])
}

fn inherited<'t>(options: Node<'t>, text: &str) -> Vec<Node<'t>> {
    let mut entries = vec![];
    if let Some(base) = field(options, text, "extends").and_then(|n| n.child_by_field_name("value"))
    {
        entries.push(base);
    }
    if let Some(array) = field(options, text, "mixins").and_then(|n| n.child_by_field_name("value"))
    {
        entries.extend(array.named_children(&mut array.walk()));
    }
    entries
}

fn imported(
    search: &mut Search<'_>,
    id: &SourceId,
    root: Node<'_>,
    name: &str,
    goal: Goal<'_>,
    next: usize,
) -> Result<Vec<Target>> {
    let first = goal.member().map(|(name, _)| name);
    let (namespace, targets) = ecma::imported_from(search, id, root, name, first)?;
    let goal = match goal {
        Goal::Access(_, inner) if namespace => *inner,
        Goal::Path([_]) if namespace => return Ok(targets),
        Goal::Path([_, rest @ ..]) if namespace => Goal::Path(rest),
        _ => goal,
    };
    exports(search, targets, goal, next)
}

pub(super) fn factory_member(search: &mut Search<'_>, targets: Vec<Target>) -> Result<Vec<Target>> {
    let name = search.name.clone();
    exports(search, targets, Goal::Return(&Goal::Path(&[&name])), 0)
}

fn exports(
    search: &mut Search<'_>,
    targets: Vec<Target>,
    goal: Goal<'_>,
    next: usize,
) -> Result<Vec<Target>> {
    let cancel = search.q.cancel;
    let mut hits = vec![];
    for target in targets {
        let source = &target.source;
        let doc = &search.docs[source];
        let Some(pos) = target.position.offset(&doc.text) else {
            continue;
        };
        let tree = if LanguageId::detect(source.path()) == LanguageId::Vue {
            crate::vue::script(&doc.text, cancel)?
        } else {
            crate::syntax::parse_source(source.path(), &doc.text, cancel)?
        };
        let root = tree.root_node();
        let Some(mut exported) = root.named_descendant_for_byte_range(pos, pos + 1) else {
            continue;
        };
        if exported.parent().is_some_and(|p| {
            matches!(
                p.kind(),
                "import_clause" | "namespace_import" | "import_specifier" | "export_specifier"
            )
        }) {
            continue;
        }
        // An anonymous default export may start with a callee identifier.
        while let Some(parent) = exported.parent()
            && parent.start_byte() == pos
            && parent.kind() != "program"
        {
            exported = parent;
        }
        if let Some(class) = exported
            .parent()
            .filter(|n| n.kind() == "class_declaration")
        {
            exported = class;
        }
        hits.extend(follow(search, source, root, exported, goal, next)?);
    }
    Ok(hits)
}

// Destructuring a composable does not change the public name on its
// return value. Follow the source property, including shorthand and aliases.
pub(super) fn bound_value(
    search: &mut Search<'_>,
    component: &Component<'_>,
    pos: usize,
) -> Result<Vec<Target>> {
    let root = component.script.root_node();
    let Some(id) = root.named_descendant_for_byte_range(pos, pos + 1) else {
        return Ok(vec![]);
    };
    let Some(mut pattern) = id.parent() else {
        return Ok(vec![]);
    };
    if id.kind() == "shorthand_property_identifier" || pattern.kind() == "pair" {
        let value = pattern.child_by_field_name("value").unwrap_or(id);
        if matches!(value.kind(), "identifier" | "shorthand_property_identifier") {
            return follow(search, search.q.source, root, value, Goal::Callable, 0);
        }
    }
    let mut key = id;
    if pattern.kind() == "pair_pattern" {
        key = pattern.child_by_field_name("key").unwrap_or(id);
        let Some(obj) = pattern.parent() else {
            return Ok(vec![]);
        };
        pattern = obj;
    }
    if pattern.kind() == "object_pattern"
        && let Some(value) = pattern
            .parent()
            .filter(|n| n.kind() == "variable_declarator")
            .and_then(|n| n.child_by_field_name("value"))
    {
        let name = &search.q.text[key.byte_range()];
        return follow(search, search.q.source, root, value, Goal::Path(&[name]), 0);
    }
    Ok(vec![])
}

fn type_name(node: Node<'_>) -> Option<Node<'_>> {
    let ty = node.child_by_field_name("type")?.named_child(0)?;
    if ty.kind() == "generic_type" {
        return ty.child_by_field_name("name");
    }
    (ty.kind() == "type_identifier").then_some(ty)
}

// Only the element parameter of a known array callback refers to the items.
fn callback_array<'t>(binding: bindings::Local<'t>, text: &str) -> Option<Node<'t>> {
    let func = binding.owner;
    let first = func
        .child_by_field_name("parameter")
        .or_else(|| func.child_by_field_name("parameters")?.named_child(0))?;
    if first != binding.label && first.child_by_field_name("pattern") != Some(binding.label) {
        return None;
    }
    let args = func
        .parent()
        .filter(|p| p.kind() == "arguments" && p.named_child(0) == Some(func))?;
    let (array, op) = access(args.parent()?.child_by_field_name("function")?)?;
    matches!(
        &text[op.byte_range()],
        "find"
            | "findIndex"
            | "findLast"
            | "map"
            | "filter"
            | "some"
            | "every"
            | "forEach"
            | "flatMap"
    )
    .then_some(array)
}
