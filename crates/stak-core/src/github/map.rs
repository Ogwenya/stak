use crate::stack::Stack;

pub const START: &str = "<!-- stak:stack-map -->";
pub const END: &str = "<!-- /stak:stack-map -->";

/// The stack map for the PR of `current`: every PR in the stack, top to bottom,
/// with this one marked. GitHub links each `#number`.
pub fn render(stack: &Stack, current: &str) -> String {
    let mut lines = vec![
        START.to_owned(),
        format!("**Stack: {}**", stack.name),
        String::new(),
    ];
    for entry in stack.branches.iter().rev() {
        let label = match entry.pr {
            Some(number) => format!("#{number} `{}`", entry.name),
            None => format!("`{}`", entry.name),
        };
        lines.push(if entry.name == current {
            format!("- **{label}** ← this PR")
        } else {
            format!("- {label}")
        });
    }
    lines.push(format!("- `{}` (base)", stack.base));
    lines.push(String::new());
    lines.push("<sub>Merge from the bottom up. This list is kept up to date by stak.</sub>".into());
    lines.push(END.to_owned());
    lines.join("\n")
}

/// Puts `map` into a PR description: in place of the old map if there is one,
/// otherwise after the description. Everything else is left as written.
pub fn upsert(body: &str, map: &str) -> String {
    if let Some(start) = body.find(START) {
        if let Some(end) = body[start..].find(END) {
            let end = start + end + END.len();
            return format!("{}{map}{}", &body[..start], &body[end..]);
        }
    }
    let body = body.trim_end();
    if body.is_empty() {
        map.to_owned()
    } else {
        format!("{body}\n\n{map}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack() -> Stack {
        let mut stack = Stack::new("Checkout redesign", "main").unwrap();
        for (name, pr) in [
            ("checkout-ui", Some(415)),
            ("checkout-analytics", Some(417)),
            ("checkout-flags", None),
        ] {
            stack.push(name).unwrap();
            stack.set_pr(name, pr).unwrap();
        }
        stack
    }

    #[test]
    fn lists_the_stack_top_to_bottom_and_marks_this_pr() {
        let map = render(&stack(), "checkout-analytics");
        assert_eq!(
            map,
            "<!-- stak:stack-map -->
**Stack: Checkout redesign**

- `checkout-flags`
- **#417 `checkout-analytics`** ← this PR
- #415 `checkout-ui`
- `main` (base)

<sub>Merge from the bottom up. This list is kept up to date by stak.</sub>
<!-- /stak:stack-map -->"
        );
    }

    #[test]
    fn appends_to_a_description_once_then_replaces_in_place() {
        let first = upsert("Adds the summary card.\n", "MAP-1");
        assert_eq!(first, "Adds the summary card.\n\nMAP-1");

        let with_markers = upsert(
            &format!("Intro\n\n{START}\nold\n{END}\n\nFooter"),
            &format!("{START}\nnew\n{END}"),
        );
        assert_eq!(
            with_markers,
            format!("Intro\n\n{START}\nnew\n{END}\n\nFooter")
        );

        assert_eq!(upsert("", "MAP"), "MAP");
    }

    #[test]
    fn updating_twice_changes_nothing_the_second_time() {
        let map = render(&stack(), "checkout-ui");
        let once = upsert("Body", &map);
        assert_eq!(upsert(&once, &map), once);
    }
}
