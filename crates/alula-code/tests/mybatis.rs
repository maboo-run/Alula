use alula_code::{navigation::*, *};
use std::{fs, path::Path, process::Command, sync::atomic::AtomicBool};

const API: &str = r#"package org.store;
import org.audit.Tracked;
import org.apache.ibatis.annotations.Select;
@Tracked
public interface InvoiceMapper {
    /** 精确查找 {@link InvoiceMapper#findOne(long)} */
    Invoice findOne(long id);
    @Select("SELECT count(*) FROM invoice")
    int countAll();
}
"#;
const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE mapper PUBLIC "-//mybatis.org//DTD Mapper 3.0//EN" "https://mybatis.org/dtd/mybatis-3-mapper.dtd">
<mapper namespace="org.store.InvoiceMapper">
  <resultMap id="invoiceMap" type="org.store.Invoice"/>
  <sql id="fields">id, cents</sql>
  <!-- <select id="notSql"/> -->
  <select id="findOne" resultMap="invoiceMap">
    SELECT <include refid="fields"/> FROM invoice WHERE id = #{id}
  </select>
</mapper>"#;

#[test]
fn mapper_identity_comments_annotations_and_fragments() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(root)
            .status()
            .unwrap()
            .success()
    );
    let files = [
        ("InvoiceMapper.java", API),
        ("queries.xml", XML),
        ("legacy.java", &API.replace("org.store", "org.legacy")),
        ("legacy.xml", &XML.replace("org.store", "org.legacy")),
        ("Invoice.java", "package org.store; public class Invoice {}"),
        (
            "Tracked.java",
            "package org.audit; public @interface Tracked {}",
        ),
        ("fake.java", "package other; public @interface Tracked {}"),
        (
            "usage.java",
            "package app;\nimport org.store.InvoiceMapper;\nclass Usage { InvoiceMapper dao; long load(){return dao.findOne(3).id;} }",
        ),
    ];
    for (path, text) in files {
        fs::write(root.join(path), text).unwrap();
    }
    let paths = list_files(root, 50).unwrap();
    let cancel = AtomicBool::new(false);
    let mut index = SymbolIndex::open(&root.join(".git/i")).unwrap();
    index.refresh(root, &Default::default(), &cancel).unwrap();
    for db in [None, Some(&index)] {
        for (src, needle, delta, intent, dest, target, extra) in [
            (0, "Invoice findOne", 8, Intent::Smart, 1, "id=\"findOne", 4),
            (
                0,
                "Invoice findOne",
                8,
                Intent::Implementations,
                1,
                "id=\"findOne",
                4,
            ),
            (1, "findOne", 0, Intent::Smart, 0, "Invoice findOne", 8),
            (
                1,
                "InvoiceMapper",
                0,
                Intent::Smart,
                0,
                "interface InvoiceMapper",
                10,
            ),
            (
                1,
                "store.Invoice\"",
                6,
                Intent::Smart,
                4,
                "class Invoice",
                6,
            ),
            (1, "refid=\"fields", 7, Intent::Smart, 1, "id=\"fields", 4),
            (
                1,
                "resultMap=\"invoiceMap",
                11,
                Intent::Smart,
                1,
                "id=\"invoiceMap",
                4,
            ),
            (0, "#findOne", 1, Intent::Smart, 0, "Invoice findOne", 8),
            (0, "@Tracked", 1, Intent::Smart, 5, "interface Tracked", 10),
            (0, "countAll", 0, Intent::Implementations, 0, "@Select", 1),
            (7, "dao.findOne", 4, Intent::Smart, 0, "Invoice findOne", 8),
            (
                7,
                "dao.findOne",
                4,
                Intent::Implementations,
                1,
                "id=\"findOne",
                4,
            ),
        ] {
            let (path, text) = files[src];
            let id = SourceId::project(root, Path::new(path)).unwrap();
            let offset = text.find(needle).unwrap() + delta;
            let result = resolve_with_files(
                db,
                Query {
                    source: &id,
                    text,
                    offset,
                    intent,
                    cancel: &cancel,
                },
                &paths,
            )
            .unwrap();
            assert_eq!(result.targets.len(), 1, "{path} {needle}: {result:?}");
            let t = &result.targets[0];
            let (file, expected) = files[dest];
            assert_eq!(t.source.path(), Path::new(file), "{needle} {t:?}");
            assert!(t.verify(expected));
            assert_eq!(
                t.position.offset(expected),
                Some(expected.find(target).unwrap() + extra),
                "{needle} {t:?}"
            );
        }
    }
    assert!(
        index
            .find("findOne", Some(SymbolKind::Definition), 10)
            .unwrap()
            .iter()
            .any(|s| s.path.ends_with("queries.xml"))
    );
    assert!(index.find("notSql", None, 10).unwrap().is_empty());
    assert!(!highlight(Path::new("queries.xml"), XML).unwrap().is_empty());
}

#[test]
fn service_method_and_documentation_resolve_the_declared_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let api = "package api; public interface Billing { int charge(long id); }";
    let body = "package app; import api.Billing; class Online implements Billing { public int charge(long id){return 1;} }";
    let use_site = "package app; import api.Billing; class Request { Billing billing;\n// see Billing#charge and unlinked charge\nint submit(){ return billing.charge(42); }}";
    let mut files = Vec::new();
    for (file, text) in [
        ("Billing.java", api),
        ("Online.java", body),
        (
            "Legacy.java",
            "package legacy; class Legacy implements Billing { public int charge(long id){return 0;} }",
        ),
        ("Request.java", use_site),
    ] {
        fs::write(root.join(file), text).unwrap();
        files.push(file.into());
    }
    for (file, text, offset, intent, target) in [
        (
            "Request.java",
            use_site,
            use_site.find("#charge").unwrap() + 2,
            Intent::Smart,
            "Billing.java",
        ),
        (
            "Request.java",
            use_site,
            use_site.rfind("charge").unwrap(),
            Intent::Implementations,
            "Online.java",
        ),
        (
            "Billing.java",
            api,
            api.find("charge").unwrap(),
            Intent::Implementations,
            "Online.java",
        ),
    ] {
        let id = SourceId::project(root, Path::new(file)).unwrap();
        let result = resolve_with_files(
            None,
            Query {
                source: &id,
                text,
                offset,
                intent,
                cancel: &AtomicBool::new(false),
            },
            &files,
        )
        .unwrap();
        assert_eq!(result.targets.len(), 1, "{result:?}");
        let t = &result.targets[0];
        assert_eq!(t.source.path(), Path::new(target));
        assert!(t.line.contains("charge"));
    }
    let syms =
        document_symbols(Path::new("Request.java"), use_site, &AtomicBool::new(false)).unwrap();
    assert_eq!(syms.iter().filter(|s| s.name == "charge").count(), 1);
}

#[test]
fn xml_comments_invalid_content_and_unrelated_documents_are_not_bindings() {
    for text in [
        r#"<bean id="findOne"/>"#,
        r#"<mapper namespace="org.Test"><select id="broken">"#,
        r#"<!DOCTYPE mapper [<!ENTITY key "value">]><mapper namespace="org.Test"><select id="&key;"/></mapper>"#,
        r#"<mapper namespace="org.Test"><!-- <insert id="fake"/> --></mapper>"#,
    ] {
        assert!(
            document_symbols(Path::new("x.xml"), text, &AtomicBool::new(false))
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn unrelated_select_annotation_is_not_a_mapper_implementation() {
    let tmp = tempfile::tempdir().unwrap();
    let path = Path::new("Menu.java");
    let text = "package ui; import ui.events.Select; interface Menu { @Select(1) void choose(); }";
    fs::write(tmp.path().join(path), text).unwrap();
    let id = SourceId::project(tmp.path(), path).unwrap();
    let result = resolve_with_files(
        None,
        Query {
            source: &id,
            text,
            offset: text.find("choose").unwrap(),
            intent: Intent::Implementations,
            cancel: &AtomicBool::new(false),
        },
        &[path.to_path_buf()],
    )
    .unwrap();
    assert!(result.targets.is_empty(), "{result:?}");
}
