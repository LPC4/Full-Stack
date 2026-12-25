//! Control-flow facts for one function: edges, reachability and dominators.

use crate::{IrFunction, IrTerminator};
use std::collections::HashMap;

/// Blocks are numbered by position; the entry is block 0. Edges to unknown labels are dropped.
pub struct Cfg {
    predecessors: Vec<Vec<usize>>,
    // Position in reverse postorder, or `None` for a block the entry cannot reach.
    order: Vec<Option<usize>>,
    immediate_dominators: Vec<Option<usize>>,
}

impl Cfg {
    pub fn new(function: &IrFunction) -> Self {
        let labels = function
            .blocks
            .iter()
            .enumerate()
            .map(|(index, block)| (block.label.0.as_str(), index))
            .collect::<HashMap<_, _>>();
        let successors = function
            .blocks
            .iter()
            .map(|block| {
                let targets = match &block.terminator {
                    Some(IrTerminator::Jump(target)) => vec![target],
                    Some(IrTerminator::Branch {
                        then_label,
                        else_label,
                        ..
                    }) if then_label == else_label => vec![then_label],
                    Some(IrTerminator::Branch {
                        then_label,
                        else_label,
                        ..
                    }) => vec![then_label, else_label],
                    _ => Vec::new(),
                };
                targets
                    .into_iter()
                    .filter_map(|target| labels.get(target.0.as_str()).copied())
                    .collect()
            })
            .collect::<Vec<Vec<usize>>>();
        Self::from_successors(&successors)
    }

    fn from_successors(successors: &[Vec<usize>]) -> Self {
        let mut predecessors = vec![Vec::new(); successors.len()];
        for (block, targets) in successors.iter().enumerate() {
            for &target in targets {
                predecessors[target].push(block);
            }
        }
        let reverse_postorder = reverse_postorder(successors);
        let mut order = vec![None; successors.len()];
        for (position, &block) in reverse_postorder.iter().enumerate() {
            order[block] = Some(position);
        }
        let immediate_dominators = immediate_dominators(&predecessors, &reverse_postorder, &order);
        Self {
            predecessors,
            order,
            immediate_dominators,
        }
    }

    /// Blocks that branch here, each listed once, in block order.
    pub fn predecessors(&self, block: usize) -> &[usize] {
        &self.predecessors[block]
    }

    pub fn is_reachable(&self, block: usize) -> bool {
        self.order[block].is_some()
    }

    /// Whether every path from the entry to `block` passes `dominator`; a block dominates itself.
    /// Always false when either block is unreachable.
    pub fn dominates(&self, dominator: usize, block: usize) -> bool {
        if !self.is_reachable(dominator) || !self.is_reachable(block) {
            return false;
        }
        let mut current = block;
        loop {
            if current == dominator {
                return true;
            }
            match self.immediate_dominators[current] {
                Some(next) => current = next,
                None => return false,
            }
        }
    }
}

// Iterative, because generated functions can nest deeper than the native stack allows.
fn reverse_postorder(successors: &[Vec<usize>]) -> Vec<usize> {
    let mut order = Vec::with_capacity(successors.len());
    if successors.is_empty() {
        return order;
    }
    let mut visited = vec![false; successors.len()];
    visited[0] = true;
    let mut stack = vec![(0, 0)];
    while let Some((block, next)) = stack.last_mut() {
        if let Some(&target) = successors[*block].get(*next) {
            *next += 1;
            if !visited[target] {
                visited[target] = true;
                stack.push((target, 0));
            }
        } else {
            order.push(*block);
            stack.pop();
        }
    }
    order.reverse();
    order
}

// Cooper, Harvey and Kennedy: "A Simple, Fast Dominance Algorithm".
fn immediate_dominators(
    predecessors: &[Vec<usize>],
    reverse_postorder: &[usize],
    order: &[Option<usize>],
) -> Vec<Option<usize>> {
    // By reverse-postorder position, where a dominator always has the smaller number.
    let mut dominators: Vec<Option<usize>> = vec![None; reverse_postorder.len()];
    if let Some(entry) = dominators.first_mut() {
        *entry = Some(0);
    }
    let mut changed = true;
    while changed {
        changed = false;
        for (position, &block) in reverse_postorder.iter().enumerate().skip(1) {
            let mut nearest: Option<usize> = None;
            for predecessor in predecessors[block].iter().filter_map(|&block| order[block]) {
                if dominators[predecessor].is_none() {
                    continue;
                }
                nearest = Some(nearest.map_or(predecessor, |other| {
                    common_dominator(&dominators, predecessor, other)
                }));
            }
            if dominators[position] != nearest {
                dominators[position] = nearest;
                changed = true;
            }
        }
    }
    let mut by_block = vec![None; predecessors.len()];
    for (position, &block) in reverse_postorder.iter().enumerate().skip(1) {
        by_block[block] = dominators[position].map(|dominator| reverse_postorder[dominator]);
    }
    by_block
}

fn common_dominator(dominators: &[Option<usize>], mut left: usize, mut right: usize) -> usize {
    while left != right {
        let deeper = if left > right { &mut left } else { &mut right };
        *deeper = dominators[*deeper].unwrap_or(0);
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reaches(successors: &[Vec<usize>], target: usize, without: Option<usize>) -> bool {
        let mut seen = vec![false; successors.len()];
        let mut pending = vec![0];
        while let Some(block) = pending.pop() {
            if Some(block) == without || std::mem::replace(&mut seen[block], true) {
                continue;
            }
            pending.extend(&successors[block]);
        }
        seen[target]
    }

    // Every graph of four blocks with at most two successors and no edge into the entry.
    #[test]
    fn dominators_match_the_definition_on_all_small_graphs() {
        let mut choices = vec![Vec::new()];
        for first in 1..4 {
            choices.push(vec![first]);
            choices.extend(
                (1..4)
                    .filter(|&s| s != first)
                    .map(|second| vec![first, second]),
            );
        }
        let count = choices.len();
        for graph in 0..count.pow(4) {
            let successors = (0..4)
                .map(|block| choices[graph / count.pow(block) % count].clone())
                .collect::<Vec<_>>();
            let cfg = Cfg::from_successors(&successors);
            for block in 0..4 {
                let reachable = reaches(&successors, block, None);
                assert_eq!(cfg.is_reachable(block), reachable, "{successors:?}");
                for dominator in 0..4 {
                    let expected = reachable
                        && reaches(&successors, dominator, None)
                        && !reaches(&successors, block, Some(dominator));
                    assert_eq!(
                        cfg.dominates(dominator, block),
                        expected,
                        "{dominator} over {block} in {successors:?}"
                    );
                }
            }
        }
    }
}
