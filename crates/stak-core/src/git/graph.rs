use std::collections::{BTreeMap, HashMap};

use super::Git;
use crate::Result;

/// How a repository's local branches contain one another, read with two git
/// commands however many branches there are. Asking git about each pair starts
/// a process per question, which takes minutes with a few hundred branches.
#[derive(Debug, Clone, Default)]
pub struct BranchGraph {
    /// Every local branch and the commit it points at.
    tips: BTreeMap<String, String>,
    /// Each branch's bit in a [`Set`].
    index: HashMap<String, usize>,
    /// For each branch, the branches that contain its tip.
    containing: Vec<Set>,
    /// For each of the bases asked about, how other branches relate to it.
    bases: HashMap<String, BaseCounts>,
}

#[derive(Debug, Clone)]
struct BaseCounts {
    /// Branches that share history with the base.
    related: Set,
    /// For each branch, its commits that the base lacks, merges left out.
    own: Vec<u32>,
}

impl BranchGraph {
    /// Reads the local branches. [`Self::distance`] works for the branches
    /// `is_base` picks.
    pub fn load(git: &Git, is_base: impl Fn(&str) -> bool) -> Result<Self> {
        let refs = git.run([
            "for-each-ref",
            "--format=%(objectname) %(refname)",
            "refs/heads",
        ])?;
        let tips: BTreeMap<String, String> = refs
            .lines()
            .filter_map(|line| {
                let (commit, name) = line.split_once(' ')?;
                let name = name.strip_prefix("refs/heads/")?;
                Some((name.to_owned(), commit.to_owned()))
            })
            .collect();
        if tips.is_empty() {
            return Ok(Self::default());
        }

        let count = tips.len();
        let mut containing = vec![Set::new(count); count];
        let mut bases: Vec<(usize, &String, BaseCounts)> = tips
            .keys()
            .enumerate()
            .filter(|(_, name)| is_base(name))
            .map(|(i, name)| {
                let counts = BaseCounts {
                    related: Set::new(count),
                    own: vec![0; count],
                };
                (i, name, counts)
            })
            .collect();
        let mut tips_at: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, commit) in tips.values().enumerate() {
            tips_at.entry(commit).or_default().push(i);
        }

        // Children come before their parents, so by the time a commit is
        // reached, every branch that contains it has been passed down to it.
        let log = git.run(["rev-list", "--topo-order", "--parents", "--branches", "--"])?;
        let mut pending: HashMap<&str, Set> = HashMap::new();
        for line in log.lines() {
            let mut commits = line.split(' ');
            let commit = commits.next().unwrap_or_default();
            let parents: Vec<&str> = commits.collect();

            let mut holders = pending.remove(commit).unwrap_or_else(|| Set::new(count));
            let here = tips_at.get(commit).map_or(&[][..], Vec::as_slice);
            for &i in here {
                holders.insert(i);
            }
            for &i in here {
                containing[i] = holders.clone();
            }
            for (base, _, counts) in &mut bases {
                if holders.contains(*base) {
                    counts.related.extend(&holders);
                } else if parents.len() < 2 {
                    for i in holders.iter() {
                        counts.own[i] += 1;
                    }
                }
            }
            for parent in parents {
                match pending.get_mut(parent) {
                    Some(set) => set.extend(&holders),
                    None => {
                        pending.insert(parent, holders.clone());
                    }
                }
            }
        }

        let bases = bases
            .into_iter()
            .map(|(_, name, counts)| (name.clone(), counts))
            .collect();
        Ok(Self {
            index: tips.keys().cloned().zip(0..).collect(),
            containing,
            bases,
            tips,
        })
    }

    /// Local branch names, sorted.
    pub fn branches(&self) -> impl Iterator<Item = &str> {
        self.tips.keys().map(String::as_str)
    }

    /// True when both branches point at the same commit.
    pub fn same_commit(&self, a: &str, b: &str) -> bool {
        self.tips.get(a) == self.tips.get(b)
    }

    /// True when `branch` has every commit of `other`.
    pub fn contains(&self, branch: &str, other: &str) -> bool {
        match (self.index.get(branch), self.index.get(other)) {
            (Some(&branch), Some(&other)) => self.containing[other].contains(branch),
            _ => false,
        }
    }

    /// How many commits `branch` has that `base` lacks, leaving out merges, or
    /// `None` when their histories never meet.
    pub fn distance(&self, branch: &str, base: &str) -> Option<u32> {
        let branch = *self.index.get(branch)?;
        let counts = self.bases.get(base)?;
        counts.related.contains(branch).then(|| counts.own[branch])
    }
}

/// A set of branches, one bit each.
#[derive(Debug, Clone)]
struct Set(Vec<u64>);

impl Set {
    fn new(size: usize) -> Self {
        Self(vec![0; size.div_ceil(64)])
    }

    fn insert(&mut self, i: usize) {
        self.0[i / 64] |= 1 << (i % 64);
    }

    fn contains(&self, i: usize) -> bool {
        self.0[i / 64] >> (i % 64) & 1 == 1
    }

    fn extend(&mut self, other: &Self) {
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            *a |= b;
        }
    }

    fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().enumerate().flat_map(|(word, &bits)| {
            std::iter::successors(Some(bits), |b| Some(b & b.wrapping_sub(1)))
                .take_while(|b| *b != 0)
                .map(move |b| word * 64 + b.trailing_zeros() as usize)
        })
    }
}
