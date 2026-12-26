
use alloc::collections::{BTreeMap, BTreeSet};

type Resource = (bool, usize);

/// Track resource ownership and pending requests for one process.
#[derive(Default)]
pub struct DeadlockState {
    enabled: bool,
    available: BTreeMap<Resource, usize>,
    held: BTreeMap<(usize, Resource), usize>,
    waiting: BTreeMap<usize, Resource>,
}

impl DeadlockState {
    /// Enable or disable deadlock checks.
    pub fn enable(&mut self, enabled: bool) { self.enabled = enabled; }

    /// Record the initial resource count.
    pub fn register(&mut self, resource: Resource, count: usize) {
        self.available.insert(resource, count);
    }

    fn blocked_chain(&self, tid: usize, target: usize, seen: &mut BTreeSet<usize>) -> bool {
        if tid == target { return true; }
        if !seen.insert(tid) { return false; }
        let resource = match self.waiting.get(&tid) { Some(r) => *r, None => return false };
        if self.available.get(&resource).copied().unwrap_or(0) > 0 { return false; }
        self.held.iter().any(|(&(owner, res), &count)|
            res == resource && count > 0 && self.blocked_chain(owner, target, seen))
    }

    /// Return false if waiting for this resource would close a dependency cycle.
    pub fn request(&mut self, tid: usize, resource: Resource) -> bool {
        if self.available.get(&resource).copied().unwrap_or(0) > 0 {
            *self.available.entry(resource).or_default() -= 1;
            *self.held.entry((tid, resource)).or_default() += 1;
            return true;
        }
        self.waiting.insert(tid, resource);
        if self.enabled && self.held.iter().any(|(&(owner, res), &count)|
            res == resource && count > 0 &&
            self.blocked_chain(owner, tid, &mut BTreeSet::new())) {
            self.waiting.remove(&tid);
            return false;
        }
        true
    }

    /// Complete a request after the underlying blocking operation returns.
    pub fn acquired(&mut self, tid: usize, resource: Resource) {
        if self.waiting.remove(&tid).is_some() {
            let available = self.available.entry(resource).or_default();
            *available = available.saturating_sub(1);
            *self.held.entry((tid, resource)).or_default() += 1;
        }
    }

    /// Record a released resource.
    pub fn release(&mut self, tid: usize, resource: Resource) {
        if let Some(count) = self.held.get_mut(&(tid, resource)) {
            if *count > 0 { *count -= 1; }
        }
        *self.available.entry(resource).or_default() += 1;
    }
}
