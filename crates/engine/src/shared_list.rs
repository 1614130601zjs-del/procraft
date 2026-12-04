//! A list that only grows at its end and copies without copying what it holds.

use std::sync::Arc;

/// How many of a list's newest items a copy of it copies at most, while no other copy is held.
const OWN_MOST: usize = 256;

/// A list that only grows at its end, whose copies share all but its newest items: a copy costs
/// the same however long the list (a stroke's look ahead copies its builder every frame, and
/// what the stroke keeps of every sample grew that copy with the stroke). The newest items, up to
/// [`OWN_MOST`], are the list's own; they join the shared ones once no copy holds those (a copy
/// held on keeps them from joining, and the list copies as a plain one would until it is let go).
#[derive(Clone, Debug)]
pub(crate) struct SharedList<T> {
    shared: Arc<Vec<T>>,
    own: Vec<T>,
}

impl<T> Default for SharedList<T> {
    fn default() -> Self {
        Self { shared: Arc::new(Vec::new()), own: Vec::new() }
    }
}

impl<T> SharedList<T> {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn len(&self) -> usize {
        self.shared.len() + self.own.len()
    }

    pub(crate) fn get(&self, i: usize) -> Option<&T> {
        match i.checked_sub(self.shared.len()) {
            None => self.shared.get(i),
            Some(j) => self.own.get(j),
        }
    }

    pub(crate) fn first(&self) -> Option<&T> {
        self.shared.first().or_else(|| self.own.first())
    }

    pub(crate) fn last(&self) -> Option<&T> {
        self.own.last().or_else(|| self.shared.last())
    }

    pub(crate) fn push(&mut self, item: T) {
        self.own.push(item);
        if self.own.len() >= OWN_MOST
            && let Some(shared) = Arc::get_mut(&mut self.shared)
        {
            shared.append(&mut self.own);
        }
    }

    /// The items, oldest first.
    pub(crate) fn iter(&self) -> impl DoubleEndedIterator<Item = &T> + Clone {
        self.shared.iter().chain(self.own.iter())
    }

    /// How many items from the start `before` holds for, as a slice's `partition_point`: `before`
    /// must hold for all the items up to some place and for none after.
    pub(crate) fn partition_point(&self, before: impl Fn(&T) -> bool) -> usize {
        let i = self.shared.partition_point(&before);
        if i < self.shared.len() { i } else { i + self.own.partition_point(&before) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list answers as a plain one holding the same items does, at every length up to several
    /// times what it keeps as its own, with a copy held (so nothing joins the shared items) and
    /// without; and a copy that grows on leaves the list it was made from as it was.
    #[test]
    fn a_shared_list_answers_as_a_plain_one_does() {
        for held in [false, true] {
            let mut list = SharedList::new();
            let mut plain: Vec<u32> = Vec::new();
            let mut copies = Vec::new();
            for n in 0..(OWN_MOST as u32 * 3 + 7) {
                assert_eq!(list.len(), plain.len());
                assert_eq!(list.first(), plain.first());
                assert_eq!(list.last(), plain.last());
                assert!(list.iter().eq(plain.iter()) && list.iter().rev().eq(plain.iter().rev()));
                for at in [0, n / 2, n.saturating_sub(1), n, n + 1] {
                    assert_eq!(list.get(at as usize), plain.get(at as usize));
                    let bound = at * 2;
                    assert_eq!(list.partition_point(|&x| x < bound), plain.partition_point(|&x| x < bound), "{n} {at}");
                }
                if n % 97 == 0 {
                    let mut copy = list.clone();
                    copy.push(u32::MAX);
                    assert_eq!(copy.len(), plain.len() + 1);
                    assert!(copy.iter().take(plain.len()).eq(plain.iter()) && copy.last() == Some(&u32::MAX));
                    if held {
                        copies.push(copy);
                    }
                }
                list.push(n * 2);
                plain.push(n * 2);
            }
            assert!(list.iter().eq(plain.iter()));
            // (what a copy shares is what the list held when it was made)
            assert_eq!(copies.is_empty(), !held);
            assert_eq!(list.own.len() < OWN_MOST, !held, "items join the shared ones only while no copy holds them");
        }
    }
}
