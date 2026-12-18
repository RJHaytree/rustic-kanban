//! Small dialogs shared by projects, columns and cards: ask for a name, and
//! confirm a deletion.

use std::rc::Rc;

use gpui_kit::component::{
    WindowExt as _,
    button::ButtonVariant,
    dialog::DialogButtonProps,
    input::{Input, InputState},
};
use gpui_kit::*;

/// What a name dialog does with the trimmed, non-empty name.
pub(crate) type OnName = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// What a confirmation does when the user commits.
pub(crate) type OnConfirm = Rc<dyn Fn(&mut Window, &mut App)>;

/// The words of a name dialog.
pub(crate) struct NameDialog {
    pub(crate) heading: SharedString,
    pub(crate) ok_text: &'static str,
    pub(crate) placeholder: &'static str,
    /// The current name, when renaming.
    pub(crate) initial: Option<String>,
}

/// Asks for a name. The field is focused, Enter commits, and an empty name keeps
/// the dialog open.
pub(crate) fn ask_for_name(words: NameDialog, on_save: OnName, window: &mut Window, cx: &mut App) {
    let NameDialog {
        heading,
        ok_text,
        placeholder,
        initial,
    } = words;
    let name = cx.new(|cx| {
        let state = InputState::new(window, cx).placeholder(placeholder);
        match initial {
            Some(initial) => state.default_value(initial),
            None => state,
        }
    });
    name.update(cx, |name, cx| name.focus(window, cx));

    window.open_dialog(cx, move |dialog, _, _| {
        let (name, on_save) = (name.clone(), on_save.clone());
        dialog
            .title(heading.clone())
            .child(Input::new(&name))
            .button_props(
                DialogButtonProps::default()
                    .ok_text(ok_text)
                    .show_cancel(true)
                    .on_ok(move |_, window, cx| {
                        let value = name.read(cx).value().trim().to_owned();
                        if value.is_empty() {
                            return false;
                        }
                        on_save(&value, window, cx);
                        true
                    }),
            )
    });
}

/// Confirms a permanent deletion. The title names the object; the description
/// says what else goes with it. The commit button reads "Delete".
pub(crate) fn confirm_delete(
    title: SharedString,
    consequence: SharedString,
    on_delete: OnConfirm,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_alert_dialog(cx, move |alert, _, _| {
        let on_delete = on_delete.clone();
        alert
            .title(title.clone())
            .description(consequence.clone())
            .confirm()
            .ok_text("Delete")
            .ok_variant(ButtonVariant::Danger)
            .on_ok(move |_, window, cx| {
                on_delete(window, cx);
                true
            })
    });
}

/// "This can’t be undone.", preceded by what else is deleted, if anything.
pub(crate) fn deletion_consequence(cards: usize) -> SharedString {
    match cards {
        0 => "This can’t be undone.".into(),
        1 => "Its card will be deleted too. This can’t be undone.".into(),
        n => format!("Its {n} cards will be deleted too. This can’t be undone.").into(),
    }
}

#[cfg(test)]
mod tests {
    // Not `use super::*`: the glob would bring in `gpui_kit::test`, which shadows `#[test]`.
    use super::deletion_consequence;

    #[test]
    fn the_consequence_counts_the_cards() {
        assert_eq!(deletion_consequence(0), "This can’t be undone.");
        assert_eq!(
            deletion_consequence(1),
            "Its card will be deleted too. This can’t be undone."
        );
        assert_eq!(
            deletion_consequence(4),
            "Its 4 cards will be deleted too. This can’t be undone."
        );
    }
}
