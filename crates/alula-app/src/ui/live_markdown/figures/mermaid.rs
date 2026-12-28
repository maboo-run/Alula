//! Mermaid has separate palettes for mindmap sections, branch labels and
//! commit symbols. Configure those before measuring the diagram.
use super::charts;
use alula_platform::i18n::tr;
use anyhow::{Result, bail};
use mermaid_rs_renderer::RenderOptions;

#[derive(Clone, Copy, Hash, PartialEq, Eq, Debug)]
pub(super) enum Diagram {
    Standard,
    Mindmap,
    GitGraph,
    Unknown,
}

impl Diagram {
    // The renderer also guesses flowcharts from loose edge syntax. Require a
    // declaration so typos do not become nodes. Keep invalid blocks editable.
    pub(super) fn from_header(text: &str) -> Self {
        if text.len() > super::MAX_DIAGRAM_BYTES {
            return Self::Unknown;
        }
        let mut metadata = false;
        let header = text
            .lines()
            .take(super::MAX_DIAGRAM_LINES)
            .map(str::trim)
            .find(|line| {
                if *line == "---" {
                    metadata = !metadata;
                    return false;
                }
                !metadata && !line.is_empty() && !line.starts_with("%%")
            })
            .unwrap_or_default();
        let name = header
            .split(|c: char| !c.is_ascii_alphanumeric())
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        match name.as_str() {
            "mindmap" => Self::Mindmap,
            "gitgraph" => Self::GitGraph,
            "graph" | "flowchart" | "sequencediagram" | "classdiagram" | "statediagram"
            | "erdiagram" | "pie" | "journey" | "timeline" | "gantt" | "requirementdiagram"
            | "sankey" | "quadrantchart" | "zenuml" | "block" | "packet" | "kanban"
            | "architecture" | "radar" | "treemap" | "xychart" => Self::Standard,
            name if name.starts_with("c4") => Self::Standard,
            _ => Self::Unknown,
        }
    }

    pub(super) fn configure(self, options: &mut RenderOptions, dark: bool) -> Result<()> {
        let theme = &mut options.theme;
        let accents = charts::palette(dark);
        let contrast = if dark { "#0f172a" } else { "#ffffff" };
        match self {
            Self::Standard => return Ok(()),
            Self::Unknown => bail!(tr("请检查 Mermaid 图表类型")),
            Self::Mindmap => {
                let map = &mut options.layout.mindmap;
                map.root_fill = Some(accents[0].into());
                map.root_text = Some(contrast.into());
                map.section_colors = if dark {
                    ["#374253", "#374b46", "#474258", "#504038"]
                } else {
                    ["#e0ebfb", "#ddf1ea", "#ebe6f8", "#fbecd9"]
                }
                .map(str::to_owned)
                .into();
                map.section_label_colors = vec![theme.primary_text_color.clone()];
                map.section_line_colors = vec![theme.primary_border_color.clone()];
                map.edge_color = Some(theme.line_color.clone());
                map.edge_depth_base_width = 2.;
                map.edge_depth_step = 0.;
                map.divider_line_width = 1.5;
                map.padding = 7.;
                map.node_spacing = 28.;
                map.rank_spacing = 36.;
            }
            Self::GitGraph => {
                theme.git_colors = accents.map(str::to_owned);
                theme.git_branch_label_colors.fill(contrast.into());
                theme.git_inv_colors = theme.git_colors.clone();
                theme.git_commit_label_color = theme.primary_text_color.clone();
                theme.git_commit_label_background = theme.primary_color.clone();
                theme.git_tag_label_color = theme.primary_text_color.clone();
                theme.git_tag_label_background = theme.secondary_color.clone();
                theme.git_tag_label_border = theme.primary_border_color.clone();
                let git = &mut options.layout.gitgraph;
                git.cherry_pick_accent_color = contrast.into();
                git.arrow_stroke_width = 2.5;
                git.commit_label_font_size = 12.;
                git.tag_label_font_size = 12.;
                git.commit_label_bg_opacity = 0.95;
            }
        }
        theme.font_size = 14.;
        Ok(())
    }
}
