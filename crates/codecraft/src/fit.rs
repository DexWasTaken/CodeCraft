//! How typed letters fit a name: `gUN`, `gun` and `getU` all find `getUserName`.

/// How well it fits, best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    Whole,
    /// The name starts with it.
    Start,
    /// The same in other case.
    StartAnyCase,
    /// It has parts of the name, from its start on.
    Parts,
    /// The same, from somewhere else on.
    Inside,
}

/// Compare `typed` with `name`. Returns the characters of the name it stands for, too.
pub fn fit(typed: &str, name: &str) -> Option<(Fit, Vec<usize>)> {
    let len = typed.chars().count();
    if name.starts_with(typed) {
        let whole = name.len() == typed.len() && len > 0;
        return Some((if whole { Fit::Whole } else { Fit::Start }, (0..len).collect()));
    }
    // Most names stop here.
    let mut rest = name.chars();
    if !typed.chars().all(|t| rest.any(|n| same(t, n))) {
        return None;
    }
    let typed: Vec<char> = typed.chars().collect();
    let name: Vec<char> = name.chars().collect();
    if typed.len() <= name.len() && typed.iter().zip(&name).all(|(t, n)| same(*t, *n)) {
        return Some((Fit::StartAnyCase, (0..len).collect()));
    }
    let mut marks = Vec::new();
    let mut dead = vec![false; typed.len() * (name.len() + 1)];
    let found = (0..name.len()).filter(|i| starts_part(&name, *i)).any(|i| {
        marks.clear();
        same(typed[0], name[i]) && {
            marks.push(i);
            follow(&typed, &name, 1, i + 1, &mut marks, &mut dead)
        }
    });
    let fit = if marks.first() == Some(&0) { Fit::Parts } else { Fit::Inside };
    found.then_some((fit, marks))
}

/// Place the letters from `t` on at or after `n`: each goes right there or starts a later part.
fn follow(typed: &[char], name: &[char], t: usize, n: usize, marks: &mut Vec<usize>, dead: &mut [bool]) -> bool {
    let Some(&c) = typed.get(t) else { return true };
    let known = t * (name.len() + 1) + n;
    if dead[known] {
        return false;
    }
    for i in (n..name.len()).filter(|i| *i == n || starts_part(name, *i)) {
        if same(c, name[i]) {
            marks.push(i);
            if follow(typed, name, t + 1, i + 1, marks, dead) {
                return true;
            }
            marks.pop();
        }
    }
    dead[known] = true;
    false
}

fn same(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

/// Whether a part of the name starts here, such as `N` in `userName` and `n` in `user_name`.
fn starts_part(name: &[char], i: usize) -> bool {
    let Some(before) = i.checked_sub(1).map(|b| name[b]) else { return true };
    let c = name[i];
    !c.is_alphanumeric()
        || !before.is_alphanumeric()
        || (c.is_uppercase() && (!before.is_uppercase() || name.get(i + 1).is_some_and(|n| n.is_lowercase())))
        || (c.is_numeric() && !before.is_numeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_of_a_name_find_it() {
        for typed in ["gUN", "gun", "getU", "getname", "geuna", "name", "usna"] {
            assert!(fit(typed, "getUserName").is_some(), "{typed}");
        }
        for typed in ["gx", "ser", "ame", "getUserNames", "nu"] {
            assert!(fit(typed, "getUserName").is_none(), "{typed}");
        }
        assert_eq!(fit("pj", "parseJSON").map(|f| f.1), Some(vec![0, 5]));
        assert_eq!(fit("bc", "background-color").map(|f| f.1), Some(vec![0, 11]));
        assert!(fit(&"a".repeat(30), &"a_".repeat(29)).is_none());
    }

    #[test]
    fn closer_fits_go_first() {
        let names = ["user", "userName", "User", "useSomeRef", "getUser"];
        let fits: Vec<Fit> = names.iter().filter_map(|n| Some(fit("user", n)?.0)).collect();
        assert_eq!(fits, [Fit::Whole, Fit::Start, Fit::StartAnyCase, Fit::Parts, Fit::Inside]);
        assert_eq!(fit("", "x"), Some((Fit::Start, vec![])));
    }
}
