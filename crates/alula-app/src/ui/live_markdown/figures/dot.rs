//! Small DOT reader for flat graphs. No includes, HTML labels or external assets.
use super::{Direction, EdgeStyle, Graph, Import, NodeShape, edge};
use alula_platform::i18n::tr;
use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use std::{iter::Peekable, sync::LazyLock, vec::IntoIter};

struct Tokens<'a>(Peekable<IntoIter<&'a str>>);
type Attributes<'a> = Vec<(&'a str, &'a str)>;

impl<'a> Tokens<'a> {
    fn new(mut input: &'a str) -> Result<Self> {
        static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(concat!(
                r#"(?s)\A(?://[^\n]*|/\*.*?\*/|#[^\n]*"#,
                r#"|->|--|[{}\[\],;=]|"(?:[^"\\]|\\["n\\])*""#,
                r#"|[\p{L}_]\w*|-?(?:[0-9]+\.?[0-9]*|\.[0-9]+))"#,
            ))
            .unwrap()
        });
        let mut tokens = Vec::new();
        input = input.trim_start();
        while !input.is_empty() {
            let token = TOKEN
                .find(input)
                .context(tr("暂不支持此 DOT 语句"))?
                .as_str();
            input = input[token.len()..].trim_start();
            if !token.starts_with(['#', '/']) {
                ensure!(
                    token.len() <= 512 && tokens.len() < 4096,
                    tr("DOT 图表过大")
                );
                tokens.push(token);
            }
        }
        Ok(Self(tokens.into_iter().peekable()))
    }

    fn eat(&mut self, word: &str) -> bool {
        self.0.next_if(|s| s.eq_ignore_ascii_case(word)).is_some()
    }

    fn value(&mut self) -> Result<&'a str> {
        let token = self.0.next().context(tr("缺少 DOT 节点或属性值"))?;
        ensure!(
            !matches!(token, "->" | "--" | "{" | "}" | "[" | "]" | "," | ";" | "="),
            tr("DOT 节点或属性值无效")
        );
        Ok(token
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(token))
    }

    fn attrs(&mut self) -> Result<Attributes<'a>> {
        let mut attrs = Vec::new();
        while self.eat("[") {
            while !self.eat("]") {
                let key = self.value()?;
                ensure!(self.eat("="), tr("DOT 属性缺少等号"));
                attrs.push((key, self.value()?));
                if !self.eat(",") {
                    self.eat(";");
                }
                ensure!(attrs.len() <= 16, tr("DOT 属性数量过多"));
            }
        }
        Ok(attrs)
    }
}

fn label(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        out.push(if c == '\\' {
            match chars.next() {
                Some('n') => '\n',
                Some(c) => c,
                None => '\\',
            }
        } else {
            c
        });
    }
    out
}

fn shape(value: &str) -> Result<NodeShape> {
    Ok(match value {
        "box" | "rect" | "rectangle" | "square" => NodeShape::Rectangle,
        "ellipse" | "oval" => NodeShape::Stadium,
        "circle" => NodeShape::Circle,
        "doublecircle" => NodeShape::DoubleCircle,
        "diamond" => NodeShape::Diamond,
        "hexagon" => NodeShape::Hexagon,
        "cylinder" => NodeShape::Cylinder,
        "plaintext" | "plain" | "none" => NodeShape::Text,
        "parallelogram" => NodeShape::Parallelogram,
        _ => bail!(tr("暂不支持此 DOT 节点形状")),
    })
}

fn set_direction(graph: &mut Graph, key: &str, value: &str) -> Result<()> {
    ensure!(key == "rankdir", tr("暂不支持此 DOT 图属性"));
    graph.direction = Direction::from_token(value).context(tr("DOT rankdir 无效"))?;
    Ok(())
}

pub fn parse(text: &str) -> Result<Graph> {
    let mut tokens = Tokens::new(text)?;
    let strict = tokens.eat("strict");
    let directed = tokens.eat("digraph");
    ensure!(directed || tokens.eat("graph"), tr("缺少 graph 或 digraph"));
    if !tokens.eat("{") {
        tokens.value()?;
        ensure!(tokens.eat("{"), tr("缺少 DOT 左花括号"));
    }
    let mut import = Import::default();
    let mut default_shape = NodeShape::Stadium;
    let mut default_style = EdgeStyle::Solid;
    while !tokens.eat("}") {
        if tokens.eat(";") {
            continue;
        }
        if tokens.eat("graph") {
            for (key, value) in tokens.attrs()? {
                set_direction(&mut import.graph, key, value)?;
            }
            continue;
        }
        if tokens.eat("node") {
            for (key, value) in tokens.attrs()? {
                ensure!(key == "shape", tr("暂不支持此 DOT 节点默认属性"));
                default_shape = shape(value)?;
            }
            continue;
        }
        if tokens.eat("edge") {
            for (key, value) in tokens.attrs()? {
                ensure!(key == "style", tr("暂不支持此 DOT 连线默认属性"));
                default_style = style(value)?;
            }
            continue;
        }
        let name = tokens.value()?;
        if tokens.eat("=") {
            set_direction(&mut import.graph, name, tokens.value()?)?;
            continue;
        }
        let mut from = import.node(&label(name), default_shape)?;
        let start = import.graph.edges.len();
        while tokens.eat(if directed { "->" } else { "--" }) {
            let to = import.node(&label(tokens.value()?), default_shape)?;
            if strict {
                ensure!(
                    !import
                        .graph
                        .edges
                        .iter()
                        .any(|e| (e.from == from && e.to == to)
                            || (!directed && e.from == to && e.to == from)),
                    tr("暂不支持 strict 图中的重复连线")
                );
            }
            let mut link = edge(from, to.clone(), directed);
            link.style = default_style;
            import.push(link)?;
            from = to;
        }
        let is_node = start == import.graph.edges.len();
        for (key, value) in tokens.attrs()? {
            if is_node {
                match key {
                    "label" => import.graph.ensure_node(&from, Some(label(value)), None),
                    "shape" => import.graph.ensure_node(&from, None, Some(shape(value)?)),
                    _ => bail!(tr("暂不支持此 DOT 节点属性")),
                }
            } else {
                for link in &mut import.graph.edges[start..] {
                    match key {
                        "label" => link.label = Some(label(value)),
                        "style" => link.style = style(value)?,
                        "dir" if matches!(value, "both" | "forward" | "back" | "none") => {
                            link.arrow_start = matches!(value, "both" | "back");
                            link.arrow_end = matches!(value, "both" | "forward");
                            link.directed = link.arrow_start || link.arrow_end;
                        }
                        _ => bail!(tr("暂不支持此 DOT 连线属性")),
                    }
                }
            }
        }
    }
    ensure!(
        tokens.0.next().is_none() && !import.graph.nodes.is_empty(),
        tr("DOT 内容为空或包含额外语句")
    );
    Ok(import.graph)
}

fn style(value: &str) -> Result<EdgeStyle> {
    Ok(match value {
        "solid" => EdgeStyle::Solid,
        "dashed" | "dotted" => EdgeStyle::Dotted,
        "bold" => EdgeStyle::Thick,
        _ => bail!(tr("暂不支持此 DOT 连线样式")),
    })
}
