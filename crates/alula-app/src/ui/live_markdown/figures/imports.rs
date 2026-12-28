//! Translate a bounded, declarative subset directly into the existing layout
//! engine's graph. Labels never round-trip through another diagram language.
use alula_platform::i18n::tr;
use anyhow::{Context, Result, ensure};
use mermaid_rs_renderer::{
    DiagramKind, Direction, Edge, EdgeArrowhead, EdgeDecoration, EdgeStyle, Graph, NodeShape,
    SequenceActivation, SequenceActivationKind,
};
use regex::Regex;
use std::{collections::HashMap, sync::LazyLock};

#[path = "dot.rs"]
mod dot;
pub(super) use dot::parse as dot_graph;

#[derive(Default)]
struct Import {
    graph: Graph,
    ids: HashMap<String, String>,
}

impl Import {
    fn node(&mut self, name: &str, shape: NodeShape) -> Result<String> {
        if let Some(id) = self.ids.get(name) {
            return Ok(id.clone());
        }
        ensure!(self.ids.len() < 96, tr("图表最多支持 96 个节点"));
        ensure!(
            name.len() <= 512 && !name.is_empty(),
            tr("节点名为空或过长")
        );
        let id = format!("n{}", self.ids.len());
        self.graph.ensure_node(&id, Some(name.into()), Some(shape));
        self.ids.insert(name.into(), id.clone());
        Ok(id)
    }

    fn push(&mut self, edge: Edge) -> Result<()> {
        ensure!(self.graph.edges.len() < 128, tr("图表最多支持 128 条边"));
        self.graph.edges.push(edge);
        Ok(())
    }
}

fn edge(from: String, to: String, directed: bool) -> Edge {
    Edge {
        from,
        to,
        label: None,
        start_label: None,
        end_label: None,
        directed,
        arrow_start: false,
        arrow_end: directed,
        arrow_start_kind: None,
        arrow_end_kind: None,
        start_decoration: None,
        end_decoration: None,
        style: EdgeStyle::Solid,
    }
}

// A plain A --> B is a dashed message unless another statement identifies
// this as a class diagram. Decide once, before assigning arrow semantics.
pub(super) fn plantuml(text: &str) -> Result<Graph> {
    static DECL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r#"^(actor|participant|database|boundary|control|entity|collections|queue|"#,
            r#"class|interface|enum|abstract class)\s+("[^"]+"|[\w.]+)"#,
            r#"(?:\s+as\s+("[^"]+"|[\w.]+))?$"#,
        ))
        .unwrap()
    });
    static LINK: LazyLock<Regex> = LazyLock::new(|| {
        // Either end may have a quoted multiplicity. Keep the message text
        // separate from the arrow so '<' in a label never flips its direction.
        Regex::new(concat!(
            r#"^("[^"]+"|\w+(?:\.\w+)*)(?:\s+"([^"]+)")?\s*"#,
            r#"(<\|--|--\|>|<\|\.\.|\.\.\|>|\.\.>|<\.\.|\.\.|[o*]--|--[o*]|-->>?|->>?|<<--?|<--?|--)"#,
            r#"(?:\s*"([^"]+)"\s+)?\s*("[^"]+"|[\w.]+)\s*(?::\s*(.*))?$"#,
        )).unwrap()
    });
    let mut lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('\''))
        .collect::<Vec<_>>();
    if lines
        .first()
        .is_some_and(|s| *s == "@startuml" || s.starts_with("@startuml "))
    {
        ensure!(lines.pop() == Some("@enduml"), tr("缺少 @enduml"));
        lines.remove(0);
    }
    let mut import = Import::default();
    let mut classes = false;
    let mut sequence = false;
    let mut links = Vec::new();
    for line in lines {
        ensure!(line.len() <= 1024, tr("PlantUML 单行过长"));
        if let Some(c) = DECL.captures(line) {
            let class = matches!(&c[1], "class" | "interface" | "enum" | "abstract class");
            classes |= class;
            sequence |= !class;
            let mut label = c[2].trim_matches('"');
            let mut name = c.get(3).map_or(label, |s| s.as_str().trim_matches('"'));
            if c.get(3).is_some_and(|s| s.as_str().starts_with('"')) {
                std::mem::swap(&mut label, &mut name);
            }
            let id = import.node(name, NodeShape::Rectangle)?;
            let label = match &c[1] {
                "interface" | "enum" | "abstract class" => format!("<<{}>>\n{label}", &c[1]),
                _ => label.into(),
            };
            import.graph.ensure_node(&id, Some(label), None);
        } else if line == "autonumber" {
            sequence = true;
            ensure!(links.is_empty(), tr("请将 autonumber 放在消息之前"));
            import.graph.sequence_autonumber = Some(1);
        } else if let Some((op @ ("activate" | "deactivate"), id)) = line.split_once(' ') {
            sequence = true;
            let participant = import
                .ids
                .get(id.trim())
                .context(tr("请先声明参与者"))?
                .clone();
            import.graph.sequence_activations.push(SequenceActivation {
                participant,
                index: links.len(),
                kind: if op == "activate" {
                    SequenceActivationKind::Activate
                } else {
                    SequenceActivationKind::Deactivate
                },
            });
        } else {
            let c = LINK
                .captures(line)
                .context(tr("暂不支持此 PlantUML 语句"))?;
            let arrow = &c[3];
            classes |= arrow == "--"
                || arrow.contains(['.', '|', 'o', '*'])
                || c.get(2).is_some()
                || c.get(4).is_some();
            sequence |= arrow.contains(">>") || arrow.contains("<<");
            let left = import.node(c[1].trim_matches('"'), NodeShape::Rectangle)?;
            let right = import.node(c[5].trim_matches('"'), NodeShape::Rectangle)?;
            links.push((left, right, c));
        }
    }
    ensure!(!(classes && sequence), tr("不能混用时序图与类图语法"));
    ensure!(!import.graph.nodes.is_empty(), tr("缺少节点"));
    if classes {
        import.graph.kind = DiagramKind::Class;
    } else {
        import.graph.kind = DiagramKind::Sequence;
        import.graph.direction = Direction::LeftRight;
        let mut participants = vec![String::new(); import.ids.len()];
        for (id, index) in &import.graph.node_order {
            participants[*index] = id.clone();
        }
        import.graph.sequence_participants = participants;
        for node in import.graph.nodes.values_mut() {
            node.shape = NodeShape::ActorBox;
        }
    }
    for (mut left, mut right, c) in links {
        let arrow = &c[3];
        let reverse = arrow.starts_with('<');
        let forward = arrow.ends_with('>');
        if reverse && !classes {
            std::mem::swap(&mut left, &mut right);
        }
        let mut link = edge(left, right, reverse || forward);
        link.label = c.get(6).map(|s| s.as_str().replace("\\n", "\n"));
        if classes {
            let decoration = |end| match end {
                Some('o') => Some(EdgeDecoration::Diamond),
                Some('*') => Some(EdgeDecoration::DiamondFilled),
                _ => None,
            };
            let kind = if arrow.contains('|') {
                EdgeArrowhead::OpenTriangle
            } else {
                EdgeArrowhead::ClassDependency
            };
            link.start_decoration = decoration(arrow.chars().next());
            link.end_decoration = decoration(arrow.chars().last());
            link.start_label = c.get(2).map(|s| s.as_str().into());
            link.end_label = c.get(4).map(|s| s.as_str().into());
            link.arrow_start = reverse;
            link.arrow_end = forward;
            link.arrow_start_kind = reverse.then_some(kind);
            link.arrow_end_kind = forward.then_some(kind);
        }
        if (classes && arrow.contains("..")) || (!classes && arrow.contains("--")) {
            link.style = EdgeStyle::Dotted;
        }
        import.push(link)?;
    }
    Ok(import.graph)
}
