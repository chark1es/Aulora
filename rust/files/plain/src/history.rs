//! Steps that are undone and redone a group at a time. The caller names the
//! group: everything typed in one go, say, or one press of a button.

struct Group<T> {
    id: u64,
    steps: Vec<T>,
    cost: usize,
}

pub(crate) struct History<T> {
    past: Vec<Group<T>>,
    future: Vec<Group<T>>,
    /// What the groups in `past` cost together.
    cost: usize,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        Self {
            past: Vec::new(),
            future: Vec::new(),
            cost: 0,
        }
    }
}

impl<T> History<T> {
    /// Adds a step that was just made. What had been undone can't come back.
    pub fn push(&mut self, id: u64, step: T, cost: usize) {
        self.future.clear();
        self.cost += cost;
        match self.past.last_mut().filter(|group| group.id == id) {
            Some(group) => {
                group.steps.push(step);
                group.cost += cost;
            }
            None => self.past.push(Group {
                id,
                steps: vec![step],
                cost,
            }),
        }
    }

    /// Forgets the oldest groups until the rest cost no more than `most`. The
    /// newest always stays.
    pub fn trim(&mut self, most: usize) {
        let mut gone = 0;
        while self.cost > most && gone + 1 < self.past.len() {
            self.cost -= self.past[gone].cost;
            gone += 1;
        }
        self.past.drain(..gone);
    }

    /// The steps to take back, in the order they were made.
    pub fn undo(&mut self) -> Option<&[T]> {
        let group = self.past.pop()?;
        self.cost -= group.cost;
        self.future.push(group);
        self.future.last().map(|group| group.steps.as_slice())
    }

    /// The steps to make again, in the order they were made.
    pub fn redo(&mut self) -> Option<&[T]> {
        let group = self.future.pop()?;
        self.cost += group.cost;
        self.past.push(group);
        self.past.last().map(|group| group.steps.as_slice())
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// Every step that stands, oldest first.
    pub fn standing(&self) -> impl Iterator<Item = &T> {
        self.past.iter().flat_map(|group| &group.steps)
    }
}
