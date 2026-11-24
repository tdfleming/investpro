//! Native confirmation dialogs raised from Rust (SAFETY.md S-4, UI_SPEC §6.3). The webview
//! can't fake or skip these. Tests use a scripted fake (TESTING.md §2).

use tauri::AppHandle;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

pub trait ConfirmDialog: Send + Sync {
    /// Shows a native dialog and blocks until it closes. Returns true **only** if the user
    /// pressed `confirm_label`; closing the dialog or pressing `safe_label` returns false.
    /// Call from a blocking thread (`spawn_blocking`), never the async runtime.
    fn confirm(&self, title: &str, message: &str, safe_label: &str, confirm_label: &str) -> bool;
}

/// The real dialog via `tauri-plugin-dialog`.
///
/// Known limitation: the plugin doesn't let us choose which button is the keyboard
/// default; on most platforms that is the confirm ("OK") button. Labels make the action
/// explicit, and every gated action still needs a deliberate click. Revisit in P3-04.
pub struct TauriConfirmDialog(pub AppHandle);

impl ConfirmDialog for TauriConfirmDialog {
    fn confirm(&self, title: &str, message: &str, safe_label: &str, confirm_label: &str) -> bool {
        self.0
            .dialog()
            .message(message)
            .title(title)
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(
                confirm_label.to_string(),
                safe_label.to_string(),
            ))
            .blocking_show()
    }
}

#[cfg(test)]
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
