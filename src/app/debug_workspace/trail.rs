//! Back and forward through the places the reader has inspected.

const MAX_PLACES: usize = 64;

/// An address in Memory, in the address space it was read through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct MemoryPlace {
    pub(in crate::app) address: u64,
    pub(in crate::app) physical: bool,
    // The PID and page root when the address belongs to a saved process.
    pub(in crate::app) process: Option<(u64, u64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Place {
    Instruction(u64),
    Memory(MemoryPlace),
}

#[derive(Default)]
pub(super) struct Trail {
    places: Vec<Place>,
    current: usize,
}

impl Trail {
    // `from` seeds an empty trail, so the first jump can be undone too.
    pub(super) fn visit(&mut self, from: Place, to: Place) {
        if self.places.is_empty() {
            self.places.push(from);
        }
        if self.places[self.current] == to {
            return;
        }
        self.places.truncate(self.current + 1);
        self.places.push(to);
        if self.places.len() > MAX_PLACES {
            self.places.remove(0);
        }
        self.current = self.places.len() - 1;
    }

    pub(super) fn can_go(&self, back: bool) -> bool {
        if back {
            self.current > 0
        } else {
            self.current + 1 < self.places.len()
        }
    }

    pub(super) fn go(&mut self, back: bool) -> Option<Place> {
        if !self.can_go(back) {
            return None;
        }
        self.current = if back {
            self.current - 1
        } else {
            self.current + 1
        };
        Some(self.places[self.current])
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_and_forward_replay_visits_and_a_new_visit_drops_the_rest() {
        let [a, b, c, d] = [1, 2, 3, 4].map(Place::Instruction);
        let mut trail = Trail::default();
        assert!(!trail.can_go(true));
        trail.visit(a, b);
        trail.visit(a, b);
        trail.visit(b, c);
        assert_eq!(trail.go(true), Some(b));
        assert_eq!(trail.go(true), Some(a));
        assert_eq!(trail.go(true), None);
        assert_eq!(trail.go(false), Some(b));
        trail.visit(b, d);
        assert!(!trail.can_go(false));
        assert_eq!(trail.go(true), Some(b));
    }

    #[test]
    fn the_trail_is_bounded_and_the_same_address_differs_by_space() {
        let memory = |process| {
            Place::Memory(MemoryPlace {
                address: 8,
                physical: false,
                process,
            })
        };
        let mut trail = Trail::default();
        trail.visit(memory(None), memory(Some((1, 0x1000))));
        assert!(trail.can_go(true));
        for address in 0..200 {
            trail.visit(memory(None), Place::Instruction(address));
        }
        assert_eq!(trail.places.len(), MAX_PLACES);
        assert_eq!(trail.go(true), Some(Place::Instruction(198)));
    }
}
