use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// A chain of branches, each built on the one below, with the bottom one on
/// `base`. Each branch gets its own PR against the branch below it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stack {
    pub name: String,
    pub base: String,
    /// Bottom to top: `branches[0]` sits on `base`.
    pub branches: Vec<StackBranch>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackBranch {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    /// The commit the branch pointed at when stak last saw it. Lets stak offer
    /// to recreate the branch if it is deleted outside the app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_tip: Option<String>,
}

impl StackBranch {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            pr: None,
            last_tip: None,
        }
    }
}

impl Stack {
    pub fn new(name: impl Into<String>, base: impl Into<String>) -> Result<Self> {
        let stack = Self {
            name: name.into().trim().to_owned(),
            base: base.into().trim().to_owned(),
            branches: Vec::new(),
        };
        stack.validate()?;
        Ok(stack)
    }

    pub fn len(&self) -> usize {
        self.branches.len()
    }

    pub fn is_empty(&self) -> bool {
        self.branches.is_empty()
    }

    pub fn position(&self, branch: &str) -> Option<usize> {
        self.branches.iter().position(|b| b.name == branch)
    }

    pub fn contains(&self, branch: &str) -> bool {
        self.position(branch).is_some()
    }

    pub fn get(&self, branch: &str) -> Option<&StackBranch> {
        self.branches.iter().find(|b| b.name == branch)
    }

    pub fn top(&self) -> Option<&StackBranch> {
        self.branches.last()
    }

    /// The branch directly below `index`; the base for the bottom branch.
    pub fn parent_of(&self, index: usize) -> &str {
        match index {
            0 => &self.base,
            i => &self.branches[i - 1].name,
        }
    }

    /// The branch directly above `index`, if any.
    pub fn child_of(&self, index: usize) -> Option<&StackBranch> {
        self.branches.get(index + 1)
    }

    /// Adds a branch on top.
    pub fn push(&mut self, branch: impl Into<String>) -> Result<()> {
        self.insert(self.branches.len(), branch)
    }

    /// Puts a branch at `index`, 0 being the bottom.
    pub fn insert(&mut self, index: usize, branch: impl Into<String>) -> Result<()> {
        let branch = branch.into().trim().to_owned();
        self.check_new_name(&branch)?;
        if index > self.branches.len() {
            return Err(invalid(format!(
                "can't put {branch} at position {} of a stack of {}",
                index + 1,
                self.branches.len()
            )));
        }
        self.branches.insert(index, StackBranch::new(branch));
        Ok(())
    }

    pub fn remove(&mut self, branch: &str) -> Result<StackBranch> {
        let index = self.require(branch)?;
        Ok(self.branches.remove(index))
    }

    pub fn rename_branch(&mut self, old: &str, new: impl Into<String>) -> Result<()> {
        let index = self.require(old)?;
        let new = new.into().trim().to_owned();
        if new != old {
            self.check_new_name(&new)?;
        }
        self.branches[index].name = new;
        Ok(())
    }

    pub fn set_pr(&mut self, branch: &str, pr: Option<u64>) -> Result<()> {
        let index = self.require(branch)?;
        self.branches[index].pr = pr;
        Ok(())
    }

    /// Checks the rules every stack keeps: a name and a base, branch names
    /// that are set and unique, and no branch that is also the base.
    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            return Err(invalid("a stack needs a name".into()));
        }
        if self.base.trim().is_empty() {
            return Err(invalid(format!("stack {} needs a base branch", self.name)));
        }
        for (i, branch) in self.branches.iter().enumerate() {
            if branch.name.trim().is_empty() {
                return Err(invalid(format!(
                    "stack {} has a branch with no name",
                    self.name
                )));
            }
            if branch.name == self.base {
                return Err(invalid(format!(
                    "{} is the base of stack {}, so it can't also be in it",
                    branch.name, self.name
                )));
            }
            if self.branches[..i].iter().any(|b| b.name == branch.name) {
                return Err(invalid(format!(
                    "{} appears twice in stack {}",
                    branch.name, self.name
                )));
            }
        }
        Ok(())
    }

    fn require(&self, branch: &str) -> Result<usize> {
        self.position(branch)
            .ok_or_else(|| invalid(format!("{branch} is not in stack {}", self.name)))
    }

    fn check_new_name(&self, branch: &str) -> Result<()> {
        if branch.is_empty() {
            return Err(invalid("a branch needs a name".into()));
        }
        if branch == self.base {
            return Err(invalid(format!(
                "{branch} is the base of stack {}, so it can't also be in it",
                self.name
            )));
        }
        if self.contains(branch) {
            return Err(invalid(format!(
                "{branch} is already in stack {}",
                self.name
            )));
        }
        Ok(())
    }
}

fn invalid(message: String) -> Error {
    Error::InvalidStack(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checkout() -> Stack {
        let mut stack = Stack::new("Checkout redesign", "main").unwrap();
        for name in ["checkout-schema", "checkout-api", "checkout-validation"] {
            stack.push(name).unwrap();
        }
        stack
    }

    fn names(stack: &Stack) -> Vec<&str> {
        stack.branches.iter().map(|b| b.name.as_str()).collect()
    }

    #[test]
    fn parents_and_children() {
        let stack = checkout();
        assert_eq!(stack.parent_of(0), "main");
        assert_eq!(stack.parent_of(2), "checkout-api");
        assert_eq!(stack.child_of(0).unwrap().name, "checkout-api");
        assert!(stack.child_of(2).is_none());
        assert_eq!(stack.top().unwrap().name, "checkout-validation");
    }

    #[test]
    fn insert_remove_and_rename() {
        let mut stack = checkout();
        stack.insert(1, "checkout-types").unwrap();
        assert_eq!(
            names(&stack),
            [
                "checkout-schema",
                "checkout-types",
                "checkout-api",
                "checkout-validation"
            ]
        );

        let removed = stack.remove("checkout-api").unwrap();
        assert_eq!(removed.name, "checkout-api");
        assert_eq!(stack.parent_of(2), "checkout-types");

        stack
            .rename_branch("checkout-types", "checkout-models")
            .unwrap();
        assert!(stack.contains("checkout-models"));
        assert!(!stack.contains("checkout-types"));
    }

    #[test]
    fn keeps_pr_numbers_per_branch() {
        let mut stack = checkout();
        stack.set_pr("checkout-api", Some(413)).unwrap();
        assert_eq!(stack.get("checkout-api").unwrap().pr, Some(413));
        stack
            .rename_branch("checkout-api", "checkout-api-v2")
            .unwrap();
        assert_eq!(stack.get("checkout-api-v2").unwrap().pr, Some(413));
    }

    #[test]
    fn refuses_duplicates_and_the_base() {
        let mut stack = checkout();
        assert!(stack.push("checkout-api").is_err());
        assert!(stack.push("main").is_err());
        assert!(stack.push("  ").is_err());
        assert!(
            stack
                .rename_branch("checkout-api", "checkout-schema")
                .is_err()
        );
        assert!(stack.remove("nope").is_err());
        assert!(stack.insert(9, "far-away").is_err());
        assert_eq!(stack.len(), 3, "failed edits change nothing");
    }

    #[test]
    fn needs_a_name_and_a_base() {
        assert!(Stack::new("", "main").is_err());
        assert!(Stack::new("Ledger", " ").is_err());
    }

    #[test]
    fn validate_catches_hand_edited_data() {
        let mut stack = checkout();
        stack.branches.push(StackBranch::new("checkout-api"));
        assert!(stack.validate().is_err());

        let mut stack = checkout();
        stack.branches.push(StackBranch::new("main"));
        assert!(stack.validate().is_err());
    }
}
