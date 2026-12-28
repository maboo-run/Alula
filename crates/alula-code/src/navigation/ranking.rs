use super::{Evidence, Intent, LanguageId, SourceId, Target};
use alula_platform::i18n::tr;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Interface,
    Implementation,
    Mock,
    Test,
    Definition,
    Usage,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Self::Interface => tr("接口"),
            Self::Implementation => tr("实现"),
            Self::Test => tr("测试"),
            Self::Mock => "Mock",
            Self::Definition => tr("定义"),
            Self::Usage => tr("用法"),
        }
    }
    pub fn for_path(path: &Path) -> Option<Self> {
        let p = path.to_string_lossy().to_lowercase();
        let name = path.file_stem()?.to_string_lossy();
        let part = |token: &str| p.split(['/', '\\', '.', '_', '-']).any(|v| v == token);
        if part("mock") || part("mocks") || name.to_ascii_lowercase().contains("mock") {
            Some(Self::Mock)
        } else if part("test")
            || part("tests")
            || part("spec")
            || name.ends_with("Test")
            || name.ends_with("Tests")
        {
            Some(Self::Test)
        } else {
            None
        }
    }
}

pub(super) fn rank(targets: &mut [Target], origin: &SourceId, intent: Intent) {
    for t in targets.iter_mut() {
        // A generated Go mock file may also contain an interface declaration.
        if intent == Intent::Interfaces {
            continue;
        }
        t.role = Role::for_path(t.source.path()).unwrap_or_else(|| {
            if intent == Intent::References {
                Role::Usage
            } else if t.role == Role::Interface
                || (LanguageId::detect(t.source.path()) != LanguageId::Go
                    && t.line
                        .split_whitespace()
                        .any(|w| matches!(w, "interface" | "trait" | "interface{")))
            {
                Role::Interface
            } else if intent == Intent::Implementations
                || matches!(
                    t.evidence,
                    Evidence::Promoted | Evidence::MethodSet | Evidence::PromotedPointer
                )
            {
                Role::Implementation
            } else {
                t.role
            }
        })
    }
    // A concrete implementation outranks the contract in the caller's file.
    targets.sort_by_cached_key(|t| {
        let common = origin
            .path()
            .components()
            .zip(t.source.path().components())
            .take_while(|(a, b)| a == b)
            .count();
        (
            t.evidence == Evidence::Spelling,
            intent == Intent::Implementations && t.role != Role::Implementation,
            t.source != *origin,
            match t.role {
                Role::Mock => 2,
                Role::Test => 1,
                _ => 0,
            },
            t.source.git_path().is_none(),
            std::cmp::Reverse(common),
            t.source.path().to_owned(),
            t.position.row,
            t.position.byte,
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::navigation::{Position, Revision};
    #[test]
    fn known_and_nearby_sources_precede_tests_mocks_and_unverified_matches() {
        let root = std::env::temp_dir().canonicalize().unwrap();
        let src = |s: &str| SourceId::project(&root, Path::new(s)).unwrap();
        let mut rows = ["a.go", "a_mock.go", "a_test.go", "service/s.go", "z.go"].map(|p| Target {
            source: src(p),
            position: Position { row: 1, byte: 2 },
            revision: Revision::of(""),
            evidence: if p == "a.go" {
                Evidence::Spelling
            } else {
                Evidence::Package
            },
            line: String::new(),
            role: Role::Definition,
        });
        rank(&mut rows, &src("service/use.go"), Intent::Implementations);
        assert_eq!(rows[0].source.path(), Path::new("service/s.go"));
        assert_eq!(rows[0].role, Role::Implementation);
        assert_eq!(rows[2].role, Role::Test);
        assert_eq!(rows[3].role, Role::Mock);
        assert_eq!(rows[4].evidence, Evidence::Spelling);
    }
}
