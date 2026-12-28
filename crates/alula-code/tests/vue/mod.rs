use super::*;

#[test]
fn vue_setup_links_template_scripts_imports_and_child_props_without_a_server() {
    let page = "src/views/Page.vue";
    let child = "src/components/ChildCard.vue";
    let source = r#"<template>你好🙂<child-card :item-id="title" @click="saveItem">
  {{ formatLabel(title) }} {{ count }} {{ label }}
</child-card></template>
<script setup lang="ts">
import ChildCard from '@/components/ChildCard.vue'
import { display as formatLabel } from '../labels'
const title: string = formatLabel('测试')
const props = defineProps<{ label: string }>()
let count = 0
function saveItem() { count++; console.log(props.label) }
</script>
<style scoped>.foo { color: red }</style>"#
        .replace('\n', "\r\n");
    let p = Project::new(&[
        (page, &source),
        (
            child,
            "<template><b>{{ itemId }}</b></template>\n<script setup>defineProps({ itemId: String })</script>",
        ),
        (
            "src/labels.ts",
            "export { format as display } from './util'",
        ),
        (
            "src/util.ts",
            "export function format(value: string) { return value.trim() }",
        ),
        (
            "other.vue",
            "<script setup>const title = 'other'; function saveItem() {}</script>",
        ),
        ("wrong.ts", "export function formatLabel() {}"),
        (
            "src/main.ts",
            "import App from './views/Page.vue'\ncreateApp(App)",
        ),
    ]);
    for (needle, token) in [
        ("title\"", "title: string"),
        ("count }}", "count ="),
        ("count++", "count ="),
        ("label }}", "label: string"),
        ("label)", "label: string"),
        ("saveItem\"", "saveItem()"),
    ] {
        p.check(page, needle, Intent::Smart, &[(page, token)]);
    }
    p.check(page, "saveItem()", Intent::Smart, &[(page, "saveItem\"")]);
    p.check(
        page,
        "saveItem\"",
        Intent::Implementations,
        &[(page, "saveItem()")],
    );
    for name in [
        "child-card :",
        "card></template>",
        "ChildCard from",
        "ChildCard.vue",
    ] {
        p.check(page, name, Intent::Declaration, &[(child, "<template>")]);
    }
    p.check(
        page,
        "item-id",
        Intent::Declaration,
        &[(child, "itemId: String")],
    );
    for name in ["formatLabel(title)", "formatLabel('"] {
        p.check(
            page,
            name,
            Intent::Declaration,
            &[("src/util.ts", "format(")],
        );
    }
    p.check(
        "src/main.ts",
        "App)",
        Intent::Declaration,
        &[(page, "<template>")],
    );
    let id = SourceId::project(p.dir.path(), Path::new(page)).unwrap();
    let outline = outline_items(&id, source.clone(), &AtomicBool::new(false)).unwrap();
    for field in ["title", "saveItem", "label", "count"] {
        assert!(
            outline
                .iter()
                .any(|o| o.label.starts_with(field) && o.target.verify(&source)),
            "{outline:?}"
        );
        assert!(
            p.index
                .find(field, Some(SymbolKind::Definition), 20)
                .unwrap()
                .iter()
                .any(|s| s.path == Path::new(page))
        );
    }
}

#[test]
fn vue_options_link_instance_members_registration_aliases_and_setup_return() {
    let page = "panel.vue";
    let p = Project::new(&[
        (
            page,
            r#"<template>
  <info-row :name="userName" @click.stop="showInfo"/>
  <b>{{ summary }} {{ prefix }} {{ shortName }}</b>
</template>
<script>
import Row from './row'
import { normalize } from './util'
export default {
  components: { InfoRow: Row },
  props: ['prefix'],
  data() { return { userName: '中文' } },
  computed: { summary() { return this.prefix + this.userName } },
  methods: { showInfo() { return normalize(this.summary) } },
  setup() { const shortName = 'a'; return { shortName } }
}
</script>"#,
        ),
        ("row.vue", "<template>row</template>"),
        ("util.js", "export function normalize(v) { return v }"),
        (
            "noise.vue",
            "<script>export default { methods: { showInfo() {} } }</script>",
        ),
    ]);
    for (needle, def) in [
        ("showInfo\"", "showInfo()"),
        ("userName\"", "userName:"),
        ("userName }", "userName:"),
        ("summary }}", "summary()"),
        ("summary)", "summary()"),
        ("prefix }}", "prefix'"),
        ("prefix +", "prefix'"),
        ("shortName }}", "shortName ="),
    ] {
        p.check(page, needle, Intent::Smart, &[(page, def)]);
    }
    p.check(page, "showInfo()", Intent::Smart, &[(page, "showInfo\"")]);
    p.check(
        page,
        "info-row",
        Intent::Smart,
        &[("row.vue", "<template>")],
    );
    p.check(
        page,
        "normalize(this",
        Intent::Smart,
        &[("util.js", "normalize(")],
    );
}

#[test]
fn vue_template_scope_and_invalid_targets_never_fall_through_to_unrelated_files() {
    let text = r#"<template>
  <li v-for="(item, i) in items" :key="i">{{ item.name }}</li>
  <span>{{ item }} {{ missing }}</span><UnknownCard />
</template>
<script setup>
import UnknownCard from '../../outside.vue'
const items = []
const item = 123
function local(item) { return item + 1 }
</script>"#;
    let p = Project::new(&[
        ("list.vue", text),
        ("noise.vue", "<script setup>const missing = 1</script>"),
        ("other.ts", "export function missing() {}"),
    ]);
    for (name, dest) in [
        ("item.name", "item, i"),
        ("i\"", "i) in"),
        ("items\"", "items ="),
        ("item }}", "item ="),
        ("item +", "item)"),
    ] {
        p.check("list.vue", name, Intent::Declaration, &[("list.vue", dest)]);
    }
    for name in ["missing }}", "UnknownCard /"] {
        p.check("list.vue", name, Intent::Declaration, &[]);
    }
}

#[test]
fn vue_syntax_tracks_utf8_directives_script_and_each_style_in_both_diff_snapshots() {
    let path = Path::new("test.VUE");
    let text = r#"<!-- <script>let fake</script> -->
<template>你好<b :title="message" @click="save(42)">{{ message }}</b></template>
<script lang='ts' setup>const message: string = 'ok'; function save(n: number) { return n }</script>
<style scoped>.card { color: #123456; }</style><style>.box { width: 10px }</style>"#;
    let tokens = highlight(path, text).unwrap();
    assert!(
        tokens
            .windows(2)
            .all(|w| w[0].range.end <= w[1].range.start)
    );
    for (needle, spelling, kind) in [
        ("template>", "template", "tag"),
        (":title", ":title", "attribute"),
        ("message\"", "message", "variable"),
        ("save(42)", "save", "function"),
        ("42)", "42", "number"),
        ("message }}", "message", "variable"),
        ("const message", "const", "keyword"),
        ("'ok'", "'ok'", "string"),
        ("return n", "return", "keyword"),
        ("n }", "n", "variable.special"),
        ("color:", "color", "property"),
        ("width:", "width", "property"),
    ] {
        let start = text.find(needle).unwrap();
        assert!(
            tokens
                .iter()
                .any(|t| t.range == (start..start + spelling.len()) && t.kind == kind),
            "{spelling} {kind}: {tokens:?}"
        );
    }
    let cancel = &AtomicBool::new(false);
    let symbols = document_symbols(path, text, cancel).unwrap();
    assert!(
        !symbols
            .iter()
            .any(|s| matches!(s.name.as_str(), "fake" | "color" | "card"))
    );
    let old = "<script>export default { methods: { save() { return true } } }</script>";
    let diff = highlighted_diff(path, old, text, cancel).unwrap();
    for side in [true, false] {
        assert!(
            diff.iter()
                .filter_map(|r| if side { r.old.as_ref() } else { r.new.as_ref() })
                .any(|line| line
                    .highlights
                    .iter()
                    .any(|h| h.kind == "keyword" && &line.text[h.range.clone()] == "return"))
        );
    }
    assert!(document_symbols(path, text, &AtomicBool::new(true)).is_err());
}

#[test]
fn vue_typed_props_async_components_and_scoped_aliases() {
    let page = "src/home.vue";
    let p = Project::new(&[
        (
            page,
            r#"<script lang="ts">export const version = 1</script>
<template>
  <LazyPanel :subtitle="subtitle" />
  <p v-for="row in row.children">{{ row.name }}</p>
  <section v-pre>{{ ignored }}</section>
  <em>{{ count + version }}</em>
</template>
<script setup lang="ts">
interface Props { subtitle?: string; count: number }
const input = withDefaults(defineProps<Props>(), { count: 1 })
const LazyPanel = defineAsyncComponent(() => import('./Panel.vue'))
const row = { children: [] }
const value = input.subtitle
</script>"#,
        ),
        ("src/Panel.vue", "<template><i /></template>"),
        (
            "src/list.vue",
            "<template><lazy-row/></template><script>export default { components: { LazyRow: () => import('./Panel.vue') } }</script>",
        ),
    ]);
    for (name, dest) in [
        ("subtitle\"", "subtitle?"),
        ("subtitle\n", "subtitle?"),
        ("count +", "count: number"),
        ("row.name", "row in"),
        ("row.children", "row ="),
        ("version }}", "version ="),
    ] {
        p.check(page, name, Intent::Declaration, &[(page, dest)]);
    }
    p.check(
        page,
        "LazyPanel :",
        Intent::Declaration,
        &[("src/Panel.vue", "<template>")],
    );
    p.check(
        "src/list.vue",
        "lazy-row",
        Intent::Smart,
        &[("src/Panel.vue", "<template>")],
    );
    p.check(page, "count +", Intent::Implementations, &[]);
    assert!(p.index.find("ignored", None, 20).unwrap().is_empty());
}

#[test]
fn vue_direct_import_reverse_references_require_a_matching_export_and_path() {
    let p = Project::new(&[
        (
            "src/text.ts",
            "export function displayName(value: string) {return value}",
        ),
        ("src/other.ts", "export function displayName() {}"),
        (
            "src/user.vue",
            "<template>{{ label(name) }}</template>\n<script setup>import { displayName as label } from './text'\nconst name = label('demo')</script>",
        ),
        (
            "src/wrong.vue",
            "<script setup>import { displayName } from './other'; displayName()</script>",
        ),
        (
            "src/local.vue",
            "<script setup>function displayName() {} displayName()</script>",
        ),
    ]);
    p.check(
        "src/text.ts",
        "displayName",
        Intent::Smart,
        &[
            ("src/user.vue", "label(name)"),
            ("src/user.vue", "label('demo')"),
        ],
    );
}

#[test]
fn vue_partial_edits_preserve_utf8_ranges_and_ignore_non_code() {
    let path = Path::new("page.vue");
    let text = "<template>🙂<div v-if=\"a && b\">{{ a > b ? a : b }}</div><!-- {{ nope }} --></template>\n<script setup>const a = 1; const b = 2</script>\n<style scoped>.box { color: red; }</style>";
    for (end, _) in text.char_indices() {
        let draft = &text[..end];
        let spans = highlight(path, draft).unwrap();
        assert!(spans.iter().all(|s| draft.get(s.range.clone()).is_some()));
        document_symbols(path, draft, &AtomicBool::new(false)).unwrap();
    }
    let names = document_symbols(path, text, &AtomicBool::new(false)).unwrap();
    assert!(!names.iter().any(|s| s.name == "nope"));
    assert_eq!(
        names.iter().filter(|s| s.name == "a").count(),
        4,
        "{names:?}"
    );
}

#[test]
fn vue_routes_and_imported_names_follow_explicit_module_sources() {
    let text = r#"<template>
  <profileCard v-for="user in users" :user="user" @change="update(user)" />
</template>
<script setup>
import profileCard from './widgets'
import { save as update } from './service'
const users = []
</script>"#;
    let p = Project::new(&[
        (
            "src/index.js",
            "import Profile from './Profile.vue'\nexport default [{ component: () => import('@/views/List.vue') }]",
        ),
        ("src/views/List.vue", text),
        (
            "src/views/widgets.ts",
            "export { default } from '../Profile.vue'",
        ),
        ("src/views/service.js", "export function save() {}"),
        ("src/Profile.vue", "<template><div/></template>"),
    ]);
    p.check(
        "src/views/List.vue",
        "save as",
        Intent::Declaration,
        &[("src/views/service.js", "save()")],
    );
    p.check(
        "src/views/List.vue",
        "profileCard v-for",
        Intent::Smart,
        &[("src/Profile.vue", "<template>")],
    );
    p.check(
        "src/index.js",
        "Profile.vue",
        Intent::Smart,
        &[("src/Profile.vue", "<template>")],
    );
    p.check(
        "src/index.js",
        "List.vue",
        Intent::Smart,
        &[("src/views/List.vue", "<template>")],
    );
}

#[test]
fn vue_jsx_and_slot_bindings_stay_local_and_stale_vue_references_are_rejected() {
    let page = "src/row.vue";
    let src = r#"<template>
  <table-box #default="{ row }">{{ row.title }}</table-box>
  <span>{{ row }}</span>
</template>
<script setup lang="tsx">
import { renderLabel } from './labels'
const row = 'other'
const renderRow = (value: string) => <span>{renderLabel(value)}</span>
</script>"#;
    let p = Project::new(&[
        (page, src),
        (
            "src/labels.ts",
            "export function renderLabel(text: string) {return text}",
        ),
    ]);
    p.check(page, "row.title", Intent::Declaration, &[(page, "row }")]);
    p.check(page, "row }}", Intent::Declaration, &[(page, "row =")]);
    p.check(
        page,
        "renderLabel(value",
        Intent::Smart,
        &[("src/labels.ts", "renderLabel(text")],
    );
    let target = SourceId::project(p.dir.path(), Path::new("src/labels.ts")).unwrap();
    let body = target.read(1024).unwrap();
    let cancel = AtomicBool::new(false);
    let query = || Query {
        source: &target,
        text: &body,
        offset: body.find("renderLabel").unwrap(),
        intent: Intent::References,
        cancel: &cancel,
    };
    let before = resolve(Some(&p.index), query()).unwrap();
    assert_eq!(before.targets.len(), 1);
    let changed = format!("\n{src}");
    fs::write(p.dir.path().join(page), &changed).unwrap();
    assert!(!before.targets[0].verify(&changed));
    let after = resolve(Some(&p.index), query()).unwrap();
    assert!(after.targets.is_empty() && after.truncated);
}

#[test]
fn vue_loop_scope_includes_earlier_attributes_and_keeps_sibling_instances_separate() {
    let file = "table.vue";
    let page = r#"<template>
  <li :key="item.id" v-for="item in items">{{ item.title }}</li>
  <section v-for="item in others">{{ item.label }}</section>
  <button @click="pick(item)">{{ item }}</button>
</template>
<script setup>
const items = [], others = []
const item = 0
function pick(value) { return value }
</script>"#;
    let p = Project::new(&[(file, page)]);
    p.check(
        file,
        "item.id",
        Intent::Declaration,
        &[(file, "item in items")],
    );
    p.check(
        file,
        "item in items",
        Intent::References,
        &[(file, "item.id"), (file, "item.title")],
    );
    p.check(
        file,
        "item.label",
        Intent::Declaration,
        &[(file, "item in others")],
    );
    p.check(file, "item)", Intent::Declaration, &[(file, "item =")]);
    let folds = foldable_blocks(Path::new(file), page, &AtomicBool::new(false)).unwrap();
    assert_eq!(folds.get(&0), Some(&5));
    assert_eq!(folds.get(&5), Some(&10));
}

#[test]
fn vue_plugin_installations_resolve_the_registered_object_and_only_its_members() {
    let page = "src/Page.vue";
    let plugin = "src/plugins/modal.js";
    let p = Project::new(&[
        (
            page,
            r#"<template>中文🙂<button @click="$dialog()">{{ $busy.close() }}</button></template>
<script>
export default { methods: {
  run() { return new Promise(done => {
    this.$busy.close()
    this.$dialog({ done })
    this.$busy.open()
    this.$busy.unrelated()
    this.$missing()
  }) }
} }
</script>"#,
        ),
        (
            plugin,
            r#"const busy = (() => {
  const inner = { close() {}, unrelated() {} }
  return { open: () => {}, close () { inner.close() } }
})()
export default { install(Vue) {
  Vue.prototype.$busy = busy
  Vue.prototype.$dialog = function (opts) { return opts }
} }"#,
        ),
        (
            "src/other.js",
            r#"// Vue.prototype.$missing = function () {}
const text = 'Vue.prototype.$dialog = () => {}'
Other.prototype.$missing = function () {}
Other.prototype.$busy = { unrelated() {} }"#,
        ),
        (
            "src/other.vue",
            "<script>export default { methods: { $missing() {}, close() {} } }</script>",
        ),
    ]);
    for (usage, token) in [
        ("$dialog({", "$dialog ="),
        ("$dialog()", "$dialog ="),
        ("$busy.close", "$busy ="),
        ("close()", "close ()"),
        ("close() }}", "close ()"),
        ("open()", "open:"),
    ] {
        p.check(page, usage, Intent::Smart, &[(plugin, token)]);
    }
    p.check(
        page,
        "$dialog({",
        Intent::Implementations,
        &[(plugin, "$dialog =")],
    );
    p.check(page, "$missing()", Intent::Smart, &[]);
    p.check(page, "unrelated()", Intent::Smart, &[]);
    p.check(
        plugin,
        "$dialog =",
        Intent::Smart,
        &[(page, "$dialog()"), (page, "$dialog({")],
    );
}

#[test]
fn vue_plugin_functions_and_services_follow_import_aliases_across_modules() {
    let page = "src/views/Panel.vue";
    let p = Project::new(&[
        (
            page,
            r#"<template><b>{{ $report() }} {{ $stats.preview() }}</b></template>
<script lang="ts">
export default defineComponent({ methods: {
  go() { this.$report(); this.$stats?.preview(); this.$prompt() }
} })
</script>"#,
        ),
        (
            "src/bootstrap.ts",
            r#"import { record as send } from '@/events'
import stats from './stats'
app.config.globalProperties.$report = send
app.config.globalProperties.$stats = stats
app.config.globalProperties['$prompt'] = () => true"#,
        ),
        (
            "src/events/index.ts",
            "export { log as record } from './lib'",
        ),
        ("src/events/lib.ts", "export function log() {}"),
        (
            "src/stats.js",
            "export async function preview() {}\nexport default { preview }",
        ),
        ("src/noise.js", "export function preview() {}"),
    ]);
    for name in ["$report()", "$report() }}"] {
        p.check(page, name, Intent::Smart, &[("src/events/lib.ts", "log()")]);
    }
    for name in ["preview()", "preview() }}"] {
        p.check(page, name, Intent::Smart, &[("src/stats.js", "preview()")]);
    }
    p.check(
        page,
        "$prompt()",
        Intent::Smart,
        &[("src/bootstrap.ts", "$prompt'")],
    );
}

#[test]
fn vue_plugin_mixins_prefer_component_then_explicit_mixins_then_global_registrations() {
    let page = "card.vue";
    let p = Project::new(&[
        (
            page,
            r#"<template>{{ globalLabel }} {{ format() }} {{ saved() }}</template>
<script>
import common from './common'
export default {
  mixins: [common],
  methods: { saved() {}, run() { this.saved(); this.format(); this.dispatch() } },
}
</script>"#,
        ),
        (
            "common.js",
            "export default { methods: { format() {}, saved() {} } }",
        ),
        (
            "plugin.js",
            r#"Vue.mixin({ computed: { globalLabel() {return 1} },
  methods: { dispatch: send, format() {}, saved() {} }
})
function send() {}"#,
        ),
        ("random.js", "store.mixin({ methods: { dispatch() {} } })"),
    ]);
    for name in ["saved() }}", "saved();"] {
        p.check(page, name, Intent::Smart, &[(page, "saved() {}")]);
    }
    for name in ["format() }}", "format();"] {
        p.check(page, name, Intent::Smart, &[("common.js", "format()")]);
    }
    p.check(
        page,
        "dispatch()",
        Intent::Smart,
        &[("plugin.js", "send()")],
    );
    p.check(
        page,
        "globalLabel",
        Intent::Smart,
        &[("plugin.js", "globalLabel()")],
    );
}

#[test]
fn vue_plugin_multiple_installers_and_stale_index_preserve_file_identity() {
    let page = "index.vue";
    let text = "<script>export default { mounted() { this.client.refresh(); this.client.clear() } }</script>";
    let a = "alpha.js";
    let b = "beta.ts";
    let p = Project::new(&[
        (page, text),
        (
            a,
            r#"class Store {
  static create() {
    if (!this.cache) this.cache = (() => ({ refresh() {}, clear() {} }))()
    return this.cache
  }
}
Vue.prototype.client = Store.create()"#,
        ),
        (
            b,
            "const refresh = () => {}\nconst api = { refresh }\nVue.prototype.client = api",
        ),
    ]);
    p.check(
        page,
        "refresh()",
        Intent::Smart,
        &[(a, "refresh()"), (b, "refresh =")],
    );
    p.check(page, "clear()", Intent::Smart, &[(a, "clear()")]);
    let id = SourceId::project(p.dir.path(), Path::new(page)).unwrap();
    let cancel = AtomicBool::new(false);
    let call = || {
        resolve(
            Some(&p.index),
            Query {
                source: &id,
                text,
                offset: text.find("clear()").unwrap(),
                intent: Intent::Smart,
                cancel: &cancel,
            },
        )
        .unwrap()
    };
    let before = call();
    assert_eq!(before.targets.len(), 1);
    let changed = "Vue.prototype.client = { other() {} }";
    fs::write(p.dir.path().join(a), changed).unwrap();
    assert!(!before.targets[0].verify(changed));
    let after = call();
    assert!(after.truncated && after.targets.is_empty());
}

#[test]
fn vue_plugin_static_child_refs_use_registered_components_and_public_methods_only() {
    let p = Project::new(&[
        (
            "src/form.vue",
            r#"<template>
  <edit-row ref="form" />
  <EditPopup ref="dialog" />
  <button @click="$refs.form.validate()" />
</template>
<script>
import Row from '@/Row.vue'
import EditPopup from './Popup.vue'
export default {
  components: { EditRow: Row, EditPopup },
  methods: {
    validate() {},
    run() {
      this.$refs.form?.validate()
      this.$refs?.dialog.open()
      this.$refs.dialog.hidden()
      this.$refs.unknown.validate()
    }
  }
}
</script>"#,
        ),
        (
            "src/Row.vue",
            "<script>export default { methods: { validate() {} } }</script>",
        ),
        (
            "src/Popup.vue",
            "<script setup>function show() {}\nfunction hidden() {}\ndefineExpose({ open: show })</script>",
        ),
        (
            "src/noise.vue",
            "<script>export default { methods: { validate() {}, open() {} } }</script>",
        ),
    ]);
    p.check(
        "src/form.vue",
        "validate()\"",
        Intent::Smart,
        &[("src/Row.vue", "validate()")],
    );
    p.check(
        "src/form.vue",
        "validate()\n      this.$refs?",
        Intent::Smart,
        &[("src/Row.vue", "validate()")],
    );
    p.check(
        "src/form.vue",
        "open()",
        Intent::Smart,
        &[("src/Popup.vue", "show()")],
    );
    p.check("src/form.vue", "hidden()", Intent::Smart, &[]);
    p.check("src/form.vue", "validate()\n    }", Intent::Smart, &[]);
}

#[test]
fn vue_plugin_aliases_bracket_access_and_local_objects_preserve_receivers() {
    let page = "panel.vue";
    let p = Project::new(&[
        (
            page,
            r#"<script>
import service from './service'
export default { methods: {
  run() {
    const local = { reset() {} }
    const vm = this
    vm.$toast()
    this['$overlay'].reset()
    this.$overlay['reset']()
    service.reset()
    local.reset()
    this.$props.$toast()
  },
  other(vm) { vm.$toast(123) }
} }
</script>"#,
        ),
        (
            "plugin.js",
            r#"import Framework from 'vue'
Object.assign(Framework.prototype, {
  $overlay: { reset() {} },
  $toast: () => true
})"#,
        ),
        ("service.js", "export default { reset() {} }"),
    ]);
    p.check(
        page,
        "$toast()\n    this[",
        Intent::Smart,
        &[("plugin.js", "$toast:")],
    );
    p.check(
        page,
        "reset()\n    this.$overlay",
        Intent::Smart,
        &[("plugin.js", "reset()")],
    );
    p.check(page, "reset']", Intent::Smart, &[("plugin.js", "reset()")]);
    p.check(
        page,
        "reset()\n    local",
        Intent::Smart,
        &[("service.js", "reset()")],
    );
    p.check(
        page,
        "reset()\n    this.$props",
        Intent::Smart,
        &[(page, "reset() {}")],
    );
    p.check(page, "$toast(123)", Intent::Smart, &[]);
    p.check(page, "$toast()\n  },", Intent::Smart, &[]);
}

#[test]
fn vue_plugin_index_does_not_let_common_prototype_uses_hide_a_registration() {
    let noise = "Array.prototype.map.call(items, cb)\n".repeat(2100);
    let p = Project::new(&[
        ("a-vendor.js", &noise),
        (
            "view.vue",
            "<script>export default { mounted() { this.$notify() } }</script>",
        ),
        ("z-install.js", "Vue.prototype.$notify = () => {}"),
    ]);
    p.check(
        "view.vue",
        "$notify()",
        Intent::Smart,
        &[("z-install.js", "$notify =")],
    );
}

#[test]
fn vue_calls_in_jsx_options_callbacks_and_assigned_members_keep_their_context() {
    let page = "view.vue";
    let p = Project::new(&[
        (
            page,
            r#"<template><button @click="startNow">开始</button></template>
<script>
import Widget from './Widget.vue'
export default {
  components: { Widget },
  inject: ['refresh'],
  mounted() {
    this.dispose = attach()
    this.startNow()
    this.refresh()
    this.$refs.editBox.submit()
    this.$refs.inlineBox.submit()
    const vm = this
    vm.$queue.flush()
    return (owner => () => owner.startNow())(this)
  },
  methods: {
    startNow() {
      return { content: (
        <div class="modal">
          <Widget ref="inlineBox" />
          {this.format('a' /* 中文 */) + this.format('b')}
        </div>
      ) }
    },
    format(value) {return value},
    destroy() { this.dispose() }
  },
  render() { return <Widget ref="editBox" /> }
}
</script>"#,
        ),
        (
            "Widget.vue",
            "<script>export default { methods: { submit() {} } }</script>",
        ),
        ("install.js", "Vue.prototype.$queue = { flush() {} }"),
    ]);
    for (usage, decl) in [
        ("startNow\"", "startNow() {"),
        ("startNow()\n", "startNow() {"),
        ("startNow())", "startNow() {"),
        ("format('b'", "format(value)"),
        ("dispose()", "dispose ="),
        ("refresh()", "refresh'"),
    ] {
        p.check(page, usage, Intent::Smart, &[(page, decl)]);
    }
    for usage in ["submit()\n    this.", "submit()\n    const"] {
        p.check(page, usage, Intent::Smart, &[("Widget.vue", "submit()")]);
    }
    p.check(page, "flush()", Intent::Smart, &[("install.js", "flush()")]);
}

#[test]
fn vue_calls_follow_imported_mixin_factories_spreads_and_namespace_objects() {
    let page = "src/pages/Panel.vue";
    let p = Project::new(&[
        (
            page,
            r#"<template><button @click="goBack" />{{ formatLabel() }}</template>
<script>
import routeMixin from '@/route'
import { makeTools } from '../tools'
import * as service from '../api'
import shared from '../shared'
export default {
  mixins: [routeMixin, makeTools('sample')],
  methods: {
    ...shared,
    run() {
      this.goBack()
      this.reloadData()
      this.formatLabel()
      service.fetchData()
      service.notExported()
      this.notHere()
    }
  }
}
</script>"#,
        ),
        (
            "src/route.js",
            "import { makeRoute as create } from './factory'; export default create('/list')",
        ),
        (
            "src/factory.js",
            "export const makeRoute = path => ({ methods: { goBack() {} } })",
        ),
        (
            "src/tools.js",
            "export default 1; export function makeTools(prefix) { return { methods: { reloadData() {} } } }",
        ),
        ("src/shared.js", "export default { formatLabel() {} }"),
        (
            "src/api/index.ts",
            "export { read as fetchData } from './client'; function notExported() {}",
        ),
        ("src/api/client.ts", "export function read() {}"),
        ("src/noise.ts", "export function notHere() {}"),
    ]);
    for (use_site, target, name) in [
        ("goBack\"", "src/factory.js", "goBack()"),
        ("goBack()", "src/factory.js", "goBack()"),
        ("reloadData()", "src/tools.js", "reloadData()"),
        ("formatLabel() }}", "src/shared.js", "formatLabel()"),
        ("formatLabel()\n", "src/shared.js", "formatLabel()"),
        ("fetchData()", "src/api/client.ts", "read()"),
    ] {
        p.check(page, use_site, Intent::Smart, &[(target, name)]);
    }
    p.check(page, "notExported()", Intent::Smart, &[]);
    p.check(page, "notHere()", Intent::Smart, &[]);
}

#[test]
fn vue_calls_composables_pinia_stores_and_setup_refs_resolve_public_actions() {
    let page = "src/Panel.vue";
    let p = Project::new(&[
        (
            page,
            r#"<template><ChildEditor ref="editor" @click="persist" />{{ catalog.display() }}</template>
<script setup lang="ts">
import ChildEditor from './ChildEditor.vue'
import { useApi } from './api'
import { useCatalog, useProfile } from './stores'
const editor = ref(null)
const api = useApi()
const { save: persist } = useApi()
const catalog = useCatalog()
const profile = useProfile()
async function run() {
  await api.save()
  await persist()
  await catalog.display()
  await profile.load()
  editor.value?.reset()
  editor.value?.hidden()
}
</script>"#,
        ),
        (
            "src/ChildEditor.vue",
            "<script setup>function reset() {}\nfunction hidden() {}\ndefineExpose({ reset })</script>",
        ),
        (
            "src/api.ts",
            "export function useApi() { const save = async () => 1; return { save } }",
        ),
        (
            "src/stores.ts",
            "import { defineStore } from 'pinia'\nexport const useCatalog = defineStore('catalog', { actions: { display() {} } })\nexport const useProfile = defineStore('profile', () => { function load() {} return { load } })",
        ),
    ]);
    for (usage, file, target) in [
        ("save()", "src/api.ts", "save ="),
        ("persist()", "src/api.ts", "save ="),
        ("persist\"", "src/api.ts", "save ="),
        ("display()", "src/stores.ts", "display()"),
        ("display() }}", "src/stores.ts", "display()"),
        ("load()", "src/stores.ts", "load()"),
        ("reset()", "src/ChildEditor.vue", "reset()"),
    ] {
        p.check(page, usage, Intent::Smart, &[(file, target)]);
    }
    p.check(page, "hidden()", Intent::Smart, &[]);
}

#[test]
fn vue_calls_vuex_maps_and_literal_dispatches_follow_registered_namespaces() {
    let page = "src/views/Editor.vue";
    let p = Project::new(&[
        (
            page,
            r#"<template><button @click="send" />{{ total }} {{ size }}</template>
<script>
import { mapActions as bind, mapMutations, mapState, mapGetters } from 'vuex'
const ns = 'cart'
export default {
  computed: { ...mapState(ns, ['total']), ...mapGetters('cart', { size: 'count' }) },
  methods: {
    ...bind(ns, { send: 'save' }),
    ...mapMutations('cart', ['RESET']),
    submit() {
      this.send()
      this.RESET()
      this.$store.dispatch('cart/save')
      this.$store.commit('cart/RESET')
      this.$store.commit('other/RESET')
      this.$store.dispatch('unknown/save')
    }
  }
}
</script>"#,
        ),
        (
            "src/store/index.js",
            "import Vuex from 'vuex'\nimport basket from '../basket'\nimport other from './other'\nexport default new Vuex.Store({ modules: { cart: basket, other } })",
        ),
        (
            "src/basket/index.js",
            "import * as actions from './actions'\nimport mutations from './changes'\nexport default {namespaced:true,state:()=>({total:0}),getters:{count: s=>s.total},actions,mutations}",
        ),
        (
            "src/basket/actions.js",
            "export { persist as save } from './service'",
        ),
        (
            "src/basket/service.js",
            "export async function persist(ctx) {}",
        ),
        (
            "src/basket/changes.js",
            "export default { RESET(state) {} }",
        ),
        (
            "src/store/other.js",
            "const mutations = { RESET(state) {} }; export default { namespaced:true, mutations }",
        ),
        (
            "src/decoy.js",
            "export const actions = { save() {} }; export const RESET = 1",
        ),
    ]);
    for (usage, file, target) in [
        ("send\"", "src/basket/service.js", "persist("),
        ("send()", "src/basket/service.js", "persist("),
        ("save' }", "src/basket/service.js", "persist("),
        ("dispatch('cart", "src/basket/service.js", "persist("),
        ("cart/save", "src/basket/service.js", "persist("),
        ("RESET()", "src/basket/changes.js", "RESET("),
        ("commit('cart", "src/basket/changes.js", "RESET("),
        ("cart/RESET", "src/basket/changes.js", "RESET("),
        ("other/RESET", "src/store/other.js", "RESET("),
        ("total }}", "src/basket/index.js", "total:"),
        ("size }}", "src/basket/index.js", "count:"),
    ] {
        p.check(page, usage, Intent::Smart, &[(file, target)]);
    }
    p.check(page, "unknown/save", Intent::Smart, &[]);
}

#[test]
fn vue_calls_emit_and_parent_resolve_actual_imports_with_aliases_and_event_names() {
    let child = "src/entries/Line.vue";
    let page = "src/Page.vue";
    let p = Project::new(&[
        (
            child,
            r#"<template><button @click="$emit('saveRow')"/></template>
<script>export default { methods: { fire() { this.$emit('saveRow', 1); this.$parent.recount(); this.$emit('change') } } }</script>"#,
        ),
        (
            page,
            r#"<template><item-line @save-row.stop="onSave" @select="handler => handler(1)" /></template>
<script>
import Entry from '@/entries/Line'
export default { components: { ItemLine: Entry }, methods: { onSave() {}, recount() {} } }
</script>"#,
        ),
        (
            "src/Other.vue",
            "<template><item-line @save-row=\"onSave\"/></template><script setup>import ItemLine from './other/Line.vue'; function onSave() {}</script>",
        ),
        ("src/other/Line.vue", "<template>other</template>"),
        (
            "src/unused.vue",
            "<template><div @change=\"onSave\"/></template><script setup>import Entry from './entries/Line.vue';function onSave() {}</script>",
        ),
    ]);
    for site in ["$emit('saveRow',", "saveRow',", "$emit('saveRow')"] {
        p.check(child, site, Intent::Smart, &[(page, "onSave()")]);
    }
    p.check(child, "recount()", Intent::Smart, &[(page, "recount()")]);
    p.check(child, "change'", Intent::Smart, &[]);
    p.check(page, "handler(1)", Intent::Smart, &[(page, "handler =>")]);
    p.check(
        page,
        "save-row.stop",
        Intent::Smart,
        &[(child, "saveRow')"), (child, "saveRow',")],
    );
    let id = SourceId::project(p.dir.path(), Path::new(child)).unwrap();
    let body = id.read(4096).unwrap();
    let cancel = AtomicBool::new(false);
    let query = || {
        resolve(
            Some(&p.index),
            Query {
                source: &id,
                text: &body,
                offset: body.find("saveRow").unwrap(),
                intent: Intent::Smart,
                cancel: &cancel,
            },
        )
        .unwrap()
    };
    let before = query();
    assert_eq!(before.targets.len(), 1);
    fs::write(p.dir.path().join(page), "<template/>").unwrap();
    let stale = query();
    assert!(stale.truncated && stale.targets.is_empty());
}

#[test]
fn vue_calls_computed_callbacks_mixin_assignments_and_child_methods_are_scoped() {
    let page = "Page.vue";
    let p = Project::new(&[
        (
            page,
            r#"<template><box-item ref="box" @click="button.action" /></template>
<script>
import BoxItem from './Box.vue'
import mix from './mix'
export default {
  components:{ BoxItem }, mixins:[mix],
  computed: { button(){return { action: () => 1 }} },
  methods:{ stop() { this.cancel(); this.$refs.box.run(); this.$refs.box.$refs.sub.reset() } }
}
</script>"#,
        ),
        (
            "Box.vue",
            "<template><sub-row ref=\"sub\"/></template><script>import mix from './mix';import SubRow from './Sub.vue';export default {components:{SubRow},mixins:[mix]}</script>",
        ),
        (
            "Sub.vue",
            "<script setup>function reset(){}; defineExpose({reset})</script>",
        ),
        (
            "mix.js",
            "export default { mounted() { this.cancel = createJob() }, methods: { run() {} } }",
        ),
    ]);
    p.check(page, "action\"", Intent::Smart, &[(page, "action:")]);
    p.check(page, "cancel()", Intent::Smart, &[("mix.js", "cancel =")]);
    p.check(page, "run()", Intent::Smart, &[("mix.js", "run()")]);
    p.check(page, "reset()", Intent::Smart, &[("Sub.vue", "reset()")]);
}

#[test]
fn vue_calls_method_aliases_classes_and_local_spread_overrides_prefer_real_bodies() {
    let p = Project::new(&[
        (
            "Panel.vue",
            r#"<template><button @click="submit" /></template>
<script>
import { save as submit } from './api'
import { Worker } from './worker'
const helper = new Worker()
function validate() {}
const more = { reset() {} }
export default {
  methods: { submit, verify: validate, ...more, reset() { return 1 },
    run() { this.verify(); this.reset(); helper.load(); helper.missing() }
  }
}
</script>"#,
        ),
        ("api.ts", "export function save() {}"),
        ("worker.ts", "export class Worker { load() {} }"),
        (
            "Class.vue",
            r#"<template><button @click="activate" /></template>
<script lang="ts">
import Vue from 'vue'
export default class Card extends Vue {
  activate() { this.refresh() }
  refresh() {}
}
</script>"#,
        ),
        ("noise.js", "export function missing() {}"),
    ]);
    p.check(
        "Panel.vue",
        "submit\"",
        Intent::Smart,
        &[("api.ts", "save()")],
    );
    p.check(
        "Panel.vue",
        "verify()",
        Intent::Smart,
        &[("Panel.vue", "validate()")],
    );
    p.check(
        "Panel.vue",
        "reset();",
        Intent::Smart,
        &[("Panel.vue", "reset() { return")],
    );
    p.check(
        "Panel.vue",
        "load()",
        Intent::Smart,
        &[("worker.ts", "load()")],
    );
    p.check("Panel.vue", "missing()", Intent::Smart, &[]);
    p.check(
        "Class.vue",
        "activate\"",
        Intent::Smart,
        &[("Class.vue", "activate()")],
    );
    p.check(
        "Class.vue",
        "refresh() }",
        Intent::Smart,
        &[("Class.vue", "refresh() {}")],
    );
}

#[test]
fn vue_calls_store_aliases_emits_and_namespaces_keep_incompatible_targets_out() {
    let p = Project::new(&[
        (
            "main.ts",
            "import State from 'vuex'; export default new State.Store({ actions: { submit(){} } })",
        ),
        (
            "panel.vue",
            "<script>export default { mounted(){ const vm=this; vm.$store.dispatch('submit'); } }</script>",
        ),
        (
            "other.vue",
            "<script>function call(vm) { vm.$store.dispatch('submit') }</script>",
        ),
        (
            "child.vue",
            "<script setup>const fire = defineEmits(['submit']); fire('submit')</script>",
        ),
        (
            "Parent.vue",
            "<template><Child @submit=\"confirm\"/></template><script setup>import Child from './child.vue'; function confirm() {}</script>",
        ),
    ]);
    p.check(
        "panel.vue",
        "dispatch(",
        Intent::Smart,
        &[("main.ts", "submit()")],
    );
    p.check("other.vue", "dispatch(", Intent::Smart, &[]);
    p.check(
        "child.vue",
        "submit'",
        Intent::Smart,
        &[("Parent.vue", "confirm()")],
    );
    p.check(
        "Parent.vue",
        "submit=",
        Intent::Smart,
        &[("child.vue", "submit')")],
    );
}

#[test]
fn vue_calls_index_upgrade_refreshes_ecma_and_vue_once_and_removes_old_import_edges() {
    let p = Project::new(&[
        (
            "app.vue",
            "<template><Line @ready=\"show\"/></template><script setup>import Line from './Line.vue'; function show() {}</script>",
        ),
        (
            "Line.vue",
            "<script>export default { mounted(){ this.$emit('ready') } }</script>",
        ),
        (
            "store.js",
            "import { createStore } from 'vuex'; export default createStore({})",
        ),
        ("other.ts", "export const other=0"),
        ("other.go", "package sample\nfunc Keep() {}"),
    ]);
    let root = p.dir.path();
    let path = root.join(".git/nav.db");
    drop(p.index);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TABLE vue_import; PRAGMA user_version=9;")
        .unwrap();
    assert!(open_index(&path, root).is_err());
    let mut index = SymbolIndex::open(&path).unwrap();
    let cancel = AtomicBool::new(false);
    let refresh = |db: &mut SymbolIndex| {
        db.refresh(root, &SearchOptions::default(), &cancel)
            .unwrap()
            .indexed
    };
    assert_eq!(refresh(&mut index), 4);
    assert_eq!(refresh(&mut index), 0);
    let id = SourceId::project(root, Path::new("Line.vue")).unwrap();
    let text = id.read(1024).unwrap();
    let hits = |db: &SymbolIndex| {
        resolve(
            Some(db),
            Query {
                source: &id,
                text: &text,
                offset: text.find("$emit").unwrap(),
                intent: Intent::Smart,
                cancel: &cancel,
            },
        )
        .unwrap()
    };
    assert_eq!(hits(&index).targets.len(), 1);
    fs::write(root.join("app.vue"), "<template><main/></template>").unwrap();
    assert_eq!(refresh(&mut index), 1);
    let after = hits(&index);
    assert!(after.targets.is_empty() && !after.truncated);
}

#[test]
fn vue_calls_conditional_computed_objects_skip_unrelated_inner_returns() {
    let page = "Actions.vue";
    let p = Project::new(&[(
        page,
        r#"<template><button @click="button.run" /></template>
<script>
export default { computed: { button() {
  const decoy=()=>{ return { run: () => 0 } }
  if (this.mode) { return { run: () => 1 } }
  return { run: () => 2 }
} } }
</script>"#,
    )]);
    p.check(
        page,
        "run\"",
        Intent::Smart,
        &[(page, "run: () => 1"), (page, "run: () => 2")],
    );
}

#[test]
fn vue_calls_directory_index_parent_search_ignores_unrelated_imports_before_loading() {
    let mut project = Project::new(&[
        (
            "components/row/index.vue",
            "<script>export default {mounted(){this.$emit('done')}}</script>",
        ),
        (
            "list.vue",
            "<template><Line @done=\"record\"/></template><script setup>import Line from './components/row'; function record() {}</script>",
        ),
        (
            "components/row/local.vue",
            "<template><Line @done=\"handle\"/></template><script setup>import Line from './index'; function handle() {}</script>",
        ),
    ]);
    for i in 0..210 {
        let path = PathBuf::from(format!("other-{i}.vue"));
        fs::write(
            project.dir.path().join(&path),
            "<script setup>import Other from './other/row/index.vue'</script>",
        )
        .unwrap();
        project.files.insert(0, path);
    }
    project.check(
        "components/row/index.vue",
        "$emit",
        Intent::Smart,
        &[
            ("components/row/local.vue", "handle()"),
            ("list.vue", "record()"),
        ],
    );
}
