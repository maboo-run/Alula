//! Small, bounded descriptions of Go types. Resolve imports in the declaration
//! file, but resolve a substituted type argument where it was supplied.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub(super) enum Shape {
    Named(String, Vec<Shape>),
    Elements(Box<Shape>),
    Unknown,
}

impl Shape {
    pub fn read(node: Node<'_>, text: &str) -> Self {
        Self::parse(node, text, 0)
    }
    fn parse(node: Node<'_>, text: &str, depth: u8) -> Self {
        if depth >= 16 {
            return Self::Unknown;
        }
        let nested = |n| Self::parse(n, text, depth + 1);
        match node.kind() {
            "type_identifier" | "qualified_type" => {
                Self::Named(value(node, text).to_owned(), vec![])
            }
            "pointer_type" | "parenthesized_type" | "type_elem"
                if node.named_child_count() == 1 =>
            {
                node.named_child(0).map(nested).unwrap_or(Self::Unknown)
            }
            "generic_type" => {
                let Some(args) = node.child_by_field_name("type_arguments") else {
                    return Self::Unknown;
                };
                Self::Named(
                    field(node, "type", text).into(),
                    args.named_children(&mut args.walk())
                        .filter(|n| n.kind() == "type_elem")
                        .map(nested)
                        .collect(),
                )
            }
            "map_type" | "array_type" | "slice_type" | "implicit_length_array_type" => {
                let ty = node.child_by_field_name(if node.kind() == "map_type" {
                    "value"
                } else {
                    "element"
                });
                Self::Elements(Box::new(ty.map(nested).unwrap_or(Self::Unknown)))
            }
            _ => Self::Unknown,
        }
    }
}

pub(super) fn parameters(node: Node<'_>, text: &str) -> Vec<String> {
    let mut params = Vec::new();
    if let Some(list) = node.child_by_field_name("type_parameters") {
        for decl in list.named_children(&mut list.walk()) {
            for n in decl.children_by_field_name("name", &mut decl.walk()) {
                params.push(value(n, text).to_owned());
            }
        }
    } else if let Some(receiver) = node.child_by_field_name("receiver") {
        // Receiver parameter names can differ from the type declaration.
        visit(receiver, |n| {
            if n.kind() == "type_arguments" {
                params.extend(
                    n.named_children(&mut n.walk())
                        .filter(|n| n.kind() == "type_elem")
                        .map(|n| value(n, text).to_owned()),
                );
            }
        });
    }
    params
}

#[derive(Clone)]
pub(super) struct Receiver {
    pub pkg: Package,
    pub name: String,
    pub arguments: Vec<Rc<Receiver>>,
    pub element: Option<Rc<Receiver>>,
}
impl Receiver {
    pub fn namespace(pkg: Package) -> Self {
        Self {
            pkg,
            name: String::new(),
            arguments: vec![],
            element: None,
        }
    }
}

impl Packages {
    pub(super) fn instantiate(
        &mut self,
        search: &mut Search<'_>,
        source: &SourceId,
        shape: &Shape,
        parameters: &[String],
        context: &Receiver,
    ) -> Result<Receiver> {
        check_cancel(search.q.cancel)?;
        let mut result = Receiver::namespace(Package::of(source));
        match shape {
            Shape::Unknown => anyhow::bail!(tr("当前表达式的类型尚无法确定")),
            Shape::Elements(inner) => {
                result.element = Some(Rc::new(
                    self.instantiate(search, source, inner, parameters, context)?,
                ));
            }
            Shape::Named(name, args) => {
                if let Some(i) = parameters.iter().position(|p| p == name) {
                    return context
                        .arguments
                        .get(i)
                        .map(|t| t.as_ref().clone())
                        .with_context(|| {
                            tf!("缺少类型参数 {name}", "Missing type parameter {name}")
                        });
                }
                if let Some((alias, ty)) = name.split_once('.') {
                    let import = self.files[source]
                        .imports
                        .get(alias)
                        .cloned()
                        .with_context(|| {
                            tf!("无法定位 {name} 的导入", "Can’t locate import for {name}")
                        })?;
                    result.pkg = self.imported(search, source, &import)?;
                    result.name = ty.to_owned();
                } else {
                    result.name = name.clone();
                }
                for arg in args {
                    result.arguments.push(Rc::new(
                        self.instantiate(search, source, arg, parameters, context)?,
                    ));
                }
            }
        }
        Ok(result)
    }
}
