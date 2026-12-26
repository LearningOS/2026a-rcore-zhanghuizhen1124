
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

    /// Determine whether the requesting thread can finish under the current
    /// resource requests. Threads without a pending request can finish first.
    fn can_finish(&self, target: usize) -> bool {
        let mut work = self.available.clone();
        let mut unfinished = BTreeSet::new();
        unfinished.extend(self.held.keys().map(|&(tid, _)| tid));
        unfinished.extend(self.waiting.keys().copied());
        loop {
            let next = unfinished.iter().copied().find(|tid| {
                self.waiting.get(tid).map_or(true, |resource|
                    work.get(resource).copied().unwrap_or(0) > 0)
            });
            let Some(tid) = next else { return !unfinished.contains(&target); };
            if tid == target { return true; }
            unfinished.remove(&tid);
            for (&(owner, resource), &count) in &self.held {
                if owner == tid { *work.entry(resource).or_default() += count; }
            }
        }
    }

    /// Reserve an available resource or check the proposed pending request.
    pub fn request(&mut self, tid: usize, resource: Resource) -> bool {
        if self.available.get(&resource).copied().unwrap_or(0) > 0 {
            *self.available.entry(resource).or_default() -= 1;
            *self.held.entry((tid, resource)).or_default() += 1;
            return true;
        }
        self.waiting.insert(tid, resource);
        if self.enabled && !self.can_finish(tid) {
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
