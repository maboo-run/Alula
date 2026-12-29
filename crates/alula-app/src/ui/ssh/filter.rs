use super::*;

impl BrowserState {
    pub(super) fn folder(&self, row: &tree::Row) -> bool {
        row.kind == Kind::Directory || self.tree.loaded(&row.path)
    }

    fn item_key(&self, index: usize) -> &str {
        if self.alias.is_empty() {
            &self.hosts[index].alias
        } else {
            &self.entries[index].path
        }
    }

    pub(super) fn picked_key(&self) -> Option<String> {
        let &index = self.visible.get(self.filter_cursor?)?;
        Some(self.item_key(index).to_owned())
    }

    // A refresh can insert rows above the cursor while the user is browsing.
    pub(super) fn restore_pick(&mut self, previous: Option<String>) {
        if let Some(key) = previous
            && let Some(line) = self.visible.iter().position(|&i| self.item_key(i) == key)
        {
            self.filter_cursor = Some(line);
            self.scroll.scroll_to_item(line, ScrollStrategy::Center);
        }
    }

    fn move_cursor(&mut self, line: usize, up: bool, query: &str) {
        // Only offer folders for a folder-only search. Ancestors included for
        // context are never keyboard targets.
        let hosts = self.alias.is_empty();
        let folders = !hosts && self.folder(&self.entries[self.visible[line]]);
        let selectable = |&i: &usize| {
            if hosts {
                return true;
            }
            let row = &self.entries[self.visible[i]];
            !self.folder(row) || folders && basename(&row.path).to_lowercase().contains(query)
        };
        let next = if up {
            (0..line).rev().find(selectable)
        } else {
            (line + 1..self.visible.len()).find(selectable)
        }
        .unwrap_or(line);
        self.filter_cursor = Some(next);
        self.scroll.scroll_to_item(next, ScrollStrategy::Center);
    }
}

impl Browser {
    pub(super) fn filter_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !matches!(key, "escape" | "enter" | "up" | "down")
            || !self.state.alias.is_empty() && self.filter.read(cx).value().is_empty()
        {
            return false;
        }
        if key == "escape" {
            self.filter
                .update(cx, |input, cx| input.set_value("", w, cx));
            return true;
        }
        let Some(line) = self.state.filter_cursor else {
            return true;
        };
        let Some(&index) = self.state.visible.get(line) else {
            return true;
        };
        if key == "enter" {
            if self.state.alias.is_empty() {
                self.connect(self.state.hosts[index].alias.clone(), w, cx);
            } else {
                self.select_entry(index, w, cx);
            }
        } else {
            let query = self.filter.read(cx).value().trim().to_lowercase();
            self.state.move_cursor(line, key == "up", &query);
            cx.notify();
        }
        true
    }
}
