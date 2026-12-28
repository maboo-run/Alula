//! Resolve template, component-instance and lexical names separately. Never
//! use an unrelated project's spelling matches for a component-local name.
use super::*;
use crate::{LanguageId, SymbolKind, grammars};
use std::collections::{BTreeMap, HashMap};
use tree_sitter::{Point, Tree};

enum Scope {
    Local(Span),
    Template(TemplateLocal),
    Module,
    Setup,
    Instance,
    Prop,
}

enum Use {
    Definition(Scope),
    Script,
    Import(Span),
    Instance,
    Props,
    Member(usize),
    Store,
    Child(Span),
    NestedChild(Span, Span),
    Emit(Span),
    Listener(Span),
    Template,
    Tag,
    Prop(Span),
    Path,
}

pub(crate) struct Site<'a> {
    pub at: usize,
    pub name: &'a str,
    usage: Use,
}

impl Site<'_> {
    pub fn kind(&self) -> SymbolKind {
        if matches!(self.usage, Use::Definition(_)) {
            SymbolKind::Definition
        } else {
            SymbolKind::Reference
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Link<'a> {
    Local(usize),
    Import(&'a str),
    File(&'a str),
    Prop(&'a str, &'a str),
    Instance(&'a str, Option<&'a str>),
    Member(usize, &'a str),
    Store(StoreKey<'a>),
    Child(&'a str, &'a str),
    NestedChild(&'a str, &'a str, &'a str),
    Emit(&'a str),
    Listener(&'a str, &'a str),
    Missing,
}

pub(crate) struct Component<'a> {
    text: &'a str,
    pub script: Tree,
    scripts: Vec<Span>,
    extension: &'static str,
    sites: BTreeMap<usize, Site<'a>>,
    declarations: HashMap<&'a str, Vec<usize>>,
    components: HashMap<String, Link<'a>>,
    imports: HashMap<&'a str, usize>,
    props_object: Option<&'a str>,
    props: HashMap<String, usize>,
    pub assigned: HashMap<&'a str, usize>,
    exposed: HashMap<&'a str, usize>,
    public: HashMap<&'a str, usize>,
    refs: Vec<(Span, Span)>,
    listeners: Vec<Listener>,
    emitter: Option<&'a str>,
    mappings: HashMap<&'a str, StoreKey<'a>>,
    store_sites: HashMap<usize, StoreKey<'a>>,
    setup: Option<Span>,
}

fn camel(name: &str) -> String {
    let mut chunks = name.split('-');
    let mut name = chunks.next().unwrap_or_default().to_owned();
    for chunk in chunks {
        let mut rest = chunk.chars();
        if let Some(first) = rest.next() {
            name.extend(first.to_uppercase());
            name.push_str(rest.as_str());
        }
    }
    name
}

fn component_key(name: &str) -> String {
    let mut key = camel(name);
    if let Some(first) = key.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    key
}

pub(crate) fn visit<'t>(
    root: Node<'t>,
    cancel: &AtomicBool,
    mut f: impl FnMut(Node<'t>),
) -> Result<()> {
    let mut cursor = root.walk();
    loop {
        check_cancel(cancel)?;
        let n = cursor.node();
        if n.is_named() && !n.is_missing() {
            f(n);
        }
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

pub(crate) fn key(n: Node<'_>) -> Option<Node<'_>> {
    let node = match n.kind() {
        "pair" => n.child_by_field_name("key")?,
        "method_definition"
        | "method_signature"
        | "property_signature"
        | "public_field_definition" => n.child_by_field_name("name")?,
        "field_definition" => n.child_by_field_name("property")?,
        "shorthand_property_identifier" | "string" => n,
        _ => return None,
    };
    match node.kind() {
        "string" => node.named_child(0),
        "computed_property_name" => None,
        _ => Some(node),
    }
}

// Only follow a literal import in an explicit async component factory.
// Never evaluate arbitrary component registration code.
fn lazy_import<'a>(mut n: Node<'a>, text: &str) -> Option<Node<'a>> {
    if n.kind() == "call_expression"
        && &text[n.child_by_field_name("function")?.byte_range()] == "defineAsyncComponent"
    {
        n = n.child_by_field_name("arguments")?.named_child(0)?;
    }
    if n.kind() != "arrow_function" {
        return None;
    }
    let call = n.child_by_field_name("body")?;
    if call.kind() != "call_expression" || call.child_by_field_name("function")?.kind() != "import"
    {
        return None;
    }
    let arg = call.child_by_field_name("arguments")?.named_child(0)?;
    module_source(arg)
}

pub(crate) fn returned_object(method: Node<'_>) -> Option<Node<'_>> {
    returned_value(method).filter(|value| value.kind() == "object")
}

pub(crate) fn returned_value(mut method: Node<'_>) -> Option<Node<'_>> {
    if method.kind() == "pair" {
        method = method.child_by_field_name("value")?;
    }
    let body = method.child_by_field_name("body")?;
    let mut value = if body.kind() == "statement_block" {
        body.named_children(&mut body.walk())
            .find(|n| n.kind() == "return_statement")?
            .named_child(0)?
    } else {
        body
    };
    if value.kind() == "parenthesized_expression" {
        value = value.named_child(0)?;
    }
    Some(value)
}

fn scope(node: Node<'_>, setup: &Option<Span>) -> Scope {
    let mut at = node;
    while let Some(parent) = at.parent() {
        match parent.kind() {
            "statement_block"
            | "arrow_function"
            | "function_expression"
            | "function_declaration"
            | "method_definition"
            | "for_statement"
            | "for_in_statement"
            | "catch_clause" => return Scope::Local(parent.byte_range()),
            _ => at = parent,
        }
    }
    if setup
        .as_ref()
        .is_some_and(|r| r.contains(&node.start_byte()))
    {
        Scope::Setup
    } else {
        Scope::Module
    }
}

fn binding(mut n: Node<'_>) -> bool {
    while let Some(p) = n.parent() {
        match p.kind() {
            "object_pattern" | "array_pattern" | "rest_pattern" => n = p,
            "pair_pattern" if p.child_by_field_name("value") == Some(n) => n = p,
            "assignment_pattern" | "object_assignment_pattern"
                if p.child_by_field_name("left") == Some(n) =>
            {
                n = p
            }
            "variable_declarator" => return p.child_by_field_name("name") == Some(n),
            "formal_parameters" => return true,
            "required_parameter" | "optional_parameter" => {
                return p.child_by_field_name("pattern") == Some(n);
            }
            "arrow_function" => return p.child_by_field_name("parameter") == Some(n),
            _ => return false,
        }
    }
    false
}

impl<'a> Component<'a> {
    pub fn parse(text: &'a str, cancel: &AtomicBool) -> Result<Self> {
        let html = syntax::parse(grammars::get(LanguageId::Vue, false).unwrap(), text, cancel)?;
        Self::read(html.root_node(), text, cancel)
    }

    pub fn read(root: Node<'_>, text: &'a str, cancel: &AtomicBool) -> Result<Self> {
        let blocks = Blocks::read(root, text, cancel)?;
        let script = blocks.script(text, cancel)?;
        let mut doc = Self {
            text,
            script: script.clone(),
            extension: if blocks.jsx && !blocks.typed {
                "jsx"
            } else {
                blocks.extension()
            },
            scripts: blocks.scripts,
            sites: BTreeMap::new(),
            declarations: HashMap::new(),
            components: HashMap::new(),
            imports: HashMap::new(),
            props_object: None,
            props: HashMap::new(),
            assigned: HashMap::new(),
            exposed: HashMap::new(),
            public: HashMap::new(),
            refs: blocks.refs,
            listeners: vec![],
            emitter: None,
            mappings: HashMap::new(),
            store_sites: HashMap::new(),
            setup: blocks.setup,
        };
        let root = script.root_node();
        visit(root, cancel, |n| doc.script_node(n))?;
        if !blocks.expressions.is_empty() {
            let source = project(text, &blocks.expressions, true);
            let tree = syntax::parse(
                grammars::get(LanguageId::TypeScript, false).unwrap(),
                &source,
                cancel,
            )?;
            visit(tree.root_node(), cancel, |n| {
                if n.kind() == "call_expression" {
                    doc.call(n);
                } else if matches!(n.kind(), "identifier" | "shorthand_property_identifier") {
                    let i = blocks
                        .locals
                        .partition_point(|local| local.names.end <= n.start_byte());
                    let usage = match blocks.locals.get(i) {
                        Some(local) if local.names.contains(&n.start_byte()) => {
                            Use::Definition(Scope::Template(local.clone()))
                        }
                        _ if binding(n) => Use::Definition(scope(n, &None)),
                        _ => Use::Template,
                    };
                    doc.add(n.byte_range(), usage);
                } else if let Some(usage) = doc.property(n) {
                    doc.add(n.byte_range(), usage);
                }
            })?;
        }
        for tag in blocks.tags {
            doc.add(tag, Use::Tag);
        }
        for listener in blocks.listeners {
            if doc
                .components
                .contains_key(&component_key(&text[listener.tag.clone()]))
            {
                doc.add(listener.event.clone(), Use::Listener(listener.tag.clone()));
                doc.listeners.push(listener);
            }
        }
        for (prop, tag) in blocks.props {
            doc.add(prop, Use::Prop(tag));
        }
        Ok(doc)
    }

    fn add(&mut self, range: Span, usage: Use) {
        let at = range.start;
        if range.is_empty()
            || range.len() > 1024
            || self.sites.len() >= MAX_CAPTURES
            || self.sites.contains_key(&at)
        {
            return;
        }
        let name = &self.text[range];
        if let Use::Definition(scope) = &usage {
            self.declarations.entry(name).or_default().push(at);
            if matches!(scope, Scope::Prop) {
                self.props.insert(camel(name), at);
            }
        }
        self.sites.insert(at, Site { at, name, usage });
    }

    fn property(&self, n: Node<'_>) -> Option<Use> {
        let parent = match n.kind() {
            "property_identifier" => n.parent().filter(|p| p.kind() == "member_expression")?,
            "string_fragment" => n
                .parent()?
                .parent()
                .filter(|p| p.kind() == "subscript_expression")?,
            _ => return None,
        };
        let (object, property) = access(parent)?;
        if n != property {
            return None;
        }
        let spelling = &self.text[object.byte_range()];
        if spelling == "this" {
            return Some(Use::Instance);
        }
        if spelling == "this.$props" || self.props_object.unwrap_or("props") == spelling {
            return Some(Use::Props);
        }
        // Keep the receiver, so that e.g. this.dialog.close and this.menu.close
        // never share a definition or a reference list.
        if object.kind() == "identifier" {
            return Some(Use::Member(object.start_byte()));
        }
        let (receiver, owner) = access(object)?;
        if let Some((parent, prop)) = access(receiver)
            && &self.text[prop.byte_range()] == "$refs"
            && let Some((base, outer)) = access(parent)
            && access(base).is_some_and(|(obj, prop)| {
                obj.kind() == "this" && &self.text[prop.byte_range()] == "$refs"
            })
        {
            return Some(Use::NestedChild(outer.byte_range(), owner.byte_range()));
        }
        if &self.text[receiver.byte_range()] == "$refs"
            || access(receiver).is_some_and(|(base, prop)| {
                base.kind() == "this" && &self.text[prop.byte_range()] == "$refs"
            })
        {
            return Some(Use::Child(owner.byte_range()));
        }
        if self.setup.is_some()
            && receiver.kind() == "identifier"
            && &self.text[owner.byte_range()] == "value"
            && self
                .refs
                .iter()
                .any(|(r, _)| self.text[r.clone()] == self.text[receiver.byte_range()])
        {
            return Some(Use::Child(receiver.byte_range()));
        }
        matches!(receiver.kind(), "this" | "identifier").then_some(Use::Member(owner.start_byte()))
    }

    fn store_site(&mut self, span: Span, key: StoreKey<'a>) {
        self.store_sites.insert(span.start, key);
        self.add(span, Use::Store);
    }

    fn instance_receiver(&self, node: Node<'_>) -> bool {
        node.kind() == "this"
            || (node.kind() == "identifier"
                && matches!(self.lookup(&self.text[node.byte_range()],node.start_byte(),&Use::Script), Link::Local(at) if self.aliases_this(at)))
    }

    fn call(&mut self, call: Node<'_>) {
        if let Some(func) = call.child_by_field_name("function")
            && let Some(arg) = call
                .child_by_field_name("arguments")
                .and_then(|n| n.named_child(0))
            && arg.kind() == "string"
            && arg.named_child_count() == 1
            && let Some(event) = arg.named_child(0)
        {
            let spelling = &self.text[func.byte_range()];
            let emit = if spelling == "$emit" {
                Some(func)
            } else {
                access(func)
                    .filter(|(obj, method)| {
                        self.instance_receiver(*obj) && &self.text[method.byte_range()] == "$emit"
                    })
                    .map(|(_, method)| method)
            };
            if let Some(emit) = emit {
                self.add(emit.byte_range(), Use::Emit(event.byte_range()));
            }
            if emit.is_some() || self.emitter == Some(spelling) {
                self.add(event.byte_range(), Use::Emit(event.byte_range()));
            }
        }
        if let Some((method, path, key)) =
            store::action(call, self.text, |receiver| self.instance_receiver(receiver))
        {
            self.store_site(method, key);
            self.store_site(path, key);
        }
    }

    fn script_node(&mut self, n: Node<'_>) {
        let Some(parent) = n.parent() else { return };
        match n.kind() {
            "export_statement" => {
                if let Some(class) = n
                    .child_by_field_name("declaration")
                    .filter(|v| v.kind() == "class_declaration")
                    && n.children(&mut n.walk()).any(|c| c.kind() == "default")
                    && let Some(body) = class.child_by_field_name("body")
                {
                    for method in body.named_children(&mut body.walk()) {
                        if matches!(
                            method.kind(),
                            "method_definition" | "field_definition" | "public_field_definition"
                        ) && !method
                            .children(&mut method.walk())
                            .any(|c| c.kind() == "static")
                            && let Some(name) = key(method)
                        {
                            self.add(name.byte_range(), Use::Definition(Scope::Instance));
                        }
                    }
                }
                let Some(mut value) = n.child_by_field_name("value") else {
                    return;
                };
                if value.kind() == "call_expression"
                    && let Some(args) = value.child_by_field_name("arguments")
                    && let Some(options) = args.named_child(0)
                {
                    value = options;
                }
                if value.kind() == "object" {
                    self.options(value);
                }
            }
            "variable_declarator"
                if self
                    .setup
                    .as_ref()
                    .is_some_and(|r| r.contains(&n.start_byte())) =>
            {
                if let Some(name) = n.child_by_field_name("name")
                    && let Some(value) = n.child_by_field_name("value")
                {
                    if let Some(path) = lazy_import(value, self.text) {
                        self.register(&self.text[name.byte_range()], value, Some(path));
                    } else if value
                        .child_by_field_name("function")
                        .is_some_and(|f| &self.text[f.byte_range()] == "defineEmits")
                    {
                        self.emitter = Some(&self.text[name.byte_range()]);
                    }
                }
            }
            "call_expression"
                if self
                    .setup
                    .as_ref()
                    .is_some_and(|s| s.contains(&n.start_byte()))
                    && n.child_by_field_name("function")
                        .is_some_and(|name| &self.text[name.byte_range()] == "defineExpose") =>
            {
                if let Some(obj) = n
                    .child_by_field_name("arguments")
                    .and_then(|a| a.named_child(0))
                {
                    for entry in obj.named_children(&mut obj.walk()) {
                        if let Some(name) = key(entry) {
                            let value = entry.child_by_field_name("value").unwrap_or(name);
                            self.public
                                .insert(&self.text[name.byte_range()], value.start_byte());
                        }
                    }
                }
            }
            "call_expression"
                if n.child_by_field_name("function")
                    .is_some_and(|name| &self.text[name.byte_range()] == "defineProps") =>
            {
                let owner = if parent.kind() == "arguments" {
                    parent.parent().and_then(|call| call.parent())
                } else {
                    Some(parent)
                };
                if let Some(name) = owner
                    .filter(|v| v.kind() == "variable_declarator")
                    .and_then(|v| v.child_by_field_name("name"))
                    .filter(|name| name.kind() == "identifier")
                {
                    self.props_object = Some(&self.text[name.byte_range()]);
                }
                if let Some(props) = n
                    .child_by_field_name("type_arguments")
                    .or_else(|| n.child_by_field_name("arguments"))
                    .and_then(|args| args.named_child(0))
                {
                    self.declare_props(props);
                }
            }
            "call_expression" => self.call(n),
            "assignment_expression" => {
                if let Some((obj, name)) = n.child_by_field_name("left").and_then(access)
                    && self.instance_receiver(obj)
                    && let Some(value) = n.child_by_field_name("right")
                    && !self
                        .declarations
                        .get(&self.text[name.byte_range()])
                        .is_some_and(|items| {
                            items.iter().any(|at| {
                                matches!(
                                    self.sites[at].usage,
                                    Use::Definition(Scope::Prop | Scope::Instance)
                                )
                            })
                        })
                {
                    if matches!(
                        value.kind(),
                        "call_expression" | "arrow_function" | "function_expression"
                    ) {
                        self.add(name.byte_range(), Use::Definition(Scope::Instance));
                    } else {
                        // A write can update an inherited member. Confirm mixins
                        // before treating this first assignment as the declaration.
                        self.assigned
                            .entry(&self.text[name.byte_range()])
                            .or_insert(name.start_byte());
                    }
                }
            }
            "jsx_attribute" => {
                if let Some(label) = n.named_child(0)
                    && &self.text[label.byte_range()] == "ref"
                    && let Some(value) = n
                        .named_child(1)
                        .filter(|v| v.kind() == "string")
                        .and_then(|v| v.named_child(0))
                    && let Some(tag) = parent.child_by_field_name("name")
                {
                    self.refs.push((value.byte_range(), tag.byte_range()));
                }
            }
            "string" => {
                if let Some(path) = module_source(n) {
                    self.add(path.byte_range(), Use::Path);
                }
            }
            "identifier"
            | "type_identifier"
            | "shorthand_property_identifier"
            | "shorthand_property_identifier_pattern" => {
                let declaration = matches!(
                    parent.kind(),
                    "function_declaration"
                        | "class_declaration"
                        | "interface_declaration"
                        | "type_alias_declaration"
                        | "enum_declaration"
                ) && parent.child_by_field_name("name") == Some(n);
                if matches!(
                    parent.kind(),
                    "import_clause" | "import_specifier" | "namespace_import"
                ) {
                    let local = parent.child_by_field_name("alias").unwrap_or(n);
                    let name = &self.text[local.byte_range()];
                    self.imports.insert(name, local.start_byte());
                    if self.setup.is_some() && local == n {
                        self.components
                            .insert(component_key(name), Link::Import(name));
                    }
                    self.add(n.byte_range(), Use::Import(local.byte_range()));
                    return;
                }
                let usage = if declaration || binding(n) {
                    Use::Definition(scope(if declaration { parent } else { n }, &self.setup))
                } else {
                    Use::Script
                };
                self.add(n.byte_range(), usage);
            }
            "property_identifier" | "string_fragment" => {
                if let Some(usage) = self.property(n) {
                    self.add(n.byte_range(), usage);
                }
            }
            _ => {}
        }
    }

    fn declare_props(&mut self, props: Node<'_>) {
        if props.kind() == "type_identifier" {
            let root = self.script.root_node();
            let ty = root
                .named_children(&mut root.walk())
                .map(|n| n.child_by_field_name("declaration").unwrap_or(n))
                .find(|n| {
                    matches!(n.kind(), "interface_declaration" | "type_alias_declaration")
                        && n.child_by_field_name("name").is_some_and(|name| {
                            self.text[name.byte_range()] == self.text[props.byte_range()]
                        })
                });
            if let Some(body) = ty.and_then(|n| {
                n.child_by_field_name("body")
                    .or_else(|| n.child_by_field_name("value"))
            }) {
                let fields: Vec<_> = body
                    .named_children(&mut body.walk())
                    .filter_map(key)
                    .map(|n| n.byte_range())
                    .collect();
                for range in fields {
                    self.add(range, Use::Definition(Scope::Prop));
                }
            }
            return;
        }
        for field in props.named_children(&mut props.walk()).filter_map(key) {
            self.add(field.byte_range(), Use::Definition(Scope::Prop));
        }
    }

    fn register(&mut self, name: &str, value: Node<'_>, path: Option<Node<'_>>) {
        let target = if let Some(path) = path {
            self.add(path.byte_range(), Use::Path);
            Link::File(&self.text[path.byte_range()])
        } else {
            Link::Import(&self.text[value.byte_range()])
        };
        self.components.insert(component_key(name), target);
    }

    fn options(&mut self, options: Node<'_>) {
        let script = self.script.clone();
        let root = script.root_node();
        let helpers = store::helpers(root, self.text);
        for option in options.named_children(&mut options.walk()) {
            let Some(label) = key(option) else { continue };
            let section = &self.text[label.byte_range()];
            let group = match section {
                "data" | "setup" => returned_object(option),
                "props" | "computed" | "methods" | "components" | "inject" => {
                    option.child_by_field_name("value")
                }
                _ => None,
            };
            let Some(group) = group else { continue };
            if section == "props" {
                self.declare_props(group);
                continue;
            }
            for field in group.named_children(&mut group.walk()) {
                if field.kind() == "spread_element" && matches!(section, "computed" | "methods") {
                    store::mapping(root, field, self.text, &helpers, |alias, target, key| {
                        self.mappings.insert(&self.text[alias.clone()], key);
                        self.store_site(alias, key);
                        self.store_site(target, key);
                    });
                    continue;
                }
                let Some(name) = key(field) else { continue };
                let spelling = &self.text[name.byte_range()];
                let value = field.child_by_field_name("value").unwrap_or(name);
                match section {
                    "components" => {
                        self.register(spelling, value, lazy_import(value, self.text));
                        self.add(name.byte_range(), Use::Tag);
                    }
                    "setup"
                        if matches!(
                            value.kind(),
                            "identifier" | "shorthand_property_identifier"
                        ) =>
                    {
                        self.exposed.insert(spelling, value.start_byte());
                    }
                    _ => self.add(name.byte_range(), Use::Definition(Scope::Instance)),
                }
            }
        }
    }

    pub fn at(&self, offset: usize) -> Option<&Site<'a>> {
        let (_, site) = self.sites.range(..=offset).next_back()?;
        (offset <= site.at + site.name.len()).then_some(site)
    }

    pub fn import_at(&self, offset: usize) -> bool {
        self.sites
            .get(&offset)
            .is_some_and(|s| matches!(s.usage, Use::Import(_)))
    }

    pub fn module_specifier(&self, site: &Site<'a>) -> Option<&'a str> {
        match self.link(site) {
            Link::File(path) => Some(path),
            Link::Import(name) => {
                let at = *self.imports.get(name)?;
                let root = self.script.root_node();
                let statement = root
                    .named_children(&mut root.walk())
                    .find(|n| n.kind() == "import_statement" && n.byte_range().contains(&at))?;
                let source = module_source(statement.child_by_field_name("source")?)?;
                Some(&self.text[source.byte_range()])
            }
            _ => None,
        }
    }

    pub fn script_document(&self, offset: usize) -> Option<ScriptDocument> {
        if self.scripts.is_empty() {
            return None;
        }
        let mut text = project(self.text, &self.scripts, false);
        // Query a template binding as a use in module scope. Sending the HTML
        // itself would lose kebab-case aliases and template-local shadowing.
        let offset = if self.scripts.iter().any(|r| r.contains(&offset)) {
            offset
        } else {
            text.push_str("\n;");
            match self.link(self.at(offset)?) {
                Link::Import(name) => {
                    let start = text.len();
                    text.push_str(name);
                    start
                }
                Link::Member(at, member) if self.import_at(at) => {
                    text.push_str(self.sites.get(&at)?.name);
                    text.push('.');
                    let start = text.len();
                    text.push_str(member);
                    start
                }
                _ => return None,
            }
        };
        Some(ScriptDocument {
            text,
            offset,
            extension: self.extension,
        })
    }

    pub fn prop(&self, name: &str) -> Option<usize> {
        self.props.get(&camel(name)).copied()
    }

    pub fn children<'b>(&'b self, name: &'b str) -> impl Iterator<Item = Link<'a>> + 'b {
        self.refs
            .iter()
            .filter(move |(r, _)| &self.text[r.clone()] == name)
            .filter_map(|(_, tag)| {
                self.components
                    .get(&component_key(&self.text[tag.clone()]))
                    .copied()
            })
    }

    pub fn events<'b>(&'b self, event: &'b str) -> impl Iterator<Item = usize> + 'b {
        let event = camel(event);
        self.sites
            .values()
            .filter_map(move |site| match &site.usage {
                Use::Emit(r) if site.at == r.start && camel(site.name) == event => Some(site.at),
                _ => None,
            })
    }

    pub fn parent_positions(
        &self,
        imports: &std::collections::HashSet<String>,
        event: Option<&str>,
        name: &str,
    ) -> Vec<usize> {
        let matches = |tag: &str| matches!(self.components.get(&component_key(tag)),Some(Link::Import(local)) if imports.contains(*local));
        let Some(event) = event else {
            return if self
                .sites
                .values()
                .any(|s| matches!(s.usage, Use::Tag) && matches(s.name))
            {
                self.public_member(name).into_iter().collect()
            } else {
                vec![]
            };
        };
        let event = camel(event);
        let mut hits = vec![];
        for listener in &self.listeners {
            if camel(&self.text[listener.event.clone()]) != event
                || !matches(&self.text[listener.tag.clone()])
            {
                continue;
            }
            let raw = &self.text[listener.handler.clone()];
            let start = listener.handler.start + (raw.len() - raw.trim_start().len());
            if start == listener.handler.end {
                continue;
            }
            let pos = self
                .sites
                .get(&start)
                .and_then(|site| match self.link(site) {
                    Link::Local(at) if self.callable(at) => Some(at),
                    _ => None,
                });
            hits.push(pos.unwrap_or(start));
        }
        hits
    }

    pub fn is_setup(&self) -> bool {
        self.setup.is_some()
    }

    // <script setup> is private unless explicitly exposed to a parent.
    pub fn public_member(&self, name: &str) -> Option<usize> {
        if let Some(&pos) = self.public.get(name) {
            return self
                .sites
                .get(&pos)
                .map_or(Some(pos), |site| match self.link(site) {
                    Link::Local(at) => Some(at),
                    _ => None,
                });
        }
        let name = self
            .declarations
            .get_key_value(name)
            .map(|(&n, _)| n)
            .or_else(|| self.exposed.get_key_value(name).map(|(&n, _)| n))?;
        match self.lookup(name, 0, &Use::Instance) {
            Link::Local(at) => Some(at),
            _ => None,
        }
    }

    fn aliases_this(&self, at: usize) -> bool {
        let Some(id) = self
            .script
            .root_node()
            .named_descendant_for_byte_range(at, at + 1)
        else {
            return false;
        };
        let Some(parent) = id.parent() else {
            return false;
        };
        if parent.kind() == "variable_declarator" {
            return parent
                .child_by_field_name("value")
                .is_some_and(|value| value.kind() == "this");
        }
        // A parameter only denotes the component if this exact invocation
        // supplies it. Never infer the receiver from names such as vm or self.
        let (mut fun, index) = if parent.kind() == "formal_parameters" {
            let Some(index) = parent
                .named_children(&mut parent.walk())
                .position(|n| n == id)
            else {
                return false;
            };
            let Some(fun) = parent.parent() else {
                return false;
            };
            (fun, index)
        } else if parent.kind() == "arrow_function"
            && parent.child_by_field_name("parameter") == Some(id)
        {
            (parent, 0)
        } else {
            return false;
        };
        while let Some(p) = fun
            .parent()
            .filter(|n| n.kind() == "parenthesized_expression")
        {
            fun = p;
        }
        fun.parent()
            .filter(|p| p.child_by_field_name("function") == Some(fun))
            .and_then(|p| p.child_by_field_name("arguments"))
            .and_then(|args| args.named_child(index))
            .is_some_and(|arg| arg.kind() == "this")
    }

    fn lookup(&self, name: &'a str, at: usize, usage: &Use) -> Link<'a> {
        let local = self
            .declarations
            .get(name)
            .into_iter()
            .flatten()
            .filter_map(|&offset| {
                let rank = match &self.sites[&offset].usage {
                    Use::Definition(Scope::Local(scope))
                        if !matches!(usage, Use::Instance) && scope.contains(&at) =>
                    {
                        scope.len()
                    }
                    Use::Definition(Scope::Template(local))
                        if matches!(usage, Use::Template)
                            && local.element.contains(&at)
                            && !local.value.contains(&at) =>
                    {
                        local.element.len()
                    }
                    Use::Definition(Scope::Module)
                        if matches!(usage, Use::Script)
                            || (self.setup.is_some() && matches!(usage, Use::Template)) =>
                    {
                        usize::MAX
                    }
                    Use::Definition(Scope::Setup) if !matches!(usage, Use::Instance) => {
                        usize::MAX - 1
                    }
                    Use::Definition(Scope::Prop | Scope::Instance)
                        if !matches!(usage, Use::Script) =>
                    {
                        usize::MAX
                    }
                    _ => return None,
                };
                Some((rank, offset))
            })
            .min();
        if let Some((_, pos)) = local {
            return Link::Local(pos);
        }
        if matches!(usage, Use::Instance | Use::Template)
            && let Some(exposed) = self.exposed.get(name).and_then(|pos| self.sites.get(pos))
        {
            return self.lookup(exposed.name, exposed.at, &Use::Script);
        }
        if matches!(usage, Use::Instance)
            || (matches!(usage, Use::Template)
                && (self.setup.is_none() || !self.imports.contains_key(name)))
        {
            self.mappings
                .get(name)
                .copied()
                .map_or(Link::Instance(name, None), Link::Store)
        } else if self.imports.contains_key(name) {
            Link::Import(name)
        } else {
            Link::Missing
        }
    }

    pub fn link(&self, site: &Site<'a>) -> Link<'a> {
        let component = |name| self.components.get(&component_key(name)).copied();
        match &site.usage {
            Use::Definition(_) => Link::Local(site.at),
            Use::Path => Link::File(site.name),
            Use::Import(local) => Link::Import(&self.text[local.clone()]),
            Use::Store => Link::Store(self.store_sites[&site.at]),
            Use::Props => self.prop(site.name).map_or(Link::Missing, Link::Local),
            Use::Emit(r) => Link::Emit(&self.text[r.clone()]),
            Use::Listener(tag) => match component(&self.text[tag.clone()]) {
                Some(Link::Import(name)) => Link::Listener(name, site.name),
                _ => Link::Missing,
            },
            Use::NestedChild(a, b) => {
                Link::NestedChild(&self.text[a.clone()], &self.text[b.clone()], site.name)
            }
            Use::Child(r) => Link::Child(&self.text[r.clone()], site.name),
            Use::Member(at) => {
                let Some(owner) = self.sites.get(at) else {
                    return Link::Missing;
                };
                let binding = if matches!(owner.usage, Use::Member(_)) {
                    self.link(owner)
                } else {
                    self.lookup(owner.name, *at, &owner.usage)
                };
                match binding {
                    Link::Instance(name, None) => Link::Instance(name, Some(site.name)),
                    Link::Local(pos) if self.aliases_this(pos) => {
                        self.lookup(site.name, site.at, &Use::Instance)
                    }
                    Link::Local(pos) => Link::Member(pos, site.name),
                    Link::Import(name) => Link::Member(self.imports[name], site.name),
                    _ => Link::Missing,
                }
            }
            Use::Tag => component(site.name).unwrap_or(Link::Missing),
            Use::Prop(tag) => match component(&self.text[tag.clone()]) {
                Some(Link::Import(name)) => Link::Prop(name, site.name),
                _ => Link::Missing,
            },
            usage => self.lookup(site.name, site.at, usage),
        }
    }

    pub fn references(&self, link: Link<'a>) -> impl Iterator<Item = usize> + '_ {
        self.sites.values().filter_map(move |site| {
            (link != Link::Missing
                && !matches!(site.usage, Use::Definition(_) | Use::Import(_))
                && self.link(site) == link)
                .then_some(site.at)
        })
    }

    pub fn callable(&self, at: usize) -> bool {
        let Some(decl) = self
            .script
            .root_node()
            .named_descendant_for_byte_range(at, at + 1)
            .and_then(|n| n.parent())
        else {
            return false;
        };
        match decl.kind() {
            "function_declaration" | "method_definition" => {
                decl.child_by_field_name("body").is_some()
            }
            "pair" | "variable_declarator" => decl
                .child_by_field_name("value")
                .is_some_and(|v| matches!(v.kind(), "arrow_function" | "function_expression")),
            _ => false,
        }
    }

    pub fn symbols(
        &self,
        cancel: &AtomicBool,
        mut insert: impl FnMut(&str, SymbolKind, Point, Option<Node<'_>>) -> Result<()>,
    ) -> Result<()> {
        let mut row = 0;
        let mut line_start = 0;
        let mut from = 0;
        for site in self.sites.values() {
            check_cancel(cancel)?;
            if matches!(
                site.usage,
                Use::Path | Use::Definition(Scope::Local(_) | Scope::Template(_))
            ) {
                continue;
            }
            for (at, _) in self.text[from..site.at].match_indices('\n') {
                row += 1;
                line_start = from + at + 1;
            }
            from = site.at;
            let node = if site.kind() == SymbolKind::Definition {
                self.script
                    .root_node()
                    .named_descendant_for_byte_range(site.at, site.at + site.name.len())
            } else {
                None
            };
            insert(
                site.name,
                site.kind(),
                Point::new(row, site.at - line_start),
                node,
            )?;
        }
        Ok(())
    }
}
