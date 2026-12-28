//! Each checkout exercises two consecutive jumps (entry → service → domain).
//! Both target spellings also exist in a legacy module. In typed projects
//! the next three files hold the contract and its two implementations.
use super::lab::Project;

pub const PROJECTS: &[(Project, &str)] = &[
    (
        Project {
            language: "python",
            call: "invoice",
            definition: "total_due",
            files: &[
                (
                    "main.py",
                    r#"from shop.service.checkout import total_due as invoice
from shop.domain.models import Line
from shop.rules.member import Member
from shop.rules.voucher import Voucher

basket = [Line(120, 2), Line(160, 1)]
assert invoice([], Voucher(50)) == 0
assert invoice(basket, Member()) == 360
print("订单 🧾", invoice(basket, Voucher(50)))
"#,
                ),
                (
                    "shop/service/checkout.py",
                    r#"from typing import Sequence
from ..domain.models import Discount, Line
from ..domain.pricing import subtotal

def total_due(items: Sequence[Line], rule: Discount) -> int:
    gross = subtotal(items)
    return max(0, rule.apply(gross))
"#,
                ),
                (
                    "shop/domain/pricing.py",
                    r#"from typing import Iterable
from .models import Line

def subtotal(items: Iterable[Line]) -> int:
    return sum(line.cents * line.qty for line in items if line.qty > 0)
"#,
                ),
                (
                    "shop/domain/models.py",
                    r#"from dataclasses import dataclass
from typing import Protocol

@dataclass(frozen=True)
class Line:
    cents: int
    qty: int

class Discount(Protocol):
    def apply(self, cents: int) -> int: ...
"#,
                ),
                (
                    "shop/rules/member.py",
                    "class Member:\n    def apply(self, cents: int) -> int:\n        return cents * 90 // 100 if cents >= 300 else cents\n",
                ),
                (
                    "shop/rules/voucher.py",
                    r#"from dataclasses import dataclass

@dataclass
class Voucher:
    value: int

    def apply(self, cents: int) -> int:
        return cents - self.value
"#,
                ),
                (
                    "legacy/pricing.py",
                    "def subtotal(prices):\n    return sum(prices)\n\ndef total_due(prices):\n    return subtotal(prices)\n",
                ),
                ("shop/__init__.py", ""),
                ("shop/domain/__init__.py", ""),
                ("shop/service/__init__.py", ""),
                ("shop/rules/__init__.py", ""),
            ],
        },
        "subtotal",
    ),
    (
        Project {
            language: "javascript",
            call: "invoice",
            definition: "totalDue",
            files: &[
                (
                    "main.mjs",
                    r#"import assert from "node:assert/strict";
import { totalDue as invoice } from "./service/checkout.mjs";
import Member from "./rules/member.mjs";
import Voucher from "./rules/voucher.mjs";

const basket = [{ cents: 120, qty: 2 }, { cents: 160, qty: 1 }];
assert.equal(invoice([], new Voucher(50)), 0);
assert.equal(invoice(basket, new Member()), 360);
console.log("订单 🧾", invoice(basket, new Voucher(50)));
"#,
                ),
                (
                    "service/checkout.mjs",
                    r#"import { subtotal } from "../domain/pricing.mjs";

export function totalDue(items, rule) {
    const gross = subtotal(items);
    return Math.max(0, rule.apply(gross));
}
"#,
                ),
                (
                    "domain/pricing.mjs",
                    r#"export function subtotal(items) {
    return items.filter(line => line.qty > 0)
        .reduce((sum, line) => sum + line.qty * line.cents, 0);
}
"#,
                ),
                (
                    "domain/discount.mjs",
                    "export class Discount {\n    apply(cents) { return cents; }\n}\n",
                ),
                (
                    "rules/member.mjs",
                    r#"import { Discount } from "../domain/discount.mjs";

export default class Member extends Discount {
    apply(cents) { return cents >= 300 ? Math.floor(cents * 0.9) : cents; }
}
"#,
                ),
                (
                    "rules/voucher.mjs",
                    r#"import { Discount } from "../domain/discount.mjs";

export default class Voucher extends Discount {
    constructor(value) { super(); this.value = value; }
    apply(cents) { return cents - this.value; }
}
"#,
                ),
                (
                    "legacy/pricing.mjs",
                    "export function subtotal(prices) { return prices.reduce((a,b) => a+b, 0); }\nexport function totalDue(prices) { return subtotal(prices); }\n",
                ),
            ],
        },
        "subtotal",
    ),
    (
        Project {
            language: "typescript",
            call: "invoice",
            definition: "totalDue",
            files: &[
                (
                    "main.ts",
                    r#"import { totalDue as invoice } from "./service/checkout.js";
import { Member } from "./rules/member.js";
import { Voucher } from "./rules/voucher.js";

const basket = [{ cents: 120, qty: 2 }, { cents: 160, qty: 1 }];
if (invoice([], new Voucher(50)) !== 0) throw Error("empty");
if (invoice(basket, new Member()) !== 360) throw Error("member");
console.log("订单 🧾", invoice(basket, new Voucher(50)));
"#,
                ),
                (
                    "service/checkout.ts",
                    r#"import type { Discount, Line } from "../domain/models.js";
import { subtotal } from "../domain/pricing.js";

export function totalDue<T extends Discount>(items: readonly Line[], rule: T): number {
    const gross = subtotal(items);
    return Math.max(0, rule.apply(gross));
}
"#,
                ),
                (
                    "domain/pricing.ts",
                    r#"import type { Line } from "./models.js";

export function subtotal(items: readonly Line[]): number {
    return items.filter(line => line.qty > 0)
        .reduce((sum, line) => sum + line.qty * line.cents, 0);
}
"#,
                ),
                (
                    "domain/models.ts",
                    "export type Line = Readonly<{ cents: number; qty: number }>;\n\nexport interface Discount {\n    apply(cents: number): number;\n}\n",
                ),
                (
                    "rules/member.ts",
                    r#"import type { Discount } from "../domain/models.js";

export class Member implements Discount {
    apply(cents: number) { return cents >= 300 ? Math.floor(cents * 0.9) : cents; }
}
"#,
                ),
                (
                    "rules/voucher.ts",
                    r#"import type { Discount } from "../domain/models.js";

export class Voucher implements Discount {
    constructor(private readonly value: number) {}
    apply(cents: number) { return cents - this.value; }
}
"#,
                ),
                (
                    "legacy/pricing.ts",
                    "export function subtotal(prices: number[]) { return prices.reduce((a,b) => a+b, 0); }\nexport function totalDue(prices: number[]) { return subtotal(prices); }\n",
                ),
                (
                    "tsconfig.json",
                    r#"{"compilerOptions":{"target":"ES2020","module":"NodeNext","strict":true,"outDir":"bin"}}"#,
                ),
            ],
        },
        "subtotal",
    ),
    (
        Project {
            language: "php",
            call: "Invoice",
            definition: "Checkout",
            files: &[
                (
                    "main.php",
                    r#"<?php
require __DIR__ . '/bootstrap.php';
use Shop\Service\Checkout as Invoice;
use Shop\Rules\Member;
use Shop\Rules\Voucher;

$basket = [[120, 2], [160, 1]];
assert(Invoice::due([], new Voucher(50)) === 0);
assert(Invoice::due($basket, new Member()) === 360);
echo "订单 🧾 ", Invoice::due($basket, new Voucher(50)), PHP_EOL;
"#,
                ),
                (
                    "src/Service/Checkout.php",
                    r#"<?php
namespace Shop\Service;
use Shop\Domain\Discount;
use Shop\Domain\Pricing;

final class Checkout {
    public static function due(array $items, Discount $rule): int {
        $gross = Pricing::subtotal($items);
        return max(0, $rule->apply($gross));
    }
}
"#,
                ),
                (
                    "src/Domain/Pricing.php",
                    r#"<?php
namespace Shop\Domain;

final class Pricing {
    public static function subtotal(array $items): int {
        $sum = 0;
        foreach ($items as [$cents, $qty]) {
            $sum += $cents * max(0, $qty);
        }
        return $sum;
    }
}
"#,
                ),
                (
                    "src/Domain/Discount.php",
                    "<?php\nnamespace Shop\\Domain;\n\ninterface Discount {\n    public function apply(int $cents): int;\n}\n",
                ),
                (
                    "src/Rules/Member.php",
                    r#"<?php
namespace Shop\Rules;
use Shop\Domain\Discount;

final class Member implements Discount {
    public function apply(int $cents): int {
        return $cents >= 300 ? intdiv($cents * 90, 100) : $cents;
    }
}
"#,
                ),
                (
                    "src/Rules/Voucher.php",
                    r#"<?php
namespace Shop\Rules;
use Shop\Domain\Discount;

final class Voucher implements Discount {
    public function __construct(private int $value) {}
    public function apply(int $cents): int { return $cents - $this->value; }
}
"#,
                ),
                (
                    "legacy/Pricing.php",
                    "<?php\nnamespace Legacy;\nclass Pricing { public static function subtotal(array $prices): int { return array_sum($prices); } }\nclass Checkout extends Pricing {}\n",
                ),
                (
                    "bootstrap.php",
                    r#"<?php
spl_autoload_register(static function (string $class): void {
    if (str_starts_with($class, 'Shop\\')) {
        require __DIR__ . '/src/' . str_replace('\\', '/', substr($class, 5)) . '.php';
    }
});
"#,
                ),
            ],
        },
        "Pricing",
    ),
    (
        Project {
            language: "rust",
            call: "invoice",
            definition: "total_due",
            files: &[
                (
                    "src/main.rs",
                    r#"mod domain;
mod legacy;
mod rules;
mod service;

use crate::domain::Line;
use crate::rules::{member::Member, voucher::Voucher};
use crate::service::checkout::total_due as invoice;

fn main() {
    let basket = [Line(120, 2), Line(160, 1)];
    assert_eq!(legacy::total_due(&[240, 160]), 400);
    assert_eq!(invoice(&[], &Voucher(50)), 0);
    assert_eq!(invoice(&basket, &Member), 360);
    println!("订单 🧾 {}", invoice(&basket, &Voucher(50)));
}
"#,
                ),
                (
                    "src/service/checkout.rs",
                    r#"use crate::domain::{Discount, Line, pricing::subtotal};

pub fn total_due(items: &[Line], rule: &impl Discount) -> u32 {
    let gross = subtotal(items);
    rule.apply(gross)
}
"#,
                ),
                (
                    "src/domain/pricing.rs",
                    r#"use super::Line;

pub fn subtotal(items: &[Line]) -> u32 {
    items.iter().map(|Line(cents, qty)| cents * qty).sum()
}
"#,
                ),
                (
                    "src/domain/mod.rs",
                    "pub mod pricing;\n\npub struct Line(pub u32, pub u32);\n\npub trait Discount {\n    fn apply(&self, cents: u32) -> u32;\n}\n",
                ),
                (
                    "src/rules/member.rs",
                    r#"use crate::domain::Discount;

pub struct Member;

impl Discount for Member {
    fn apply(&self, cents: u32) -> u32 {
        if cents >= 300 { cents * 90 / 100 } else { cents }
    }
}
"#,
                ),
                (
                    "src/rules/voucher.rs",
                    r#"use crate::domain::Discount;

pub struct Voucher(pub u32);

impl Discount for Voucher {
    fn apply(&self, cents: u32) -> u32 {
        cents.saturating_sub(self.0)
    }
}
"#,
                ),
                (
                    "src/legacy.rs",
                    "pub fn subtotal(prices: &[u32]) -> u32 { prices.iter().sum() }\npub fn total_due(prices: &[u32]) -> u32 { subtotal(prices) }\n",
                ),
                ("src/service/mod.rs", "pub mod checkout;\n"),
                ("src/rules/mod.rs", "pub mod member;\npub mod voucher;\n"),
                (
                    "Cargo.toml",
                    "[package]\nname = \"order-service\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
                ),
            ],
        },
        "subtotal",
    ),
    (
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
    "shop/domain"
    "shop/rules"
    billing "shop/service"
)

func main() {
    basket := []domain.Line{{Cents: 120, Qty: 2}, {Cents: 160, Qty: 1}}
    if billing.TotalDue(nil, rules.Voucher(50)) != 0 { panic("empty") }
    if billing.TotalDue(basket, rules.Member{}) != 360 { panic("member") }
    fmt.Println("订单 🧾", billing.TotalDue(basket, rules.Voucher(50)))
}
"#,
                ),
                (
                    "service/checkout.go",
                    r#"package service

import "shop/domain"

func TotalDue(items []domain.Line, rule domain.Discount) int {
    gross := domain.Subtotal(items)
    due := rule.Apply(gross)
    if due < 0 { return 0 }
    return due
}
"#,
                ),
                (
                    "domain/pricing.go",
                    r#"package domain

func Subtotal(items []Line) int {
    sum := 0
    for _, line := range items {
        if line.Qty > 0 { sum += line.Cents * line.Qty }
    }
    return sum
}
"#,
                ),
                (
                    "domain/models.go",
                    "package domain\n\ntype Line struct { Cents, Qty int }\n\ntype Discount interface { Apply(int) int }\n",
                ),
                (
                    "rules/member.go",
                    "package rules\n\ntype Member struct{}\n\nfunc (Member) Apply(cents int) int {\n    if cents >= 300 { return cents * 90 / 100 }\n    return cents\n}\n",
                ),
                (
                    "rules/voucher.go",
                    "package rules\n\ntype Voucher int\n\nfunc (v Voucher) Apply(cents int) int { return cents - int(v) }\n",
                ),
                (
                    "legacy/pricing.go",
                    r#"package legacy

type Member struct{}
func (Member) Apply(cents float64) float64 { return cents }

func Subtotal(prices []int) int {
    sum := 0
    for _, cents := range prices { sum += cents }
    return sum
}

func TotalDue(prices []int) int { return Subtotal(prices) }
"#,
                ),
                ("go.mod", "module shop\n\ngo 1.20\n"),
            ],
        },
        "Subtotal",
    ),
    (
        Project {
            language: "c",
            call: "total_due",
            definition: "total_due",
            files: &[
                (
                    "main.c",
                    r#"#include "service/checkout.h"
#include "rules/discount.h"
#include <assert.h>
#include <stdio.h>

int main(void) {
    const Line basket[] = {{120, 2}, {160, 1}};
    assert(total_due(NULL, 0, voucher) == 0);
    assert(total_due(basket, 2, member) == 360);
    printf("订单 🧾 %d\n", total_due(basket, 2, voucher));
}
"#,
                ),
                (
                    "service/checkout.h",
                    r#"#pragma once
#include "../domain/pricing.h"
#include "../rules/discount.h"

static inline int total_due(const Line *items, size_t count, Discount rule) {
    int gross = subtotal(items, count);
    int due = rule(gross);
    return due < 0 ? 0 : due;
}
"#,
                ),
                (
                    "domain/pricing.h",
                    r#"#pragma once
#include <stddef.h>

typedef struct { int cents, qty; } Line;

static inline int subtotal(const Line *items, size_t count) {
    int sum = 0;
    for (size_t i = 0; i < count; ++i) {
        if (items[i].qty > 0) sum += items[i].cents * items[i].qty;
    }
    return sum;
}
"#,
                ),
                (
                    "rules/discount.h",
                    "#pragma once\n\ntypedef int (*Discount)(int);\nint member(int cents);\nint voucher(int cents);\n",
                ),
                (
                    "rules/member.c",
                    "#include \"discount.h\"\n\nint member(int cents) { return cents >= 300 ? cents * 90 / 100 : cents; }\n",
                ),
                (
                    "rules/voucher.c",
                    "#include \"discount.h\"\n\nint voucher(int cents) { return cents - 50; }\n",
                ),
                (
                    "legacy/pricing.h",
                    "#pragma once\n\nstatic inline int subtotal(int cents) { return cents; }\nstatic inline int total_due(int cents) { return subtotal(cents); }\n",
                ),
            ],
        },
        "subtotal",
    ),
];
