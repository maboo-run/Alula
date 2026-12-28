//! Import the local, declarative subset of flowchart.js and Vega-Lite.
//! Never resolve a URL, evaluate a transform, or read files from a spec.
use alula_platform::i18n::tr;
use alula_platform::tf;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::fmt::Write;

pub(super) fn flowchart(input: &str) -> Result<String> {
    if input.starts_with("flowchart ") || input.starts_with("graph ") {
        return Ok(input.into());
    }
    let mut out = String::from("flowchart TD\n");
    let id = |name: &str| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    for line in input.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if let Some((name, definition)) = line.split_once("=>") {
            let name = name.trim();
            ensure!(id(name), tr("节点名称无效"));
            let (kind, label) = definition.split_once(':').context(tr("节点缺少名称"))?;
            let label = label
                .split(['|', ':'])
                .next()
                .unwrap_or_default()
                .trim()
                .replace('"', "＂");
            let (left, right) = match kind.trim() {
                "start" | "end" => ("([", "])"),
                "condition" => ("{", "}"),
                "inputoutput" | "input" | "output" => ("[/", "/]"),
                "operation" => ("[", "]"),
                "subroutine" => ("[[", "]]"),
                _ => bail!(tf!(
                    "暂不支持节点类型 {kind}",
                    "Unsupported node type {kind}"
                )),
            };
            writeln!(out, "node_{name}{left}\"{label}\"{right}")?;
        } else {
            let mut nodes = line.split("->").map(str::trim).peekable();
            while let Some(node) = nodes.next() {
                let (name, branch) = node.split_once('(').unwrap_or((node, ""));
                ensure!(id(name), tr("连线语法无效"));
                write!(out, "node_{name}")?;
                if nodes.peek().is_some() {
                    out.push_str(match branch.trim_end_matches(')').split(',').next() {
                        Some("yes") => " -->|yes| ",
                        Some("no") => " -->|no| ",
                        _ => " --> ",
                    });
                }
            }
            out.push('\n');
        }
    }
    Ok(out)
}

pub(super) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

struct Series<'a> {
    mark: &'a str,
    color: &'a str,
    opacity: f64,
    x: &'a Value,
    labels: Vec<&'a Value>,
    ys: Vec<f64>,
}

fn series<'a>(
    spec: &'a Value,
    layer: &'a Value,
    rows: &'a [Value],
    accent: &'a str,
) -> Result<Series<'a>> {
    let channel = |key: &str| layer["encoding"].get(key).unwrap_or(&spec["encoding"][key]);
    let x = channel("x");
    let y = channel("y");
    for entry in [spec, layer] {
        ensure!(
            entry.get("transform").is_none()
                && entry.get("params").is_none()
                && entry.get("resolve").is_none(),
            tr("暂不支持变换、参数或独立比例尺")
        );
        if let Some(channels) = entry.get("encoding") {
            ensure!(
                channels
                    .as_object()
                    .context(tr("encoding 无效"))?
                    .iter()
                    .all(
                        |(k, v)| matches!(k.as_str(), "x" | "y" | "tooltip" | "color")
                            && ["bin", "scale", "stack", "timeUnit", "condition"]
                                .iter()
                                .all(|key| v.get(key).is_none())
                    ),
                tr("暂不支持此编码或比例尺")
            );
        }
    }
    ensure!(
        x.get("aggregate").is_none() && y.get("sort").is_none(),
        tr("仅支持 y 聚合与 x 排序")
    );
    let field = x["field"].as_str().context(tr("缺少 x.field"))?;
    let op = y
        .get("aggregate")
        .map(|v| v.as_str().context(tr("聚合方式无效")))
        .transpose()?;
    ensure!(
        matches!(
            op,
            None | Some("sum" | "count" | "min" | "max" | "mean" | "average")
        ),
        tr("暂不支持此聚合方式")
    );
    let mut groups = std::collections::HashMap::<String, usize>::new();
    let mut labels = Vec::new();
    let mut ys: Vec<f64> = Vec::new();
    let mut counts = Vec::new();
    for row in rows {
        let label = row.get(field).context(tr("缺少 x 字段值"))?;
        ensure!(
            label.is_string() || label.is_number() || label.is_boolean(),
            tr("x 必须是文字、数字或布尔值")
        );
        let n = if op == Some("count") {
            1.
        } else {
            row[y["field"].as_str().context(tr("缺少 y.field"))?]
                .as_f64()
                .context(tr("y 字段必须为数字"))?
        };
        let index = if op.is_some() {
            *groups.entry(label.to_string()).or_insert(labels.len())
        } else {
            labels.len()
        };
        if index == ys.len() {
            labels.push(label);
            ys.push(n);
            counts.push(1);
        } else {
            let prev = ys[index];
            ys[index] = match op {
                Some("min") => prev.min(n),
                Some("max") => prev.max(n),
                _ => prev + n,
            };
            counts[index] += 1;
        }
    }
    if matches!(op, Some("mean" | "average")) {
        for (n, count) in ys.iter_mut().zip(counts) {
            *n /= f64::from(count);
        }
    }
    ensure!(ys.iter().all(|n| n.is_finite()), tr("聚合结果超出范围"));
    let mark = &layer["mark"];
    let color = if channel("color").is_null() {
        mark.get("color")
    } else {
        Some(&channel("color")["value"])
    }
    .map(|v| v.as_str().context(tr("仅支持固定颜色")))
    .transpose()?
    .unwrap_or(accent);
    ensure!(
        color.len() <= 32
            && color.chars().all(|c| c == '#' || c.is_ascii_alphanumeric())
            && color.parse::<svgtypes::Color>().is_ok(),
        tr("颜色无效")
    );
    let opacity = mark
        .get("opacity")
        .map(|v| v.as_f64().context(tr("透明度无效")))
        .transpose()?
        .unwrap_or(1.);
    ensure!((0.0..=1.).contains(&opacity), tr("透明度超出范围"));
    let mark = mark
        .as_str()
        .or_else(|| mark["type"].as_str())
        .context(tr("缺少 mark"))?;
    Ok(Series {
        mark,
        color,
        opacity,
        x,
        labels,
        ys,
    })
}

pub(super) fn palette(dark: bool) -> [&'static str; 8] {
    if dark {
        [
            "#90bbff", "#ffba89", "#79dcb7", "#eb9eca", "#d9cb8f", "#bdabff", "#76d1ec", "#bbc7d9",
        ]
    } else {
        [
            "#426abe", "#bc5b19", "#12835f", "#b94086", "#917012", "#7651bf", "#14748d", "#536780",
        ]
    }
}

pub(super) fn vega(input: &str, dark: bool) -> Result<String> {
    let spec: Value = serde_json::from_str(input)?;
    let values = spec["data"]["values"]
        .as_array()
        .context(tr("仅支持 data.values 内嵌数据"))?;
    ensure!(
        spec["data"].get("url").is_none() && !values.is_empty() && values.len() <= 150,
        tr("仅支持 1 到 150 条内嵌数据")
    );
    let colors = &palette(dark)[..6];
    let layers = if let Some(layer) = spec.get("layer") {
        let layers = layer.as_array().context(tr("图层无效"))?;
        ensure!(
            (1..=colors.len()).contains(&layers.len())
                && spec.get("mark").is_none()
                && layers
                    .iter()
                    .all(|l| l.get("data").is_none() && l.get("layer").is_none()),
            tr("仅支持共用内嵌数据的 1 到 6 个图层")
        );
        layers.as_slice()
    } else {
        std::slice::from_ref(&spec)
    };
    let layers = layers
        .iter()
        .zip(colors)
        .map(|(layer, color)| series(&spec, layer, values, color))
        .collect::<Result<Vec<_>>>()?;
    let first = &layers[0];
    ensure!(
        layers
            .iter()
            .all(|s| s.x == first.x && s.labels == first.labels),
        tr("图层必须共享横轴及分组")
    );
    let mut indices: Vec<usize> = (0..first.labels.len()).collect();
    if !first.x["sort"].is_null() {
        match first.x["sort"].as_str() {
            Some(order @ ("ascending" | "descending")) => indices.sort_by(|&a, &b| {
                let (a, b) = (first.labels[a], first.labels[b]);
                let cmp = match (a.as_f64(), b.as_f64()) {
                    (Some(a), Some(b)) => a.total_cmp(&b),
                    _ => a.as_str().cmp(&b.as_str()),
                };
                if order == "ascending" {
                    cmp
                } else {
                    cmp.reverse()
                }
            }),
            Some(order @ ("y" | "-y")) => indices.sort_by(|&a, &b| {
                let cmp = first.ys[a].total_cmp(&first.ys[b]);
                if order == "y" { cmp } else { cmp.reverse() }
            }),
            _ => bail!(tr("暂不支持此排序方式")),
        }
    }
    let (low, high) = layers
        .iter()
        .flat_map(|s| &s.ys)
        .fold((0_f64, 0_f64), |(lo, hi), &n| (lo.min(n), hi.max(n)));
    let range = if high > low { high - low } else { 1. };
    ensure!(range.is_finite(), tr("数值范围过大"));
    let color = if dark { "#e0e6ee" } else { "#354357" };
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="680" height="336" font-size="13" font-family="sans-serif" fill="{color}">"#
    );
    if let Some(title) = spec["title"].as_str() {
        write!(
            svg,
            r#"<text x="72" y="20" font-size="16">{}</text>"#,
            escape(title)
        )?;
    }
    for i in 0..=4 {
        let top = 280 - 60 * i;
        let label = low + range * (i as f64 / 4.);
        let label = if label.abs() >= 1e6 || (label != 0. && label.abs() < 0.01) {
            format!("{label:.1e}")
        } else {
            format!("{label:.2}")
        };
        write!(
            svg,
            r#"<path d="M72 {top}H656" stroke="{color}" opacity=".18"/><text x="65" y="{}" text-anchor="end">{label}</text>"#,
            top + 4
        )?;
    }
    let step = 584. / indices.len() as f64;
    let left = |i: usize| 72. + step * (i as f64 + 0.5);
    for (i, &row) in indices
        .iter()
        .enumerate()
        .step_by(indices.len().div_ceil(12))
    {
        let label = first.labels[row];
        let label = label
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| label.to_string());
        write!(
            svg,
            r#"<text x="{}" y="307" text-anchor="middle">{}</text>"#,
            left(i),
            escape(&label)
        )?;
    }
    let zero = 280. + 240. * (low / range);
    for layer in &layers {
        let accent = layer.color;
        write!(svg, r#"<g opacity="{}">"#, layer.opacity)?;
        let mut points = String::new();
        for (i, &row) in indices.iter().enumerate() {
            let left = left(i);
            let top = 280. - 240. * ((layer.ys[row] - low) / range);
            match layer.mark {
                "bar" => write!(
                    svg,
                    r#"<rect x="{}" y="{}" width="{}" height="{}" rx="2" fill="{accent}"/>"#,
                    left - step * 0.34,
                    top.min(zero),
                    step * 0.68,
                    (top - zero).abs()
                )?,
                "square" => write!(
                    svg,
                    r#"<rect x="{}" y="{}" width="8" height="8" fill="{accent}"/>"#,
                    left - 4.,
                    top - 4.
                )?,
                "line" | "point" | "circle" => write!(
                    svg,
                    r#"<circle cx="{left}" cy="{top}" r="4" fill="{accent}"/>"#
                )?,
                "area" => {}
                _ => bail!(tr("暂不支持此图形")),
            }
            if matches!(layer.mark, "line" | "area") {
                write!(points, "{left},{top} ")?;
            }
        }
        if layer.mark == "line" {
            write!(
                svg,
                r#"<polyline fill="none" points="{points}" stroke="{accent}" stroke-width="2"/>"#
            )?;
        } else if layer.mark == "area" {
            write!(
                svg,
                r#"<polygon points="{},{} {points}{},{}" fill="{accent}" fill-opacity="0.45" stroke="{accent}"/>"#,
                left(0),
                zero,
                left(indices.len() - 1),
                zero
            )?;
        }
        svg.push_str("</g>");
    }
    svg.push_str("</svg>");
    Ok(svg)
}

#[cfg(test)]
mod tests {
    use super::vega;

    #[test]
    fn markdown_diagrams_vega_groups_scale_and_order() {
        let spec = r##"{
          "data":{"values":[{"x":"A","y":1},{"x":"A","y":3},{"x":"B","y":2}]},
          "encoding":{"x":{"field":"x","sort":"descending"},"y":{"field":"y","aggregate":"sum"}},
          "layer":[{"mark":{"type":"bar","color":"#089ABC"}},{"mark":"line"}]
        }"##;
        let svg = vega(spec, false).unwrap();
        assert_eq!(svg.matches("<rect ").count(), 2);
        assert_eq!(svg.matches("<polyline ").count(), 1);
        assert!(svg.contains("#089ABC"));
        assert!(svg.contains(">4.00<"));
        assert!(svg.find(">B<").unwrap() < svg.find(">A<").unwrap());
        for (op, max) in [("mean", 2), ("max", 3), ("min", 2), ("count", 2)] {
            let svg = vega(&spec.replace("sum", op), true).unwrap();
            assert!(svg.contains(&format!(">{max}.00<")), "{op}");
        }
        for bad in [
            spec.replace("sum", "median"),
            spec.replace("#089ABC", "url(bad)"),
            spec.replace("\"layer\"", "\"transform\":[] ,\"layer\""),
            spec.replace("1}", "1e308}").replace("3}", "1e308}"),
        ] {
            assert!(vega(&bad, false).is_err());
        }
    }
}
