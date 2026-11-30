#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct CompletionSet(u8);

impl CompletionSet {
    pub(crate) const NONE: Self = Self(0);
    pub(crate) const NORMAL: Self = Self(1 << 0);
    pub(crate) const BREAK: Self = Self(1 << 1);
    pub(crate) const CONTINUE: Self = Self(1 << 2);
    pub(crate) const RETURN: Self = Self(1 << 3);
    pub(crate) const YIELD: Self = Self(1 << 4);
    pub(crate) const REPEATS: Self = Self(1 << 5);
    pub(crate) const LOOP_TAIL: Self = Self::NORMAL.union(Self::CONTINUE);

    pub(crate) const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub(crate) fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub(crate) fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub(crate) fn replace(self, from: Self, to: Self) -> Self {
        if self.intersects(from) {
            self.without(from).union(to)
        } else {
            self
        }
    }
}
