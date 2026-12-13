/// The "How stacks work" help, linked from both home screens: (title, text).
pub const HOW_STACKS_WORK: [(&str, &str); 4] = [
    (
        "Merging upward",
        "A stack is a chain of branches, each built on the one below, with its own PR \
         against that branch. When a branch gets new commits, stak merges it into the \
         branch above, then that one into the next, up to the top. Nothing is rebased \
         and nothing is force-pushed, so reviewers' comments and teammates' copies stay valid.",
    ),
    (
        "Syncing",
        "A stack is out of sync when a branch is missing commits from the branch below it. \
         Sync merges from the lowest such branch to the top, one merge per branch, and \
         goes back to the branch you started on when it is done.",
    ),
    (
        "Conflicts",
        "If a merge conflicts, the sync pauses on that branch. Fix the files in your \
         editor, check again, and continue: stak stages the fixed files and offers the \
         merge commit. You can quit and come back later, or abort to put every branch \
         back where it was.",
    ),
    (
        "Finish",
        "Finish pushes the branches that changed, never with force, and makes GitHub match \
         the stack: one PR per branch, each on the branch below, with a map of the stack \
         in every description. If someone else pushed to a branch, Finish stops first and \
         asks you to fetch and sync.",
    ),
];
