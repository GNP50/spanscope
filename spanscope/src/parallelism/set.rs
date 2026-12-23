//! Sets of call positions under one caller.

/// Fixed-size bit set.
#[derive(Clone, Debug)]
pub(crate) struct Set(Vec<u64>);

impl Set {
    pub(crate) fn new(len: usize) -> Self {
        Self(vec![0; len.div_ceil(64)])
    }

    pub(crate) fn insert(&mut self, position: usize) {
        self.0[position / 64] |= 1 << (position % 64);
    }

    pub(crate) fn contains(&self, position: usize) -> bool {
        self.0[position / 64] & (1 << (position % 64)) != 0
    }

    pub(crate) fn extend(&mut self, other: &Self) {
        for (word, other) in self.0.iter_mut().zip(&other.0) {
            *word |= other;
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        let words = self.0.iter().enumerate();
        words.flat_map(|(index, &word)| {
            let bits = (0..64).filter(move |bit| word & (1 << bit) != 0);
            bits.map(move |bit| index * 64 + bit)
        })
    }

    /// Number of positions in this set, in `other`, and in `third` if given.
    pub(crate) fn common(&self, other: &Self, third: Option<&Self>) -> u64 {
        let words = self.0.iter().zip(&other.0).enumerate();
        words
            .map(|(index, (word, other))| {
                let third = third.map_or(u64::MAX, |third| third.0[index]);
                u64::from((word & other & third).count_ones())
            })
            .sum()
    }

    pub(crate) fn first_common(&self, other: &Self) -> Option<usize> {
        let mut words = self.0.iter().zip(&other.0).enumerate();
        words.find_map(|(index, (word, other))| {
            let common = word & other;
            (common != 0).then(|| index * 64 + common.trailing_zeros() as usize)
        })
    }
}
