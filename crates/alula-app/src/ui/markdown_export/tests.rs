use super::{Format, MAX_BYTES, save};
use std::fs;

#[test]
fn markdown_export_offline_html_escapes_content_and_leaves_paths_alone() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("报告.html");
    let source = "\u{feff}# 中文标题\n\n# 中文标题\n\n[链接](#中文标题)\n\n<script>alert('x')</script>\n\n[点我](javascript:alert)\n\n![说明](https://example.invalid/missing.png)\n\n- [x] 已完成\n\n|甲|乙|\n|---|---|\n|1|2|";
    let saved = save(
        source,
        "</title><script>bad()</script>",
        target.clone(),
        Format::Html,
    )
    .unwrap();
    let html = fs::read_to_string(&saved).unwrap();
    assert_eq!(saved, target);
    assert!(html.contains("id=\"中文标题\"") && html.contains("id=\"中文标题-1\""));
    assert!(html.contains("<table>") && html.contains("checkbox"));
    assert!(html.contains("default-src 'none'") && html.contains("说明"));
    assert!(!html.contains("<script>") && !html.contains("href=\"javascript:"));
    assert!(save(source, "示例", target.clone(), Format::Html).is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), html);
    assert!(save(source, "示例", dir.path().join("源文件.md"), Format::Html).is_err());
    assert!(
        save(
            &"x".repeat(MAX_BYTES + 1),
            "示例",
            dir.path().join("长文.html"),
            Format::Html
        )
        .is_err()
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(target_os = "macos")]
#[test]
fn markdown_export_pdf_paginates_chinese_code_and_lists() {
    let dir = tempfile::tempdir().unwrap();
    let text = format!(
        "# 计划\n\n{}\n\n- [x] 完成\n  - 说明\n\n```rust\nlet n = 1;\n```",
        "一段**中文**描述和英文说明。\n\n".repeat(75)
    );
    let target = save(&text, "计划", dir.path().join("计划"), Format::Pdf).unwrap();
    let bytes = fs::read(target).unwrap();
    assert!(bytes.starts_with(b"%PDF-"));
    let (image, pages) = alula_platform::preview::decode(&bytes, true, 1, 768).unwrap();
    assert!(pages >= 2);
    assert!(image.pixels().filter(|p| p[0] < 180).count() > 100);
    let (last, _) = alula_platform::preview::decode(&bytes, true, pages, 768).unwrap();
    assert!(last.pixels().filter(|p| p[0] < 180).count() > 10);
}

#[test]
fn markdown_export_cell_alignment_keeps_literal_text_escaped() {
    let source = r#"# 标题

| <!--alula:align=center-->帐号 | 数量 |
| :--- | ---: |
| <!--alula:align=right--><!--alula:align=left-->**甲** | <!--alula:align=left--><script>1</script> |
| <!--alula:align=left--> |
| \<!--alula:align=left--> | &#60;!--alula:align=center--&#62; |
| 乙<!--alula:align=right--> | <!--其他--> |
| `<!--alula:align=right-->` | 2 |

# 下文

脚注[^注]

[^注]: 表格

    | 项目 | 名称 |
    | --- | --- |
    | <!--alula:align=center-->脚注格 | 1 |"#;
    let source = source.replace('\n', "\r\n");
    let dir = tempfile::tempdir().unwrap();
    let target = save(
        &format!("\u{feff}{source}"),
        "测试",
        dir.path().join("单格对齐.html"),
        Format::Html,
    )
    .unwrap();
    let html = fs::read_to_string(target).unwrap();
    let mut plain = Vec::new();
    super::html(&source, "测试", &mut plain).unwrap();
    assert_eq!(html.as_bytes(), plain);
    assert!(html.contains(r#"<th align="center">帐号</th>"#), "{html}");
    assert!(html.contains(r#"<td align="right"><strong>甲</strong></td>"#));
    assert!(html.contains(r#"<td align="left">&lt;script&gt;1&lt;/script&gt;</td>"#));
    assert!(html.contains(r#"<td align="left"></td>"#));
    assert!(html.contains(r#"<td align="center">脚注格</td>"#), "{html}");
    assert_eq!(html.matches("alula:align=").count(), 4);
    assert!(html.contains("&lt;!--其他--&gt;"));
    assert!(html.contains(r#"<h1 id="下文">下文</h1>"#));
    assert!(!html.contains("<script>"));
}

#[test]
fn markdown_export_ux_callouts_keep_body_and_do_not_rewrite_code() {
    let source = "---\ntitle: 私有信息\n---\n\n> [!NOTE]\n> **注明**\n> > 嵌套\n\n> [!EXAMPLE]- 例子 <script>\n> [地址][id]\n\n[id]: https://example.org\n\n```\n> [!TIP]\n```";
    let dir = tempfile::tempdir().unwrap();
    let file = save(source, "测试", dir.path().join("导出.html"), Format::Html).unwrap();
    let html = fs::read_to_string(file).unwrap();
    assert!(
        html.contains("ⓘ NOTE") && html.contains("<strong>注明</strong>"),
        "{html}"
    );
    assert!(html.contains("例子 &lt;script&gt;") && !html.contains("<script>"));
    assert!(!html.contains("[!EXAMPLE]") && !html.contains("私有信息"));
    assert!(html.contains(r#"<a href="https://example.org">地址</a>"#));
    assert_eq!(html.matches("<blockquote>").count(), 3);
    assert!(html.contains("&gt; [!TIP]"));
}

#[test]
fn markdown_export_inline_preserves_literal_examples_and_escaped_titles() {
    let source = r#"# 初稿 :sparkles: & `<tag>`

[TOC]

请按 <kbd>⌘</kbd>+<KBD>E</KBD> :smile:，示例 `<kbd>K</kbd> :smile:`。<kbd onclick="no()">!</kbd>

\<kbd> \:smile:

```md
[TOC]
<kbd>X</kbd> :smile:
```"#;
    let dir = tempfile::tempdir().unwrap();
    let file = save(source, "测试", dir.path().join("导出.html"), Format::Html).unwrap();
    let body = fs::read_to_string(file).unwrap();
    assert!(body.contains("<kbd>⌘</kbd>+<kbd>E</kbd> 😄"), "{body}");
    assert!(body.contains("<a href="));
    assert!(body.contains("初稿 ✨ &amp; &lt;tag&gt;</a>"));
    assert!(!body.contains("<tag>") && !body.contains("<kbd onclick"));
    assert_eq!(body.matches("<kbd>").count(), 2);
    assert_eq!(body.matches(":smile:").count(), 3);
    assert_eq!(body.matches("[TOC]").count(), 1);
}
