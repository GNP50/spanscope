//! Critical path and list scheduling of a weighted acyclic graph.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// Tasks with durations and the tasks that must finish before each of them.
#[derive(Debug, Default)]
pub(crate) struct Dag {
    durations: Vec<u64>,
    successors: Vec<Vec<usize>>,
    predecessors: Vec<usize>,
}

impl Dag {
    pub(crate) fn add(&mut self, duration: u64) -> usize {
        self.durations.push(duration);
        self.successors.push(Vec::new());
        self.predecessors.push(0);
        self.durations.len() - 1
    }

    pub(crate) fn order(&mut self, before: usize, after: usize) {
        self.successors[before].push(after);
        self.predecessors[after] += 1;
    }

    /// Time from the start of each task to the end of the graph, or `None` when
    /// the graph has a cycle.
    fn remaining(&self) -> Option<Vec<u64>> {
        let mut waiting = self.predecessors.clone();
        let mut order = (0..self.durations.len())
            .filter(|&task| waiting[task] == 0)
            .collect::<Vec<_>>();
        let mut next = 0;
        while let Some(&task) = order.get(next) {
            next += 1;
            for &successor in &self.successors[task] {
                waiting[successor] -= 1;
                if waiting[successor] == 0 {
                    order.push(successor);
                }
            }
        }
        if order.len() != self.durations.len() {
            return None;
        }
        let mut remaining = vec![0; self.durations.len()];
        for &task in order.iter().rev() {
            let successors = self.successors[task].iter();
            let after = successors.map(|&next| remaining[next]).max().unwrap_or(0);
            remaining[task] = self.durations[task] + after;
        }
        Some(remaining)
    }

    /// Longest path, which no number of cores can beat.
    pub(crate) fn critical_path(&self) -> Option<u64> {
        Some(self.remaining()?.into_iter().max().unwrap_or(0))
    }

    /// Finish time on `cores` cores when every free core takes the ready task
    /// with the longest remaining path.
    pub(crate) fn schedule(&self, cores: usize) -> Option<u64> {
        let remaining = self.remaining()?;
        let mut waiting = self.predecessors.clone();
        let mut ready = BinaryHeap::new();
        for task in (0..waiting.len()).filter(|&task| waiting[task] == 0) {
            ready.push((remaining[task], Reverse(task)));
        }
        let mut running = BinaryHeap::<Reverse<(u64, usize)>>::new();
        let mut now = 0;
        loop {
            while running.len() < cores {
                let Some((_, Reverse(task))) = ready.pop() else {
                    break;
                };
                running.push(Reverse((now + self.durations[task], task)));
            }
            let Some(Reverse((end, task))) = running.pop() else {
                return Some(now);
            };
            now = end;
            for &successor in &self.successors[task] {
                waiting[successor] -= 1;
                if waiting[successor] == 0 {
                    ready.push((remaining[successor], Reverse(successor)));
                }
            }
        }
    }
}

/// Finish time of independent jobs on `cores` cores, longest job first.
pub(crate) fn makespan(jobs: &mut [u64], cores: usize) -> u64 {
    jobs.sort_unstable_by_key(|&job| Reverse(job));
    let mut loads = BinaryHeap::from(vec![Reverse(0_u64); cores]);
    let mut latest = 0;
    for &job in jobs.iter() {
        let Reverse(load) = loads.pop().unwrap_or(Reverse(0));
        latest = latest.max(load + job);
        loads.push(Reverse(load + job));
    }
    latest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diamond() -> Dag {
        let mut dag = Dag::default();
        let tasks = [10, 30, 20, 5].map(|duration| dag.add(duration));
        for (before, after) in [(0, 1), (0, 2), (1, 3), (2, 3)] {
            dag.order(tasks[before], tasks[after]);
        }
        dag
    }

    #[test]
    fn a_diamond_needs_two_cores() {
        let dag = diamond();
        assert_eq!(dag.critical_path(), Some(45));
        assert_eq!(dag.schedule(1), Some(65));
        assert_eq!(dag.schedule(2), Some(45));
        assert_eq!(dag.schedule(16), Some(45));
    }

    #[test]
    fn cycles_have_no_schedule() {
        let mut dag = diamond();
        dag.order(3, 1);
        assert_eq!(dag.critical_path(), None);
        assert_eq!(dag.schedule(2), None);
        assert_eq!(Dag::default().schedule(2), Some(0));
    }

    #[test]
    fn independent_jobs_fill_the_cores() {
        assert_eq!(makespan(&mut [4, 1, 3, 2], 2), 5);
        assert_eq!(makespan(&mut [4, 1, 3, 2], 16), 4);
        assert_eq!(makespan(&mut [], 2), 0);
    }
}
