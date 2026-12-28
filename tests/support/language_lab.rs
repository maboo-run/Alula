//! Same source projects for the SQLite, LSP and virtual-window tests.
use std::{fs, path::Path, process::Command};

pub struct Project {
    pub language: &'static str,
    pub call: &'static str,
    pub definition: &'static str,
    // Entry point first, expected declaration second.
    pub files: &'static [(&'static str, &'static str)],
}

pub const PROJECTS: &[Project] = &[
    Project {
        language: "python",
        call: "invoice",
        definition: "total_due",
        files: &[
            (
                "main.py",
                r#"from shop.cart import total_due as invoice
from shop.cart import Member

if __name__ == "__main__":
    print("订单 🧾", invoice([120, 240], Member(10)))
"#,
            ),
            (
                "shop/cart.py",
                r#"from dataclasses import dataclass
from typing import List, Protocol

MINIMUM = 100

class Discount(Protocol):
    def apply(self, cents: int) -> int: ...

@dataclass
class Member:
    percent: int

    def apply(self, cents: int) -> int:
        return cents * (100 - self.percent) // 100

def total_due(items: List[int], rule: Discount) -> int:
    gross = sum(items)
    return rule.apply(gross) if gross >= MINIMUM else gross
"#,
            ),
            ("shop/__init__.py", ""),
            (
                "test_cart.py",
                "from shop.cart import Member, total_due\n\ndef test_zero():\n    assert total_due([], Member(5)) == 0\n",
            ),
        ],
    },
    Project {
        language: "java",
        call: "Member",
        definition: "Member",
        files: &[
            (
                "src/Main.java",
                r#"import shop.Member;
import shop.Discount;

public class Main {
    public static void main(String[] args) {
        Discount rule = new Member();
        System.out.println(rule.apply(360));
    }
}
"#,
            ),
            (
                "src/shop/Member.java",
                r#"package shop;

public final class Member implements Discount {
    public static final int RATE = 90;

    @Override
    public int apply(int cents) {
        return Math.max(0, cents * RATE / 100);
    }
}
"#,
            ),
            (
                "src/shop/Discount.java",
                "package shop;\n\npublic interface Discount {\n    int apply(int cents);\n}\n",
            ),
            (
                "src/other/Member.java",
                "package other;\n\npublic class Member {}\n",
            ),
            (
                ".project",
                r#"<projectDescription><name>shop</name><projects/><buildSpec><buildCommand><name>org.eclipse.jdt.core.javabuilder</name></buildCommand></buildSpec><natures><nature>org.eclipse.jdt.core.javanature</nature></natures></projectDescription>"#,
            ),
            (
                ".classpath",
                r#"<classpath><classpathentry kind="src" path="src"/><classpathentry kind="con" path="org.eclipse.jdt.launching.JRE_CONTAINER"/><classpathentry kind="output" path="bin"/></classpath>"#,
            ),
        ],
    },
    Project {
        language: "c",
        call: "MEMBER_RATE",
        definition: "MEMBER_RATE",
        files: &[
            (
                "main.c",
                r#"#include "cart.h"
#include <stdio.h>

int main(void) {
    Cart cart = { .cents = 360 };
    printf("%d\n", total_due(cart, MEMBER_RATE));
    return 0;
}
"#,
            ),
            (
                "cart.h",
                r#"#ifndef CART_H
#define CART_H

#define MEMBER_RATE 90
typedef struct { int cents; } Cart;
int total_due(Cart cart, int rate);

#endif
"#,
            ),
            (
                "cart.c",
                "#include \"cart.h\"\n\nint total_due(Cart cart, int rate) {\n    return cart.cents * rate / 100;\n}\n",
            ),
        ],
    },
    Project {
        language: "javascript",
        call: "invoice",
        definition: "totalDue",
        files: &[
            (
                "main.mjs",
                r#"import { totalDue as invoice, member } from "./cart.mjs";

console.log("订单 🧾", invoice([120, 240], member));
"#,
            ),
            (
                "cart.mjs",
                r#"export const member = cents => Math.floor(cents * 0.9);

export function totalDue(items, rule = x => x) {
    const gross = items.reduce((sum, x) => sum + x, 0);
    return rule(gross);
}
"#,
            ),
            (
                "view.jsx",
                "import { totalDue } from './cart.mjs';\nexport const Receipt = ({items}) => <strong>{totalDue(items)}</strong>;\n",
            ),
            (
                "jsconfig.json",
                r#"{"compilerOptions":{"allowJs":true,"checkJs":true,"jsx":"preserve"}}"#,
            ),
        ],
    },
    Project {
        language: "php",
        call: "Loyalty",
        definition: "Member",
        files: &[
            (
                "main.php",
                r#"<?php
require __DIR__ . '/src/Member.php';
use Shop\Member as Loyalty;

$rule = new Loyalty();
echo $rule->apply(360), PHP_EOL;
"#,
            ),
            (
                "src/Member.php",
                r#"<?php
namespace Shop;

interface Discount {
    public function apply(int $cents): int;
}

final class Member implements Discount {
    private const RATE = 90;

    public function apply(int $cents): int {
        return intdiv($cents * self::RATE, 100);
    }
}
"#,
            ),
            (
                "legacy/Member.php",
                "<?php\nnamespace Legacy;\nclass Member {}\n",
            ),
            (
                "view.phtml",
                "<strong><?= htmlspecialchars((string) $rule->apply(120)) ?></strong>\n",
            ),
        ],
    },
    Project {
        language: "typescript",
        call: "invoice",
        definition: "totalDue",
        files: &[
            (
                "main.ts",
                r#"import { totalDue as invoice, Member } from "./cart.js";

console.log("订单 🧾", invoice([120, 240], new Member()));
"#,
            ),
            (
                "cart.ts",
                r#"export interface Discount {
    apply(cents: number): number;
}

export class Member implements Discount {
    apply(cents: number) { return Math.floor(cents * 0.9); }
}

export function totalDue<T extends Discount>(items: number[], rule: T): number {
    return rule.apply(items.reduce((sum, x) => sum + x, 0));
}
"#,
            ),
            (
                "tsconfig.json",
                r#"{"compilerOptions":{"target":"ES2020","module":"NodeNext","strict":true}}"#,
            ),
        ],
    },
    Project {
        language: "tsx",
        call: "Receipt",
        definition: "Receipt",
        files: &[
            (
                "main.tsx",
                r#"import { Receipt } from "./view";

export const checkout = <Receipt cents={360} />;
"#,
            ),
            (
                "view.tsx",
                r#"type Props = { cents: number };

export const Receipt = ({ cents }: Props) => <strong>{cents}</strong>;
"#,
            ),
            (
                "tsconfig.json",
                r#"{"compilerOptions":{"jsx":"preserve","noEmit":true}}"#,
            ),
        ],
    },
    Project {
        language: "rust",
        call: "invoice",
        definition: "total_due",
        files: &[
            (
                "src/main.rs",
                r#"mod cart;
use crate::cart::{total_due as invoice, Member};

fn main() {
    println!("订单 🧾 {}", invoice(&[120, 240], &Member));
}
"#,
            ),
            (
                "src/cart.rs",
                r#"pub trait Discount {
    fn apply(&self, cents: u32) -> u32;
}

pub struct Member;

impl Discount for Member {
    fn apply(&self, cents: u32) -> u32 {
        cents * 90 / 100
    }
}

pub fn total_due(items: &[u32], rule: &impl Discount) -> u32 {
    rule.apply(items.iter().sum())
}

#[test]
fn empty_cart() {
    assert_eq!(total_due(&[], &Member), 0);
}
"#,
            ),
            (
                "Cargo.toml",
                "[package]\nname = \"checkout\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
        ],
    },
    Project {
        language: "go",
        call: "TotalDue",
        definition: "TotalDue",
        files: &[
            (
                "main.go",
                r#"package main

import (
    "fmt"
    "shop/cart"
)

func main() {
    fmt.Println(cart.TotalDue([]int{120, 240}, cart.Member{}))
}
"#,
            ),
            (
                "cart/cart.go",
                r#"package cart

type Discount interface { Apply(int) int }
type Member struct{}

func (Member) Apply(cents int) int { return cents * 90 / 100 }

func TotalDue(items []int, rule Discount) int {
    sum := 0
    for _, price := range items { sum += price }
    return rule.Apply(sum)
}
"#,
            ),
            ("go.mod", "module shop\n\ngo 1.20\n"),
        ],
    },
];

impl Project {
    // The main navigation tests also exercise imports, types and macros.
    // For implementation clicks use an actual call and the exact body.
    pub fn implementation_call(&self) -> (&str, &str, &str, usize) {
        let (call, file, name) = match self.language {
            "java" | "php" => ("apply", 1, "apply"),
            "c" => ("total_due", 2, "total_due"),
            _ => (self.call, 1, self.definition),
        };
        let (dest, body) = self.files[file];
        let offset = if self.language == "php" {
            body.rfind(name)
        } else {
            body.find(name)
        };
        (call, dest, body, offset.unwrap())
    }

    pub fn write(&self, root: &Path) {
        fs::create_dir(root).unwrap();
        let git = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .current_dir(root)
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        git(&["init", "-q", "-b", "main"]);
        fs::write(
            root.join(".gitignore"),
            "target/\nCargo.lock\n__pycache__/\n*.class\nbin/\n.settings/\n.cache/\n",
        )
        .unwrap();
        for (file, body) in self.files {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
    }
}
