//! Occurrence-aware playback ordering shared by the local source worker and restore.
//! A slot is a playlist occurrence; different slots may open the same file.

use std::sync::Arc;

pub const MAX_OCCURRENCES: usize = 1024;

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

/// Only the effective cycle is persisted; adjacent playback history is
/// session-local. The ordered list of paths must be stored beside this value.
#[derive(Clone, Debug)]
pub(crate) struct StoredOrder {
    pub seed: u64,
    pub shuffle: bool,
    pub current: Selection,
    pub order: Vec<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct QueueOrder {
    seed: u64,
    shuffle: bool,
    generation: u64,
    current: Option<Selection>,
    order: Arc<[usize]>,
    previous: Option<Arc<[usize]>>,
    next: Option<Arc<[usize]>>,
}

#[derive(Clone, Debug)]
pub struct Plan {
    seed: u64,
    generation: u64,
    from: Option<Selection>,
    adjacent: Option<(i64, Arc<[usize]>)>,
    candidates: Vec<Selection>,
}

impl Plan {
    pub fn candidates(&self) -> &[Selection] {
        &self.candidates
    }
}

impl QueueOrder {
    pub fn new(count: usize, selected: Option<usize>, shuffle: bool, seed: u64) -> Option<Self> {
        if count == 0 || count > MAX_OCCURRENCES || selected.is_some_and(|slot| slot >= count) {
            return None;
        }
        let mut order: Vec<_> = (0..count).collect();
        if shuffle {
            shuffle_tail(&mut order, seed);
            if let Some(slot) = selected {
                let offset = order.iter().position(|p| *p == slot)?;
                order.swap(0, offset);
            }
        }
        Some(Self {
            seed,
            shuffle,
            generation: 0,
            current: selected.map(|slot| Selection { cycle: 0, slot }),
            order: order.into(),
            previous: None,
            next: None,
        })
    }

    pub fn restore(stored: StoredOrder, count: usize) -> Option<Self> {
        if count == 0 || count > MAX_OCCURRENCES || stored.order.len() != count {
            return None;
        }
        let mut seen = vec![false; count];
        if stored.current.slot >= count
            || stored.order.iter().any(|&slot| {
                seen.get_mut(slot)
                    .is_none_or(|v| std::mem::replace(v, true))
            })
        {
            return None;
        }
        Some(Self {
            seed: stored.seed,
            shuffle: stored.shuffle,
            generation: 0,
            current: Some(stored.current),
            order: stored.order.into(),
            previous: None,
            next: None,
        })
    }

    pub fn stored(&self) -> Option<StoredOrder> {
        Some(StoredOrder {
            seed: self.seed,
            shuffle: self.shuffle,
            current: self.current?,
            order: self.order.to_vec(),
        })
    }

    pub fn current(&self) -> Option<Selection> {
        self.current
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    /// Preserve the already traversed prefix, including the current slot.
    /// Turning shuffle off sorts only the remaining slots by original index.
    pub fn set_shuffle(&mut self, enabled: bool) -> bool {
        if self.shuffle == enabled {
            return false;
        }
        self.shuffle = enabled;
        self.generation = self.generation.wrapping_add(1);
        let mut order = self.order.to_vec();
        let suffix = self.current.map_or(0, |p| {
            order
                .iter()
                .position(|&slot| slot == p.slot)
                .expect("valid cursor")
                + 1
        });
        if enabled {
            shuffle_tail(&mut order[suffix..], mix(self.seed ^ self.generation));
        } else {
            order[suffix..].sort_unstable();
        }
        self.order = order.into();
        self.next = None;
        true
    }

    pub fn start_plan(&self) -> Plan {
        self.make_plan(Direction::Next, false, false, true)
    }

    pub fn plan(&self, direction: Direction, wrap: bool, replay_single: bool) -> Plan {
        self.make_plan(direction, wrap, replay_single, false)
    }

    fn make_plan(
        &self,
        direction: Direction,
        wrap: bool,
        replay_single: bool,
        include_current: bool,
    ) -> Plan {
        let cycle = self.current.map_or(0, |p| p.cycle);
        let mut order = self.order.to_vec();
        let is_forward = direction == Direction::Next;
        if !is_forward {
            order.reverse();
        }
        let mut seen = vec![false; order.len()];
        let start = self.current.map_or(0, |p| {
            let offset = order
                .iter()
                .position(|&slot| slot == p.slot)
                .expect("valid cursor");
            if include_current {
                offset
            } else {
                seen[p.slot] = !(order.len() == 1 && replay_single);
                offset + 1
            }
        });
        let mut candidates = Vec::with_capacity(order.len());
        append(
            &mut candidates,
            &mut seen,
            cycle,
            order.into_iter().skip(start),
        );
        let adjacent_cycle = if is_forward {
            cycle.checked_add(1)
        } else {
            cycle.checked_sub(1)
        };
        let adjacent = adjacent_cycle
            .filter(|_| wrap && self.current.is_some())
            .map(|cycle| {
                let order = self.adjacent_order(cycle, is_forward);
                if is_forward {
                    append(&mut candidates, &mut seen, cycle, order.iter().copied());
                } else {
                    append(
                        &mut candidates,
                        &mut seen,
                        cycle,
                        order.iter().rev().copied(),
                    );
                }
                (cycle, order)
            });
        Plan {
            seed: self.seed,
            generation: self.generation,
            from: self.current,
            adjacent,
            candidates,
        }
    }

    fn adjacent_order(&self, cycle: i64, forward: bool) -> Arc<[usize]> {
        if let Some(cached) = if forward { &self.next } else { &self.previous } {
            return cached.clone();
        }
        let mut order: Vec<_> = (0..self.order.len()).collect();
        if self.shuffle {
            shuffle_tail(&mut order, self.seed ^ mix(cycle as u64));
        }
        let last = order.len() - 1;
        if last != 0 && forward && order[0] == self.order[last] {
            order.swap(0, 1);
        } else if last != 0 && !forward && order[last] == self.order[0] {
            order.swap(last, last - 1);
        }
        order.into()
    }

    pub fn commit(&mut self, plan: &Plan, selection: Selection) -> bool {
        if plan.seed != self.seed
            || plan.generation != self.generation
            || plan.from != self.current
            || !plan.candidates.contains(&selection)
        {
            return false;
        }
        let cycle = self.current.map_or(0, |p| p.cycle);
        if selection.cycle != cycle {
            let Some((new_cycle, order)) = &plan.adjacent else {
                return false;
            };
            if selection.cycle != *new_cycle {
                return false;
            }
            let old = std::mem::replace(&mut self.order, order.clone());
            if selection.cycle > cycle {
                self.previous = Some(old);
                self.next = None;
            } else {
                self.next = Some(old);
                self.previous = None;
            }
        }
        self.current = Some(selection);
        self.generation = self.generation.wrapping_add(1);
        true
    }
}

fn append(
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

fn shuffle_tail(order: &mut [usize], mut seed: u64) {
    for last in (1..order.len()).rev() {
        seed = seed.wrapping_add(0x9e3779b97f4a7c15);
        order.swap(last, (mix(seed) % (last + 1) as u64) as usize);
    }
}

fn mix(mut n: u64) -> u64 {
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
    n ^ (n >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn step(order: &mut QueueOrder, direction: Direction, wrap: bool) -> Option<Selection> {
        let p = order.plan(direction, wrap, false);
        let selection = *p.candidates().first()?;
        assert!(order.commit(&p, selection));
        Some(selection)
    }

    #[test]
    fn shuffle_toggle_only_reorders_remaining_and_invalidates_prefetch() {
        let mut queue = QueueOrder::new(24, Some(0), false, 41).unwrap();
        for _ in 0..4 {
            step(&mut queue, Direction::Next, false);
        }
        let old = queue.plan(Direction::Next, false, false);
        assert!(queue.set_shuffle(true));
        assert!(!queue.commit(&old, old.candidates()[0]));
        assert_eq!(queue.current().unwrap().slot, 4);
        let shuffled = queue.plan(Direction::Next, false, false);
        let saved = queue.stored().unwrap();
        assert_ne!(old.candidates(), shuffled.candidates());
        assert_eq!(
            old.candidates()
                .iter()
                .map(|p| p.slot)
                .collect::<HashSet<_>>(),
            shuffled.candidates().iter().map(|p| p.slot).collect()
        );
        let restored = QueueOrder::restore(saved, 24).unwrap();
        assert_eq!(
            restored.plan(Direction::Next, false, false).candidates(),
            shuffled.candidates()
        );
        let heard = step(&mut queue, Direction::Next, false).unwrap().slot;
        assert!(queue.set_shuffle(false));
        assert_eq!(queue.current().unwrap().slot, heard);
        assert_eq!(
            queue
                .plan(Direction::Next, false, false)
                .candidates()
                .iter()
                .map(|p| p.slot)
                .collect::<Vec<_>>(),
            (5..24).filter(|&x| x != heard).collect::<Vec<_>>()
        );
        assert_eq!(
            step(&mut queue, Direction::Previous, false).unwrap().slot,
            4
        );
    }

    #[test]
    fn start_plan_includes_selected_occurrence_and_skips_failed_candidate() {
        let mut queue = QueueOrder::new(4, Some(2), false, 7).unwrap();
        let start = queue.start_plan();
        assert_eq!(
            start
                .candidates()
                .iter()
                .map(|p| p.slot)
                .collect::<Vec<_>>(),
            [2, 3]
        );
        assert!(queue.commit(&start, start.candidates()[1]));
        assert_eq!(queue.current().unwrap().slot, 3);
        assert!(!queue.commit(&start, start.candidates()[0]));
    }

    #[test]
    fn repeated_shuffle_cycles_and_reverse_at_boundary() {
        let mut queue = QueueOrder::new(9, None, true, 7).unwrap();
        let heard: Vec<_> = (0..27)
            .map(|_| step(&mut queue, Direction::Next, true).unwrap())
            .collect();
        for (cycle, visits) in heard.chunks_exact(9).enumerate() {
            assert_eq!(
                visits.iter().map(|p| p.slot).collect::<HashSet<_>>().len(),
                9
            );
            assert!(visits.iter().all(|p| p.cycle == cycle as i64));
        }
        assert!(heard.windows(2).all(|pair| pair[0].slot != pair[1].slot));
        assert_ne!(
            heard[..9].iter().map(|p| p.slot).collect::<Vec<_>>(),
            heard[9..18].iter().map(|p| p.slot).collect::<Vec<_>>()
        );
        for wanted in heard[17..26].iter().rev() {
            assert_eq!(step(&mut queue, Direction::Previous, true), Some(*wanted));
        }
        assert_eq!(step(&mut queue, Direction::Next, true), Some(heard[18]));
    }

    #[test]
    fn repeat_off_exhausts_and_single_repeat_is_explicit() {
        let mut queue = QueueOrder::new(6, None, true, 91).unwrap();
        let visits: HashSet<_> = (0..6)
            .map(|_| step(&mut queue, Direction::Next, false).unwrap().slot)
            .collect();
        assert_eq!(visits.len(), 6);
        assert!(step(&mut queue, Direction::Next, false).is_none());
        let single = QueueOrder::new(1, Some(0), true, 1).unwrap();
        assert!(
            single
                .plan(Direction::Next, true, false)
                .candidates()
                .is_empty()
        );
        assert_eq!(
            single.plan(Direction::Next, true, true).candidates(),
            [Selection { cycle: 1, slot: 0 }]
        );
    }

    #[test]
    fn invalid_saved_state_does_not_construct_a_queue() {
        let queue = QueueOrder::new(3, Some(2), false, 1).unwrap();
        let stored = queue.stored().unwrap();
        assert!(
            QueueOrder::restore(
                StoredOrder {
                    order: vec![0, 1, 1],
                    ..stored.clone()
                },
                3
            )
            .is_none()
        );
        assert!(
            QueueOrder::restore(
                StoredOrder {
                    order: vec![0, 1, 3],
                    ..stored.clone()
                },
                3
            )
            .is_none()
        );
        assert!(
            QueueOrder::restore(
                StoredOrder {
                    current: Selection { cycle: 0, slot: 3 },
                    ..stored
                },
                3
            )
            .is_none()
        );
    }
}
