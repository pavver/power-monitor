//! Changes to the list of automations, before it is stored.

use autotext::automation::{Automation, MAX_AUTOMATIONS};

use super::TextsError;

/// Puts `automation` at `index`, in place of the one there, or with no
/// index at the end, while there is room.
pub fn place_automation(
    list: &mut Vec<Automation>,
    index: Option<usize>,
    automation: Automation,
) -> Result<(), TextsError> {
    match index {
        Some(i) => *list.get_mut(i).ok_or(TextsError::MissingField("index"))? = automation,
        None if list.len() >= MAX_AUTOMATIONS => return Err(TextsError::TooManyAutomations),
        None => list.push(automation),
    }
    Ok(())
}

/// Takes the automation at `index` out of the list.
pub fn remove_automation(list: &mut Vec<Automation>, index: usize) -> Result<(), TextsError> {
    if index >= list.len() {
        return Err(TextsError::MissingField("index"));
    }
    list.remove(index);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use autotext::automation::{Action, Trigger};

    fn every(seconds: u32) -> Automation {
        Automation {
            trigger: Trigger::Every { seconds },
            conditions: Vec::new(),
            action: Action::Send,
            text: String::new(),
        }
    }

    #[test]
    fn an_index_replaces_and_none_adds_while_there_is_room() {
        let mut list = vec![every(1), every(2)];
        assert_eq!(place_automation(&mut list, Some(1), every(20)), Ok(()));
        assert_eq!(list, vec![every(1), every(20)]);
        assert_eq!(
            place_automation(&mut list, Some(2), every(3)),
            Err(TextsError::MissingField("index"))
        );
        assert_eq!(place_automation(&mut list, None, every(3)), Ok(()));
        assert_eq!(list.len(), 3);
        list.resize(MAX_AUTOMATIONS, every(9));
        assert_eq!(
            place_automation(&mut list, None, every(4)),
            Err(TextsError::TooManyAutomations)
        );
        assert_eq!(list.len(), MAX_AUTOMATIONS);
    }

    #[test]
    fn removing_needs_an_automation_at_the_index() {
        let mut list = vec![every(1), every(2)];
        assert_eq!(
            remove_automation(&mut list, 2),
            Err(TextsError::MissingField("index"))
        );
        assert_eq!(remove_automation(&mut list, 0), Ok(()));
        assert_eq!(list, vec![every(2)]);
    }
}
