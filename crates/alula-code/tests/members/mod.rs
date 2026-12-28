use super::*;

#[test]
fn script_jump_constructor_fields_methods_and_references_use_the_actual_instance() {
    let js = "model.js";
    let p = Project::new(&[
        (
            js,
            r#"// 中文🙂
class Draft {
  constructor() {
    this.rows = [{ id: 1, action: 'save' }]
    this['settings'] = { theme: 'dark' }
  }
  select(keys) {
    const self = this
    for (const key of keys) {
      const mode = this.rows.find(item => item.id === key).action
      self.apply(mode)
    }
    return () => this.settings.theme
  }
  apply(mode) { this.rows = [] }
  run() { this.apply() }
}
class Noise { constructor() { this.rows = 4 } load() { return this.rows + 1 } }
const draft = new Draft()
draft.rows?.length
draft.select()
"#,
        ),
        ("noise.js", "export const rows = []; function apply() {}"),
    ]);
    for (needle, definition) in [
        ("rows.find", "rows = [{"),
        ("rows = []", "rows = [{"),
        ("rows?.", "rows = [{"),
        ("settings.theme", "settings']"),
        ("theme\n", "theme:"),
        ("apply(mode)\n", "apply(mode) {"),
        ("apply()", "apply(mode) {"),
        ("select()", "select(keys)"),
        ("item.id", "item =>"),
        ("key).action", "key of"),
        ("mode)\n", "mode ="),
        ("keys)", "keys) {"),
        ("id ===", "id: 1"),
        ("action\n", "action:"),
    ] {
        p.check(js, needle, Intent::Smart, &[(js, definition)]);
    }
    for intent in [Intent::Smart, Intent::References] {
        p.check(
            js,
            "rows = [{",
            intent,
            &[(js, "rows.find"), (js, "rows = []"), (js, "rows?.")],
        );
    }
}

#[test]
fn script_jump_array_properties_through_destructuring_spreads_and_relative_exports() {
    let js = "src/load.js";
    let defs = "src/registry.js";
    let p = Project::new(&[
        (
            js,
            r#"import registry from '@/registry'
class Actions {
  constructor() {
    const { main: first, rest } = registry || {}
    this.entries = [...first, ...rest]
  }
  lookup(code) {
    const action = this.entries.find(row => row.code === code).execute
    return registry[action]()
  }
}"#,
        ),
        (
            defs,
            "const main=[{code: 1, execute: 'go'}]; const rest=[{code: 2, execute: 'stop'}]; export default {main, rest}",
        ),
        ("noise.js", "const execute = 'wrong'; const code = 3"),
    ]);
    p.check(
        js,
        "execute",
        Intent::Smart,
        &[(defs, "execute: 'go'"), (defs, "execute: 'stop'")],
    );
    p.check(
        js,
        "code ===",
        Intent::Smart,
        &[(defs, "code: 1"), (defs, "code: 2")],
    );
    p.check(js, "action]", Intent::Smart, &[(js, "action =")]);
}

#[test]
fn script_jump_field_initializers_aliases_nested_this_and_static_members() {
    let js = "panel.js";
    let p = Project::new(&[
        (
            js,
            r#"class A {
  size = 1
  static size = 3
  #cache = {}
  get width() { return this.size + 1 }
  static read() { return this.size * 2 }
  click = () => this.#cache
  render() {
    const object = { size: 2, read() { return this.size * 3 } }
    const self = this
    function inner() { return this.size * 4 }
    return (() => self.width)()
  }
}
const a = new A()
a['size']
A.size
"#,
        ),
        ("wrong.js", "const size = 1"),
    ]);
    for (needle, def) in [
        ("size + 1", "size = 1"),
        ("size * 2", "size = 3"),
        ("size * 3", "size: 2"),
        ("cache\n", "cache ="),
        ("width)", "width()"),
        ("size']", "size = 1"),
        ("size\n", "size = 3"),
    ] {
        p.check(js, needle, Intent::Smart, &[(js, def)]);
    }
    p.check(js, "size * 4", Intent::Smart, &[]);
}

#[test]
fn script_jump_imported_ts_class_fields_inheritance_and_vue_instances() {
    let defs = "src/row.ts";
    let p = Project::new(&[
        (
            defs,
            r#"export class Base { protected rows: number[] = []; reset() {} }
export class Row extends Base {
    constructor(readonly title: string) { super() }
    count() { super.reset(); return this.rows.length + this.title.length }
}"#,
        ),
        ("src/index.ts", "export { Row as Record } from './row'"),
        (
            "src/panel.tsx",
            "import {Record} from './index'; const row = new Record('a'); row.reset(); row.title; row.rows;",
        ),
        (
            "src/Page.vue",
            "<script setup lang='ts'>import {Record} from './index'; const row=new Record('b'); row.title; row.reset()</script>",
        ),
    ]);
    p.check(
        defs,
        "rows.length",
        Intent::Smart,
        &[(defs, "rows: number")],
    );
    p.check(defs, "reset();", Intent::Smart, &[(defs, "reset() {}")]);
    p.check(
        defs,
        "title.length",
        Intent::Smart,
        &[(defs, "title: string")],
    );
    for (file, needle) in [("src/panel.tsx", "title;"), ("src/Page.vue", "title;")] {
        p.check(file, needle, Intent::Smart, &[(defs, "title: string")]);
        p.check(file, "reset()", Intent::Smart, &[(defs, "reset() {}")]);
    }
}

#[test]
fn script_jump_external_imports_stop_at_local_bindings_and_keep_reverse_scope() {
    let p = Project::new(&[
        (
            "src/page.vue",
            r#"<script>
import { start as begin } from '@pkg/watch/instance'
export default {
  created() { const job = begin() },
  methods: { call(begin) { return begin(2) } }
}
</script>"#,
        ),
        (
            "src/page.js",
            r#"import { start as begin } from '@pkg/watch/instance'
function call(begin) { return begin(2) }
const job = begin()"#,
        ),
        ("src/wrong.js", "export function begin(){}"),
    ]);
    for file in ["src/page.js", "src/page.vue"] {
        p.check(file, "begin()", Intent::Smart, &[(file, "begin }")]);
        p.check(file, "begin()", Intent::Implementations, &[]);
        p.check(file, "begin(2)", Intent::Smart, &[(file, "begin) {")]);
        p.check(file, "begin }", Intent::Smart, &[(file, "begin()")]);
    }
}

#[test]
fn script_jump_public_module_bindings_and_project_objects_work_from_js_and_vue() {
    let p = Project::new(&[
        (
            "src/helpers.js",
            "import { out } from 'library'; import kit from 'factory'; const { open: show } = kit; export { out, show }",
        ),
        (
            "src/entry.js",
            "export { show as display, out } from './helpers'",
        ),
        (
            "src/obj.js",
            "const driver={ run(n) { return n } }; export default driver;",
        ),
        (
            "src/use.js",
            "import {display,out} from './entry'; import service from '@/obj'; display(); out(); service.run();",
        ),
        (
            "src/use.vue",
            "<script setup>import {display,out} from './entry'; import service from '@/obj'; display(); out(); service.run();</script>",
        ),
    ]);
    for file in ["src/use.js", "src/use.vue"] {
        p.check(
            file,
            "display()",
            Intent::Smart,
            &[("src/helpers.js", "show } =")],
        );
        p.check(
            file,
            "out()",
            Intent::Smart,
            &[("src/helpers.js", "out } from")],
        );
        p.check(file, "run()", Intent::Smart, &[("src/obj.js", "run(n)")]);
    }
}

#[test]
fn script_jump_class_and_vue_assignments_obey_scope_and_declared_members() {
    let p = Project::new(&[
        (
            "a.vue",
            "<script>export default {data(){return { list: [] }}, created(){ const self=this; self.cache = []; this.list = [1] }, methods:{ load(){ return this.cache.length + this.list.length } } }</script>",
        ),
        (
            "b.vue",
            "<script lang='ts'>export default class Model { constructor() { this.cache = [] } run(){return this.cache.length} }</script>",
        ),
        (
            "c.js",
            "export default {data(){return {cache: []}}, methods:{read(){return this.cache.length}, run(){this.read()}}}",
        ),
        ("d.js", "export function read() {}"),
    ]);
    for (file, def) in [
        ("a.vue", "cache ="),
        ("b.vue", "cache ="),
        ("c.js", "cache:"),
    ] {
        p.check(file, "cache.length", Intent::Smart, &[(file, def)]);
    }
    p.check("a.vue", "list.length", Intent::Smart, &[("a.vue", "list:")]);
    p.check("c.js", "read()", Intent::Smart, &[("c.js", "read(){")]);
}

#[test]
fn script_jump_mixin_writes_and_reads_use_the_declaring_module_in_both_directions() {
    let helper = "src/shared.js";
    let page = "src/form.vue";
    let p = Project::new(&[
        (
            helper,
            "export default { data(){return {offset: 0}}, methods:{ load(){ this.save(this.caption); this.cancel() } }}",
        ),
        ("src/other.js", "export default {methods:{cancel() {}}}"),
        (
            page,
            "<script>import helper from './shared'; import actions from './other'; export default {mixins:[helper, actions], props:['caption'], mounted(){ this.offset = 2 }, methods:{save(v){return this.offset + v}}}</script>",
        ),
        (
            "src/sibling.vue",
            "<script>import api from './shared'; export default {mixins:[api], methods:{save() {}}}</script>",
        ),
        (
            "src/unused.vue",
            "<script>import helper from './shared'; export default {methods:{save() {}}}</script>",
        ),
        (
            "src/nested/other.vue",
            "<script>import helper from './shared'; export default {mixins:[helper],methods:{save() {}}}</script>",
        ),
        ("src/nested/shared.js", "export default {}"),
    ]);
    p.check(page, "offset = 2", Intent::Smart, &[(helper, "offset:")]);
    p.check(page, "offset +", Intent::Smart, &[(helper, "offset:")]);
    p.check(
        helper,
        "save(",
        Intent::Smart,
        &[(page, "save(v)"), ("src/sibling.vue", "save()")],
    );
    p.check(helper, "caption", Intent::Smart, &[(page, "caption'")]);
    p.check(
        helper,
        "cancel()",
        Intent::Smart,
        &[("src/other.js", "cancel()")],
    );
}

#[test]
fn script_jump_instance_references_cross_modules_and_exclude_other_classes() {
    let model = "model.ts";
    let p = Project::new(&[
        (
            model,
            "export class Note { label=''; constructor() {this.lines = []} get rows(){ return this.lines.length } }",
        ),
        (
            "list.js",
            "import {Note as Model} from './model'; const item = new Model(); item.lines.push(2); item.label;",
        ),
        (
            "page.vue",
            "<script setup>import {Note} from './model'; const page = new Note(); page.lines[0]; page.label;</script>",
        ),
        (
            "noise.ts",
            "class Note { lines = [] } const x = new Note(); x.lines;",
        ),
    ]);
    p.check(
        model,
        "lines =",
        Intent::Smart,
        &[
            (model, "lines.length"),
            ("list.js", "lines.push"),
            ("page.vue", "lines[0]"),
        ],
    );
    p.check(
        model,
        "label=",
        Intent::References,
        &[("list.js", "label;"), ("page.vue", "label;")],
    );
}

#[test]
fn script_jump_injected_services_and_explicit_stores_keep_their_receivers() {
    let p = Project::new(&[
        (
            "api.js",
            "import Framework from 'vue'; const api=Framework.prototype; api.$send();",
        ),
        ("service.js", "Vue.prototype.$send=function send(){}"),
        (
            "entry.js",
            "import registry from './state'; const current=registry; current.dispatch('cart/open'); current.commit('cart/reset');",
        ),
        (
            "entry.vue",
            "<script setup>import registry from './state'; registry.dispatch('cart/open')</script>",
        ),
        (
            "state.ts",
            "import {createStore} from 'vuex'; export default createStore({ modules:{cart:{actions:{open(){}}, mutations:{reset(){}}}} })",
        ),
        (
            "noise.js",
            "import Vuex from 'vuex'; export default new Vuex.Store({modules:{cart:{actions:{open(){}},mutations:{reset(){}}}}})",
        ),
        (
            "notStore.js",
            "const api={dispatch(s){}}; api.dispatch('cart/open')",
        ),
    ]);
    p.check(
        "api.js",
        "$send()",
        Intent::Smart,
        &[("service.js", "$send=")],
    );
    for file in ["entry.js", "entry.vue"] {
        p.check(file, "dispatch(", Intent::Smart, &[("state.ts", "open()")]);
    }
    p.check(
        "entry.js",
        "commit(",
        Intent::Smart,
        &[("state.ts", "reset()")],
    );
    p.check(
        "notStore.js",
        "dispatch(",
        Intent::Smart,
        &[("notStore.js", "dispatch(s)")],
    );
}

#[test]
fn script_jump_vue_field_local_shadow_and_unrelated_receiver_dont_conflict() {
    let page = "widget.vue";
    let p = Project::new(&[(
        page,
        "<script>export default {mounted(){const mode=2; this.mode=mode}, methods:{ read(){return this.mode} }}</script>",
    )]);
    p.check(page, "mode}", Intent::Smart, &[(page, "mode=mode")]);
    p.check(page, "mode}, methods", Intent::Smart, &[(page, "mode=2")]);
}

#[test]
fn script_jump_v10_refresh_updates_only_vue_mixin_edges() {
    let project = Project::new(&[
        (
            "page.vue",
            "<script>import reused from './m'; export default { mixins:[reused], methods:{run(){}} }</script>",
        ),
        (
            "m.js",
            "export default {methods:{dispatch(){ this.run() }}}",
        ),
        ("library.ts", "export const x = 1"),
    ]);
    let root = project.dir.path();
    let db = root.join(".git/nav.db");
    drop(project.index);
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch("DELETE FROM vue_import; PRAGMA user_version=10;")
        .unwrap();
    let mut index = SymbolIndex::open(&db).unwrap();
    let refresh = |index: &mut SymbolIndex| {
        index
            .refresh(root, &SearchOptions::default(), &AtomicBool::new(false))
            .unwrap()
            .indexed
    };
    assert_eq!(refresh(&mut index), 1);
    assert_eq!(refresh(&mut index), 0);
    let project = Project { index, ..project };
    project.check("m.js", "run()", Intent::Smart, &[("page.vue", "run()")]);
}
