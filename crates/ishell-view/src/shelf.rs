// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! A list with one item selected, that can be filtered.

use ishell_proto::library::fold;

/// What a [`Shelf`] needs to know about an item.
pub trait Item {
    /// Whether it is the same, when the list comes again.
    fn is(&self, other: &Self) -> bool;
    /// What the filter looks at.
    fn text(&self) -> String;
}

#[derive(Debug, Clone)]
pub struct Shelf<T> {
    items: Vec<T>,
    /// The ones that pass the filter, by their place in `items`.
    shown: Vec<usize>,
    /// Among `shown`.
    selected: usize,
    filter: String,
}

impl<T> Default for Shelf<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            shown: Vec::new(),
            selected: 0,
            filter: String::new(),
        }
    }
}

impl<T: Item> Shelf<T> {
    /// The list again. The selected item stays so or, if it is gone, the one that has its
    /// place now.
    pub fn set(&mut self, items: Vec<T>) {
        let old = self.shown.get(self.selected).copied();
        let same = old.and_then(|old| items.iter().position(|item| item.is(&self.items[old])));
        self.items = items;
        self.show();
        let at = same.and_then(|same| self.shown.iter().position(|at| *at == same));
        self.selected = at.unwrap_or(self.selected).min(self.last());
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Shows only the items with every word of `filter`, whatever the case and the accents.
    pub fn filter(&mut self, filter: &str) {
        let old = self.shown.get(self.selected).copied();
        filter.clone_into(&mut self.filter);
        self.show();
        let at = self.shown.iter().position(|at| Some(*at) == old);
        self.selected = at.unwrap_or_default();
    }

    fn show(&mut self) {
        let filter = fold(&self.filter);
        let words: Vec<_> = filter.split_whitespace().collect();
        let passes = |item: &T| {
            let text = fold(&item.text());
            words.iter().all(|word| text.contains(word))
        };
        let items = self.items.iter().enumerate();
        let shown = items.filter(|(_, item)| words.is_empty() || passes(item));
        self.shown = shown.map(|(at, _)| at).collect();
    }

    fn last(&self) -> usize {
        self.shown.len().saturating_sub(1)
    }

    /// Down or, when negative, up. It stops at the ends.
    pub fn step(&mut self, rows: isize) {
        self.selected = self.selected.saturating_add_signed(rows).min(self.last());
    }

    /// Selects the first item that is the one, if it is shown.
    pub fn select(&mut self, is: impl Fn(&T) -> bool) {
        let at = self.shown.iter().position(|at| is(&self.items[*at]));
        self.selected = at.unwrap_or(self.selected);
    }

    /// All of them, also the ones that don't pass the filter.
    pub fn items(&self) -> &[T] {
        &self.items
    }

    /// How many pass the filter.
    pub fn len(&self) -> usize {
        self.shown.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    /// Of the ones that pass the filter.
    pub fn get(&self, at: usize) -> Option<&T> {
        self.shown.get(at).map(|at| &self.items[*at])
    }

    /// Where the selected one is, among those that pass the filter.
    pub fn at(&self) -> usize {
        self.selected
    }

    pub fn selected(&self) -> Option<&T> {
        self.get(self.selected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Item for &'static str {
        fn is(&self, other: &Self) -> bool {
            self == other
        }

        fn text(&self) -> String {
            (*self).to_owned()
        }
    }

    #[test]
    fn the_selected_item_is_followed() {
        let mut shelf = Shelf::default();
        assert_eq!(shelf.selected(), None);
        shelf.step(1);
        shelf.set(vec!["a", "b", "c"]);
        assert_eq!(shelf.selected(), Some(&"a"));
        shelf.step(1);
        shelf.set(vec!["b", "a", "c"]);
        assert_eq!(shelf.selected(), Some(&"b"));
        shelf.step(isize::MAX);
        assert_eq!(shelf.selected(), Some(&"c"));
        // It is gone.
        shelf.set(vec!["b", "a"]);
        assert_eq!(shelf.selected(), Some(&"a"));
        shelf.set(Vec::new());
        assert_eq!(shelf.selected(), None);
    }

    #[test]
    fn the_filter_ignores_case_and_accents() {
        let mut shelf = Shelf::default();
        shelf.set(vec!["Vela Norte", "Maré Cheia", "Maresia"]);
        shelf.filter("MARE");
        assert_eq!(shelf.selected(), Some(&"Maré Cheia"));
        shelf.step(1);
        shelf.filter("mares");
        assert_eq!(shelf.selected(), Some(&"Maresia"));
        shelf.filter("mare vela");
        assert_eq!((shelf.len(), shelf.items().len()), (0, 3));
        shelf.filter("");
        assert_eq!(shelf.len(), 3);
    }
}
