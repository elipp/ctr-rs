//! A set of kart slots. An array of words and not a `u128`, which ends at 128 karts.

/// Slots 0 to 255: every `Driver::driver_id`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SlotSet([u128; 2]);

impl SlotSet {
    pub fn insert(&mut self, slot: usize) {
        self.0[slot / 128] |= 1 << (slot % 128);
    }

    pub fn contains(&self, slot: usize) -> bool {
        self.0
            .get(slot / 128)
            .is_some_and(|word| word & 1 << (slot % 128) != 0)
    }
}

impl FromIterator<usize> for SlotSet {
    fn from_iter<I: IntoIterator<Item = usize>>(slots: I) -> SlotSet {
        let mut set = SlotSet::default();
        for slot in slots {
            set.insert(slot);
        }
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_holds_just_the_slots_put_in() {
        let set: SlotSet = [0, 127, 128, 255].into_iter().collect();
        let held: Vec<usize> = (0..400).filter(|&s| set.contains(s)).collect();
        assert_eq!(held, [0, 127, 128, 255]);
    }
}
