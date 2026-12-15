//! Pure playback order for one immutable, ordered sequence of local queue entries.
//!
//! A slot identifies an *occurrence*, not a file. For A/B/A, slots 0 and 2
//! remain distinct even though the audio worker opens the same path for both.
//! The worker must carry the selected slot and cycle through a successful
//! activation. Merely staging or probing a candidate never advances the queue.

const VERSION: u16 = 1;
pub const MAX_OCCURRENCES: usize = 4096;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Next,
    Previous,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Selection {
    pub cycle: i64,
    pub slot: usize,
}

/// Persist alongside the exact ordered list of occurrence IDs and its tag. A
/// caller must use a new tag when the list or active profile changes. This
/// bookmark alone does not contain audio paths, files, or a storage mechanism.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Bookmark {
    pub version: u16,
    pub queue_tag: u64,
    pub count: usize,
    pub shuffle: bool,
    pub seed: u64,
    pub anchor: Option<usize>,
    pub current: Option<Selection>,
}

pub struct QueueOrder(Bookmark);

#[derive(Debug)]
pub struct Plan {
    from: Bookmark,
    candidates: Vec<Selection>,
}

impl Plan {
    pub fn candidates(&self) -> &[Selection] {
        &self.candidates
    }
}

impl QueueOrder {
    pub fn new(
        queue_tag: u64,
        count: usize,
        shuffle: bool,
        seed: u64,
        selected: Option<usize>,
    ) -> Option<Self> {
        let state = Bookmark {
            version: VERSION,
            queue_tag,
            count,
            shuffle,
            seed,
            anchor: selected.filter(|_| shuffle),
            current: selected.map(|slot| Selection { cycle: 0, slot }),
        };
        Self::restore(state, queue_tag, count)
    }

    pub fn restore(state: Bookmark, expected_tag: u64, expected_count: usize) -> Option<Self> {
        if state.version != VERSION
            || state.queue_tag != expected_tag
            || state.count != expected_count
            || state.count > MAX_OCCURRENCES
            || state
                .anchor
                .is_some_and(|slot| !state.shuffle || slot >= state.count)
            || state.current.is_some_and(|entry| entry.slot >= state.count)
        {
            return None;
        }
        Some(Self(state))
    }

    pub fn bookmark(&self) -> Bookmark {
        self.0
    }

    /// Produce at most one candidate per slot. If repeat-all is on, fallback
    /// can carry over the boundary once, not endlessly retry missing files.
    /// For a one-entry queue, only automatic repeat should set `replay_single`.
    pub fn plan(&self, direction: Direction, wrap: bool, replay_single: bool) -> Plan {
        let mut candidates = Vec::with_capacity(self.0.count);
        let cycle = self.0.current.map_or(0, |p| p.cycle);
        let mut seen = vec![false; self.0.count];
        let mut iterator = self.order(cycle);
        if direction == Direction::Previous {
            iterator.reverse();
        }
        let start = self.0.current.map_or(0, |active| {
            seen[active.slot] = !(self.0.count == 1 && replay_single);
            iterator
                .iter()
                .position(|slot| *slot == active.slot)
                .expect("valid bookmark")
                + 1
        });
        Self::extend(
            &mut candidates,
            &mut seen,
            cycle,
            iterator.into_iter().skip(start),
        );
        if wrap && self.0.current.is_some() {
            let neighbor = match direction {
                Direction::Next => cycle.checked_add(1),
                Direction::Previous => cycle.checked_sub(1),
            };
            if let Some(neighbor) = neighbor {
                let mut iterator = self.order(neighbor);
                if direction == Direction::Previous {
                    iterator.reverse();
                }
                Self::extend(&mut candidates, &mut seen, neighbor, iterator);
            }
        }
        Plan {
            from: self.0,
            candidates,
        }
    }

    /// Call only after the matching worker generation activated this candidate
    /// (including a fallback after failed decodes). Reject a stale cursor/queue.
    pub fn commit(&mut self, plan: &Plan, selection: Selection) -> bool {
        if self.0 != plan.from || !plan.candidates.contains(&selection) {
            return false;
        }
        self.0.current = Some(selection);
        true
    }

    fn extend(
        candidates: &mut Vec<Selection>,
        seen: &mut [bool],
        cycle: i64,
        slots: impl IntoIterator<Item = usize>,
    ) {
        for slot in slots {
            if !std::mem::replace(&mut seen[slot], true) {
                candidates.push(Selection { cycle, slot });
            }
        }
    }

    fn first(&self, cycle: i64) -> usize {
        match (self.0.count, self.0.anchor) {
            (1, _) => 0,
            (2, Some(anchor)) => anchor,
            // For two slots, a varied first slot would necessarily repeat
            // the outgoing slot at the boundary. Hold the chosen initial side.
            (2, None) => random_for(self.0.seed, 0) as usize % 2,
            (_, Some(anchor)) if cycle == 0 => anchor,
            (len, _) => (random_for(self.0.seed, cycle) % len as u64) as usize,
        }
    }

    fn order(&self, cycle: i64) -> Vec<usize> {
        let mut slots: Vec<_> = (0..self.0.count).collect();
        if !self.0.shuffle || slots.len() <= 1 {
            return slots;
        }
        let first = self.first(cycle);
        slots.swap(0, first);
        let mut random = random_for(self.0.seed, cycle);
        for end in (2..slots.len()).rev() {
            random = random.wrapping_add(0x9e3779b97f4a7c15);
            let start = 1 + (mixed(random) % end as u64) as usize;
            slots.swap(start, end);
        }
        if slots.len() >= 3 {
            let last = slots.len() - 1;
            // Preserve reproducibility in both directions while ensuring the
            // last occurrence cannot be the first of the adjacent cycle.
            if slots[last] == self.first(cycle.wrapping_add(1)) {
                slots.swap(last, last - 1);
            }
        }
        slots
    }
}

// SplitMix64's mixer, with fixed constants for same-order restart on all ABIs.
fn random_for(seed: u64, cycle: i64) -> u64 {
    mixed(seed.wrapping_add((cycle as u64).wrapping_mul(0x9e3779b97f4a7c15)))
}

fn mixed(mut n: u64) -> u64 {
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
    n ^ (n >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn move_first(q: &mut QueueOrder, direction: Direction, wrap: bool) -> Option<Selection> {
        let plan = q.plan(direction, wrap, false);
        let active = *plan.candidates().first()?;
        assert!(q.commit(&plan, active));
        Some(active)
    }

    #[test]
    fn duplicate_path_resumes_at_its_second_occurrence_in_only_the_right_queue() {
        let files = ["A.flac", "B.flac", "A.flac"];
        let mut first = QueueOrder::new(11, files.len(), false, 0, None).unwrap();
        let second = QueueOrder::new(12, files.len(), false, 0, Some(1)).unwrap();
        for slot in 0..3 {
            assert_eq!(
                move_first(&mut first, Direction::Next, false).unwrap().slot,
                slot
            );
        }
        let saved = first.bookmark();
        assert!(QueueOrder::restore(saved, second.bookmark().queue_tag, files.len()).is_none());
        assert!(QueueOrder::restore(saved, 11, 2).is_none());
        let mut reopened = QueueOrder::restore(saved, 11, files.len()).unwrap();
        assert_eq!(files[reopened.bookmark().current.unwrap().slot], "A.flac");
        assert!(move_first(&mut reopened, Direction::Next, false).is_none());
        assert_eq!(
            move_first(&mut reopened, Direction::Previous, false)
                .unwrap()
                .slot,
            1
        );
        assert_eq!(second.bookmark().current.unwrap().slot, 1);
    }

    #[test]
    fn shuffle_visits_each_occurrence_once_then_stops_with_repeat_off() {
        let mut q = QueueOrder::new(15, 32, true, 5, Some(4)).unwrap();
        let mut slots = BTreeSet::from([4]);
        for _ in 1..32 {
            let entry = move_first(&mut q, Direction::Next, false).unwrap();
            assert_eq!(entry.cycle, 0);
            assert!(slots.insert(entry.slot));
        }
        assert!(move_first(&mut q, Direction::Next, false).is_none());
        assert_eq!(slots.len(), 32);
    }

    #[test]
    fn repeat_all_refreshes_order_without_boundary_repeat_and_previous_reverses() {
        let mut q = QueueOrder::new(16, 9, true, 73467, None).unwrap();
        let heard: Vec<_> = (0..9 * 6)
            .map(|_| move_first(&mut q, Direction::Next, true).unwrap())
            .collect();
        let mut orders = BTreeSet::new();
        for (cycle, chunk) in heard.chunks_exact(9).enumerate() {
            assert!(chunk.iter().all(|entry| entry.cycle == cycle as i64));
            assert_eq!(
                chunk
                    .iter()
                    .map(|entry| entry.slot)
                    .collect::<BTreeSet<_>>()
                    .len(),
                9
            );
            orders.insert(chunk.iter().map(|entry| entry.slot).collect::<Vec<_>>());
        }
        assert!(orders.len() > 1);
        assert!(heard.windows(2).all(|pair| pair[0].slot != pair[1].slot));
        for &expected in heard[..heard.len() - 1].iter().rev() {
            assert_eq!(
                move_first(&mut q, Direction::Previous, true),
                Some(expected)
            );
        }
        let prior = move_first(&mut q, Direction::Previous, true).unwrap();
        assert_eq!(prior.cycle, -1);
        assert_ne!(prior.slot, heard[0].slot);
        assert_eq!(move_first(&mut q, Direction::Next, true), Some(heard[0]));
    }

    #[test]
    fn selected_but_unplayable_candidates_do_not_move_the_cursor_or_repeat_attempts() {
        let mut q = QueueOrder::new(17, 4, false, 0, Some(2)).unwrap();
        let first = q.plan(Direction::Next, true, true);
        let again = q.plan(Direction::Next, true, true);
        assert_eq!(first.candidates(), again.candidates());
        assert_eq!(
            first
                .candidates()
                .iter()
                .map(|p| p.slot)
                .collect::<Vec<_>>(),
            [3, 0, 1]
        );
        assert_eq!(q.bookmark().current.unwrap().slot, 2);
        let fallback = first.candidates()[1];
        assert!(q.commit(&first, fallback));
        assert_eq!(q.bookmark().current, Some(Selection { cycle: 1, slot: 0 }));
        assert!(!q.commit(&again, first.candidates()[0]));
        let previous = q.plan(Direction::Previous, true, false);
        assert!(!q.commit(&previous, Selection { cycle: 12, slot: 1 }));
    }

    #[test]
    fn two_slots_alternate_and_single_slot_auto_repeat_is_explicit() {
        for seed in [0, 1, u64::MAX] {
            let mut two = QueueOrder::new(1, 2, true, seed, None).unwrap();
            let selected = move_first(&mut two, Direction::Next, true).unwrap();
            for j in 1..16 {
                let active = move_first(&mut two, Direction::Next, true).unwrap();
                assert_eq!(active.slot, (selected.slot + j) % 2);
            }
            let one = QueueOrder::new(2, 1, true, seed, Some(0)).unwrap();
            assert!(
                one.plan(Direction::Next, true, false)
                    .candidates()
                    .is_empty()
            );
            assert!(
                one.plan(Direction::Next, false, true)
                    .candidates()
                    .is_empty()
            );
            assert_eq!(
                one.plan(Direction::Next, true, true).candidates(),
                [Selection { cycle: 1, slot: 0 }]
            );
        }
    }

    #[test]
    fn shuffle_is_a_reproducible_permutation_for_many_sizes_and_seeds() {
        for len in 1..=48 {
            for seed in [0, 1, 2, 417_227, u64::MAX] {
                let tag = 55;
                let q = QueueOrder::new(tag, len, true, seed, Some(len - 1)).unwrap();
                let expected: Vec<_> = (0..len).collect();
                for cycle in -4..=4 {
                    let order = q.order(cycle);
                    let mut sorted = order.clone();
                    sorted.sort_unstable();
                    assert_eq!(sorted, expected);
                    if len > 1 {
                        assert_ne!(order.last(), q.order(cycle + 1).first());
                    }
                    let bookmark = Bookmark {
                        current: Some(Selection {
                            cycle,
                            slot: order[len / 2],
                        }),
                        ..q.bookmark()
                    };
                    let original = QueueOrder::restore(bookmark, tag, len).unwrap();
                    let restored = QueueOrder::restore(original.bookmark(), tag, len).unwrap();
                    for direction in [Direction::Next, Direction::Previous] {
                        assert_eq!(
                            original.plan(direction, true, false).candidates(),
                            restored.plan(direction, true, false).candidates()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn malformed_bookmarks_and_queue_bounds_are_checked() {
        let empty = QueueOrder::new(1, 0, true, 0, None).unwrap();
        assert!(
            empty
                .plan(Direction::Next, true, false)
                .candidates()
                .is_empty()
        );
        assert!(QueueOrder::new(1, MAX_OCCURRENCES + 1, false, 0, None).is_none());
        assert!(QueueOrder::new(1, 1, false, 0, Some(1)).is_none());
        let q = QueueOrder::new(10, 9, true, 14, Some(4)).unwrap();
        let wrong_version = Bookmark {
            version: 99,
            ..q.bookmark()
        };
        let wrong_anchor = Bookmark {
            anchor: Some(9),
            ..q.bookmark()
        };
        let past_range = Bookmark {
            current: Some(Selection { cycle: 0, slot: 9 }),
            ..q.bookmark()
        };
        for invalid in [wrong_version, wrong_anchor, past_range] {
            assert!(QueueOrder::restore(invalid, 10, 9).is_none());
        }
    }
}
