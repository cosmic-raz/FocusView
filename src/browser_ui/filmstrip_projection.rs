//! Virtual positions for the Filmstrip. The browser still owns file ordering.

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Projection {
    count: usize,
    visible: usize,
    pub(super) slot_width: f32,
    pub(super) selected_slot: Option<usize>,
}

impl Projection {
    pub(super) fn new(
        count: usize,
        selected: Option<usize>,
        width: f32,
        target_width: f32,
        previous: Option<Self>,
    ) -> Self {
        // Match the reference's odd viewport count. Fit those slots exactly
        // in circular mode so an adjacent cycle cannot repeat a visible item.
        let fit = ((width / target_width) as usize).clamp(3, 15);
        let visible = if fit.is_multiple_of(2) { fit - 1 } else { fit };
        let mut projection = Self {
            count,
            visible,
            slot_width: width / visible as f32,
            selected_slot: selected,
        };
        if projection.circular() {
            projection.selected_slot = selected.map(|index| projection.place(index, previous));
        }
        projection
    }

    pub(super) fn circular(self) -> bool {
        self.count > self.visible && self.selected_slot.is_some()
    }

    pub(super) fn len(self) -> usize {
        if self.circular() {
            self.count * 3
        } else {
            self.count
        }
    }

    pub(super) fn padding(self) -> f32 {
        self.slot_width * (self.visible / 2) as f32
    }

    pub(super) fn content_width(self) -> f32 {
        self.len() as f32 * self.slot_width + 2. * self.padding()
    }

    pub(super) fn selected_offset(self) -> Option<f32> {
        self.selected_slot.map(|slot| slot as f32 * self.slot_width)
    }

    pub(super) fn visible_slots(self, offset: f32, width: f32) -> std::ops::Range<usize> {
        crate::browser::visible_slots(offset - self.padding(), width, self.slot_width, self.len())
    }

    pub(super) fn position(self, slot: usize) -> usize {
        slot % self.count
    }

    pub(super) fn wrapped(self, slot: usize) -> bool {
        self.circular()
            && self
                .selected_slot
                .is_some_and(|selected| slot / self.count != selected / self.count)
    }

    pub(super) fn separator(self, slot: usize) -> bool {
        self.circular() && slot != 0 && slot.is_multiple_of(self.count)
    }

    fn place(self, index: usize, previous: Option<Self>) -> usize {
        let center = self.count + index;
        let Some(old) = previous
            .filter(|old| old.count == self.count && old.circular())
            .and_then(|old| old.selected_slot)
        else {
            return center;
        };
        let buffer = self.visible / 2;
        let safe = buffer..self.len() - buffer;
        let prior = self.position(old);
        // Adjacent selections advance one virtual slot even at a folder end.
        // Rebase by a whole cycle only when that slot is too near a scroll edge.
        let step = if (prior + 1) % self.count == index {
            Some(old + 1)
        } else if (prior + self.count - 1) % self.count == index {
            old.checked_sub(1)
        } else {
            None
        };
        if let Some(step) = step {
            if safe.contains(&step) {
                return step;
            }
            return step % self.count + self.count;
        }
        [index, center, center + self.count]
            .into_iter()
            .filter(|slot| safe.contains(slot))
            .min_by_key(|slot| slot.abs_diff(old))
            .unwrap_or(center)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circular_filmstrip_centers_first_and_last_with_dimmed_wrap_neighbors() {
        let first = Projection::new(10_000, Some(0), 600., 120., None);
        let last = Projection::new(10_000, Some(9_999), 600., 120., Some(first));
        let again = Projection::new(10_000, Some(0), 600., 120., Some(last));
        assert_eq!(first.selected_slot, Some(10_000));
        assert_eq!(last.selected_slot, Some(9_999));
        assert_eq!(again.selected_slot, first.selected_slot);
        for (plan, positions, dimmed, separator) in [
            (
                first,
                [9998, 9999, 0, 1, 2],
                [true, true, false, false, false],
                2,
            ),
            (
                last,
                [9997, 9998, 9999, 0, 1],
                [false, false, false, true, true],
                3,
            ),
        ] {
            let selected = plan.selected_slot.unwrap();
            let offset = plan.selected_offset().unwrap();
            let realized = plan.visible_slots(offset, 600.);
            assert_eq!(realized.len(), 7);
            assert_eq!(
                plan.padding() + (selected as f32 + 0.5) * plan.slot_width - offset,
                300.
            );
            let visible = selected - 2..=selected + 2;
            assert!(visible.clone().eq(realized.start + 1..realized.end - 1));
            assert!(
                visible
                    .clone()
                    .map(|slot| plan.position(slot))
                    .eq(positions)
            );
            assert!(visible.clone().map(|slot| plan.wrapped(slot)).eq(dimmed));
            assert!(plan.separator(selected - 2 + separator));
        }
    }

    #[test]
    fn circular_filmstrip_rebases_and_keeps_small_or_filtered_lists_linear() {
        let mut plan = Projection::new(10, Some(0), 600., 120., None);
        for step in 1..=50 {
            let index = (10 - step % 10) % 10;
            plan = Projection::new(10, Some(index), 600., 120., Some(plan));
            let selected = plan.selected_slot.unwrap();
            assert!((2..28).contains(&selected));
            assert_eq!(plan.position(selected), index);
        }
        for count in 1..=5 {
            let small = Projection::new(count, Some(count - 1), 600., 120., Some(plan));
            assert_eq!(small.len(), count);
            assert!((0..count).all(|i| small.position(i) == i && !small.wrapped(i)));
        }
        let filtered = Projection::new(10, None, 600., 120., Some(plan));
        assert_eq!(filtered.len(), 10);
        assert_eq!(filtered.selected_slot, None);
    }

    #[test]
    fn short_filmstrip_centers_every_selection_with_empty_end_padding() {
        for count in 1..=5 {
            for selected in 0..count {
                let plan = Projection::new(count, Some(selected), 748., 120., None);
                assert!(!plan.circular());
                let offset = plan.selected_offset().unwrap();
                let center = plan.padding() + (selected as f32 + 0.5) * plan.slot_width - offset;
                assert!((center - 374.).abs() < 0.001);
                assert!(offset >= 0. && offset + 748. <= plan.content_width() + 0.001);
                assert!(plan.visible_slots(offset, 748.).len() <= 7);
            }
        }
    }
}
