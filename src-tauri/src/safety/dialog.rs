//! Native confirmation dialogs raised from Rust (SAFETY.md S-4, UI_SPEC §6.3). The webview
//! can't fake or skip these. Tests use a scripted fake (TESTING.md §2).

use tauri::AppHandle;
use tauri_plugin_dialog::{
    DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};

pub trait ConfirmDialog: Send + Sync {
    /// Shows a native dialog and blocks until it closes. Returns true **only** if the user
    /// pressed `confirm_label`; closing the dialog or pressing `safe_label` returns false.
    /// Call from a blocking thread (`spawn_blocking`), never the async runtime.
    fn confirm(&self, title: &str, message: &str, safe_label: &str, confirm_label: &str) -> bool;
}

/// Which label goes in the plugin's first ("OK") and second ("Cancel") button slots.
///
/// Known limitation (SAFETY.md S-4): `tauri-plugin-dialog` 2.8 (on `rfd` 0.17) can't
/// choose the keyboard default button or the Escape button. What each platform does with
/// the two slots of `MessageDialogButtons::OkCancelCustom(first, second)`:
///
/// | | Enter (default button) | Escape / window close |
/// |---|---|---|
/// | macOS (`NSAlert`) | **first** slot | only a button titled exactly "Cancel" (any slot) gets Escape; otherwise Escape does nothing, and there is no close button |
/// | Windows (`TaskDialogIndirect`) | **first** slot | returns `Cancel`, which is neither label |
/// | Linux (GTK 3) | no default is set; whichever widget has focus | the plugin maps it to the **second** slot's label |
///
/// So the safe label goes first on macOS and Windows (Enter = safe; Escape = safe or
/// nothing) and second on Linux (Escape/close = safe; Enter depends on focus, which may be
/// the confirm button: a remaining gap). On every platform [`is_confirmed`] accepts only
/// the exact confirm label, so any other result (close, Escape, an unexpected value) is
/// the safe outcome. Closing the gap fully needs the plugin/rfd to expose the default and
/// cancel buttons (upstream change) or direct platform calls (a new dependency).
pub fn button_slots<'a>(safe_label: &'a str, confirm_label: &'a str) -> (&'a str, &'a str) {
    if cfg!(target_os = "linux") {
        (confirm_label, safe_label)
    } else {
        (safe_label, confirm_label)
    }
}

/// True only when the dialog reports the confirm button by its exact label. Equal labels
/// can't be told apart, so they never confirm.
pub fn is_confirmed(result: &MessageDialogResult, safe_label: &str, confirm_label: &str) -> bool {
    safe_label != confirm_label
        && matches!(result, MessageDialogResult::Custom(label) if label == confirm_label)
}

/// The real dialog via `tauri-plugin-dialog`. Buttons are placed by [`button_slots`] and
/// the result is read by [`is_confirmed`]: anything but a deliberate press of the confirm
/// button is the safe outcome.
pub struct TauriConfirmDialog(pub AppHandle);

impl ConfirmDialog for TauriConfirmDialog {
    fn confirm(&self, title: &str, message: &str, safe_label: &str, confirm_label: &str) -> bool {
        let (first, second) = button_slots(safe_label, confirm_label);
        let result = self
            .0
            .dialog()
            .message(message)
            .title(title)
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(
                first.to_string(),
                second.to_string(),
            ))
            .blocking_show_with_result();
        is_confirmed(&result, safe_label, confirm_label)
    }
}

#[cfg(any(test, feature = "coach-live-eval"))]
pub mod fake {
    use super::ConfirmDialog;
    use std::sync::Mutex;

    /// Answers from a script and records what it was shown.
    #[derive(Default)]
    pub struct FakeDialog {
        answers: Mutex<Vec<bool>>,
        pub shown: Mutex<Vec<(String, String)>>,
    }

    impl FakeDialog {
        pub fn answers(answers: impl IntoIterator<Item = bool>) -> Self {
            let mut v: Vec<bool> = answers.into_iter().collect();
            v.reverse();
            Self {
                answers: Mutex::new(v),
                shown: Mutex::new(vec![]),
            }
        }
    }

    impl ConfirmDialog for FakeDialog {
        fn confirm(&self, title: &str, message: &str, _: &str, _: &str) -> bool {
            self.shown
                .lock()
                .expect("lock")
                .push((title.to_string(), message.to_string()));
            self.answers.lock().expect("lock").pop().unwrap_or(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s4_only_the_exact_confirm_label_confirms() {
        let ok = |r: MessageDialogResult| is_confirmed(&r, "Keep off", "Turn on");
        assert!(ok(MessageDialogResult::Custom("Turn on".into())));
        assert!(!ok(MessageDialogResult::Custom("Keep off".into())));
        // Escape / close / anything unexpected is the safe outcome.
        assert!(!ok(MessageDialogResult::Cancel));
        assert!(!ok(MessageDialogResult::Ok));
        assert!(!ok(MessageDialogResult::Yes));
        assert!(!ok(MessageDialogResult::No));
        assert!(!ok(MessageDialogResult::Custom("turn on".into())));
        assert!(!ok(MessageDialogResult::Custom(String::new())));
        // Equal labels can't be told apart, so they never confirm.
        assert!(!is_confirmed(
            &MessageDialogResult::Custom("Go".into()),
            "Go",
            "Go"
        ));
    }

    #[test]
    fn s4_safe_button_sits_where_the_platform_puts_enter_or_escape() {
        let slots = button_slots("Keep off", "Turn on");
        if cfg!(target_os = "linux") {
            // GTK: Escape/close maps to the second slot.
            assert_eq!(slots, ("Turn on", "Keep off"));
        } else {
            // macOS/Windows: the first slot is the Enter default.
            assert_eq!(slots, ("Keep off", "Turn on"));
        }
    }
}
