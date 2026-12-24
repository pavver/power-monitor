//! Stored templates that a template calls as `{@name}`, and the checks
//! that keep the calls from going round in a circle or too deep.

use std::fmt;

use crate::template::MAX_DEPTH;

/// Validates a template name: 1 to 15 bytes of `[a-z0-9_]`.
pub fn template_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 15
        && text
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_'))
}

/// Read-only access to stored templates.
pub trait Library {
    /// Calls `with` once with the template's text and returns `true`,
    /// or returns `false` when there is no such template.
    fn read(&self, name: &str, with: &mut dyn FnMut(&str)) -> bool;
}

/// A library with no templates.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoTemplates;

impl Library for NoTemplates {
    fn read(&self, _name: &str, _with: &mut dyn FnMut(&str)) -> bool {
        false
    }
}

impl Library for [(&str, &str)] {
    fn read(&self, name: &str, with: &mut dyn FnMut(&str)) -> bool {
        if let Some((_, text)) = self.iter().find(|(k, _)| *k == name) {
            with(text);
            true
        } else {
            false
        }
    }
}

impl<const N: usize> Library for [(&str, &str); N] {
    fn read(&self, name: &str, with: &mut dyn FnMut(&str)) -> bool {
        self.as_slice().read(name, with)
    }
}

impl<T: Library + ?Sized> Library for &T {
    fn read(&self, name: &str, with: &mut dyn FnMut(&str)) -> bool {
        (**self).read(name, with)
    }
}

/// Errors detected when checking template call hierarchies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallError {
    Cycle(Vec<String>),
    TooDeep(Vec<String>),
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CallError::Cycle(chain) => {
                write!(
                    f,
                    "шаблони викликають один одного по колу: {}",
                    chain.join(" → ")
                )
            }
            CallError::TooDeep(chain) => {
                write!(
                    f,
                    "забагато вкладених викликів: {} (можна {})",
                    chain.join(" → "),
                    MAX_DEPTH
                )
            }
        }
    }
}

/// The template names `template` calls, in order, including those in
/// sections whatever their condition.
pub fn calls(template: &str) -> Vec<&str> {
    let mut names = Vec::new();
    crate::template::each_call(template, &mut |name| names.push(name));
    names
}

/// Checks that saving `name` with `text` does not create a cycle or a call chain deeper than `MAX_DEPTH`.
///
/// `text` is the new text for `name` (it replaces whatever `library` holds for `name`).
/// Other templates called by `text` are read depth-first from `library`; stops at the first fault.
///
/// Note: a message (event) text is not a template, so it is depth 0 and its calls can be checked
/// with this function by passing a name that no template can have (e.g. `""`).
pub fn check_calls(name: &str, text: &str, library: &dyn Library) -> Result<(), CallError> {
    let mut chain: Vec<String> = Vec::new();
    if !name.is_empty() {
        chain.push(name.to_string());
    }
    check_calls_inner(text, library, &mut chain, &mut Vec::new())
}

/// `checked`: each template already checked whole, and the longest chain
/// it was checked at. Any cycle reachable from it was found then; a chain
/// no longer than that one is no deeper: no need to read it again.
fn check_calls_inner(
    text: &str,
    library: &dyn Library,
    chain: &mut Vec<String>,
    checked: &mut Vec<(String, usize)>,
) -> Result<(), CallError> {
    for called in calls(text) {
        let at = chain.len() + 1;
        if checked
            .iter()
            .any(|(name, len)| name == called && at <= *len)
        {
            continue;
        }
        if let Some(pos) = chain.iter().position(|n| n == called) {
            let mut cycle = chain[pos..].to_vec();
            cycle.push(called.to_string());
            return Err(CallError::Cycle(cycle));
        }

        chain.push(called.to_string());
        if chain.len() > MAX_DEPTH {
            return Err(CallError::TooDeep(chain.clone()));
        }

        // A template the library does not have has no calls to check.
        let mut err = None;
        library.read(called, &mut |callee_text| {
            err = check_calls_inner(callee_text, library, chain, checked).err();
        });

        chain.pop();

        if let Some(e) = err {
            return Err(e);
        }
        checked.retain(|(name, _)| name != called);
        checked.push((called.to_string(), at));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `library` answers for `name`: whether it has it, and the text.
    fn lookup(library: &dyn Library, name: &str) -> (bool, Option<String>) {
        let mut text = None;
        let found = library.read(name, &mut |t| text = Some(t.to_string()));
        (found, text)
    }

    /// Counts the reads it answers.
    struct Counting<'a>(&'a [(&'a str, &'a str)], std::cell::Cell<usize>);

    impl Library for Counting<'_> {
        fn read(&self, name: &str, with: &mut dyn FnMut(&str)) -> bool {
            self.1.set(self.1.get() + 1);
            self.0.read(name, with)
        }
    }

    #[test]
    fn a_template_called_many_times_is_checked_once() {
        // Checked as written, each call read again: 64 * 64 * 64 reads, on
        // every start (the device reads its automations back).
        let fan = |name: &str| format!("{{@{name}}}").repeat(64);
        let (c, b) = (fan("d"), fan("c"));
        let lib = [("d", "x"), ("c", c.as_str()), ("b", b.as_str())];
        let counting = Counting(&lib, std::cell::Cell::new(0));
        assert_eq!(check_calls("a", &fan("b"), &counting), Ok(()));
        assert!(
            counting.1.get() <= 3 * MAX_DEPTH,
            "{} reads",
            counting.1.get()
        );
    }

    #[test]
    fn a_template_checked_under_one_caller_is_not_read_again_under_another() {
        let lib = [("b", "{@d}"), ("c", "{@d}"), ("d", "x")];
        let counting = Counting(&lib, std::cell::Cell::new(0));
        assert_eq!(check_calls("a", "{@b}{@c}", &counting), Ok(()));
        assert_eq!(counting.1.get(), 3, "b, d, c");
    }

    #[test]
    fn a_template_checked_already_does_not_vouch_for_another() {
        let lib = [("x", ""), ("y", "{@y}")];
        assert!(matches!(
            check_calls("a", "{@x}{@y}", &lib),
            Err(CallError::Cycle(_))
        ));
    }

    #[test]
    fn a_library_says_whether_it_has_the_template() {
        let lib = [("a", "x")];
        assert_eq!(lookup(&lib, "a"), (true, Some("x".into())));
        assert_eq!(lookup(&lib, "b"), (false, None));
        assert_eq!(lookup(&&lib[..], "b"), (false, None));
        assert_eq!(lookup(&NoTemplates, "a"), (false, None));
    }
}
