// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which item plays after which, by the ids of the items alone.
//!
//! Pure on purpose: after 1.0 it moves to `ishell-core`.

/// Where playback is in the queue.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Place {
    pub current: Option<String>,
    /// What came before it when it was last in the queue. An item taken out while it plays
    /// goes on, and what comes next is what came after it.
    before: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Next,
    Previous,
}

/// The items in the order they play.
#[derive(Debug, Clone, Default)]
pub struct Order {
    /// `None` is the order of the queue.
    shuffled: Option<Vec<String>>,
}

impl Order {
    pub fn of<'a>(&'a self, queue: &'a [String]) -> &'a [String] {
        self.shuffled.as_deref().unwrap_or(queue)
    }

    /// The order, if it is not the one of the queue.
    pub fn shuffled(&self) -> &[String] {
        self.shuffled.as_deref().unwrap_or_default()
    }

    pub fn straighten(&mut self) {
        self.shuffled = None;
    }

    /// Shuffles everything, with the current one first so that all the others come after.
    /// `below(n)` is a random number from 0 to `n - 1`.
    pub fn shuffle(
        &mut self,
        queue: &[String],
        current: Option<&str>,
        below: &mut dyn FnMut(usize) -> usize,
    ) {
        let mut order = queue.to_vec();
        for last in (1..order.len()).rev() {
            order.swap(last, below(last + 1));
        }
        if let Some(at) = order.iter().position(|id| Some(id.as_str()) == current) {
            let current = order.remove(at);
            order.insert(0, current);
        }
        self.shuffled = Some(order);
    }

    /// The queue changed. What is new goes somewhere after the current one, so that it
    /// still plays, and the rest stays in its order.
    pub fn follow(
        &mut self,
        queue: &[String],
        current: Option<&str>,
        below: &mut dyn FnMut(usize) -> usize,
    ) {
        let Some(order) = &mut self.shuffled else {
            return;
        };
        order.retain(|id| queue.contains(id));
        for id in queue {
            if !order.contains(id) {
                let first = order
                    .iter()
                    .position(|id| Some(id.as_str()) == current)
                    .map_or(0, |at| at + 1);
                order.insert(first + below(order.len() - first + 1), id.clone());
            }
        }
    }
}

impl Place {
    pub fn at(id: &str, order: &[String]) -> Self {
        let mut place = Self {
            current: Some(id.to_owned()),
            before: Vec::new(),
        };
        place.follow(order);
        place
    }

    /// The order changed.
    pub fn follow(&mut self, order: &[String]) {
        if let Some(at) = self.position(order) {
            self.before = order[..at].to_vec();
        }
    }

    fn position(&self, order: &[String]) -> Option<usize> {
        let current = self.current.as_ref()?;
        order.iter().position(|id| id == current)
    }

    /// What to try to play in that direction, the first that can play being the one. With
    /// `wrap`, the ends of the queue are together, and the last to try is the current one.
    pub fn step(&self, order: &[String], step: Step, wrap: bool) -> Vec<String> {
        // What is behind and what is ahead, without the current one.
        let (behind, ahead, current) = match self.position(order) {
            Some(at) => (&order[..at], &order[at + 1..], &order[at..=at]),
            None => {
                let known = |id: &String| order.iter().position(|other| other == id);
                let at = self.before.iter().rev().find_map(known);
                let (behind, ahead) = order.split_at(at.map_or(0, |at| at + 1));
                (behind, ahead, &order[..0])
            }
        };
        let (first, then) = match step {
            Step::Next => (ahead.to_vec(), behind.to_vec()),
            Step::Previous => {
                let back = |part: &[String]| part.iter().rev().cloned().collect();
                (back(behind), back(ahead))
            }
        };
        let mut ids = first;
        if wrap {
            ids.extend(then);
            ids.extend_from_slice(current);
        }
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    fn step(place: &Place, order: &str, step: Step, wrap: bool) -> String {
        place.step(&ids(order), step, wrap).join(" ")
    }

    #[test]
    fn next_and_previous_go_to_the_ends_or_around() {
        let place = Place::at("b", &ids("a b c d"));
        assert_eq!(step(&place, "a b c d", Step::Next, false), "c d");
        assert_eq!(step(&place, "a b c d", Step::Previous, false), "a");
        assert_eq!(step(&place, "a b c d", Step::Next, true), "c d a b");
        assert_eq!(step(&place, "a b c d", Step::Previous, true), "a d c b");
        let alone = Place::at("a", &ids("a"));
        assert_eq!(step(&alone, "a", Step::Next, false), "");
        assert_eq!(step(&alone, "a", Step::Next, true), "a");
    }

    #[test]
    fn with_nothing_current_the_queue_starts_at_its_start() {
        let place = Place::default();
        assert_eq!(step(&place, "a b", Step::Next, false), "a b");
        assert_eq!(step(&place, "a b", Step::Previous, false), "");
    }

    #[test]
    fn an_item_that_left_keeps_its_place() {
        let mut place = Place::at("c", &ids("a b c d"));
        place.follow(&ids("a b d"));
        assert_eq!(step(&place, "a b d", Step::Next, false), "d");
        assert_eq!(step(&place, "a b d", Step::Previous, false), "b a");
        // The one before it leaves too, and then all of them.
        assert_eq!(step(&place, "a d", Step::Next, false), "d");
        assert_eq!(step(&place, "d e", Step::Next, false), "d e");
        assert_eq!(step(&place, "", Step::Next, true), "");
    }

    #[test]
    fn a_shuffle_has_every_item_once_and_starts_at_the_current() {
        let queue = ids("a b c d e");
        let mut order = Order::default();
        let mut first = |_| 0;
        order.shuffle(&queue, Some("c"), &mut first);
        let shuffled = order.of(&queue).to_vec();
        assert_eq!(shuffled[0], "c");
        assert_ne!(shuffled, queue);
        let mut sorted = shuffled.clone();
        sorted.sort();
        assert_eq!(sorted, queue);

        // One leaves and one enters: the others stay as they were.
        order.follow(&ids("a b c e f"), Some("c"), &mut first);
        let mut expected = shuffled;
        expected.retain(|id| id != "d");
        expected.insert(1, "f".to_owned());
        assert_eq!(order.of(&queue), expected);

        order.straighten();
        assert_eq!(order.of(&queue), queue);
    }
}
