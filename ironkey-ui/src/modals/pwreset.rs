//! Password reset confirmation modal (Windows SAM clear / Linux shadow reset).

use iced::widget::text;
use iced::Element;

use crate::app::{Message, PwResetAction};
use crate::theme;

pub fn view<'a>(
    action: &'a PwResetAction,
    mount: &'a str,
    confirm_text: &'a str,
) -> Element<'a, Message> {
    let (title, what, backup) = match action {
        PwResetAction::ClearWindows { username } => (
            format!("CLEAR WINDOWS PASSWORD: {}", username),
            format!(
                "The password for Windows account '{}' on {} will be blanked \
                 by editing the SAM registry hive.",
                username, mount
            ),
            "The original SAM and SYSTEM hives are backed up first, as \
             <hive>.ironkey-backup-<UTC timestamp> next to the originals.",
        ),
        PwResetAction::ResetLinux {
            username,
            new_password,
        } => (
            format!("RESET LINUX PASSWORD: {}", username),
            match new_password {
                Some(_) => format!(
                    "The password for '{}' on {} will be replaced with the new password entered.",
                    username, mount
                ),
                None => format!(
                    "The password for '{}' on {} will be CLEARED (empty password).",
                    username, mount
                ),
            },
            "The original /etc/shadow is backed up first, as \
             shadow.ironkey-backup-<UTC timestamp> next to the original.",
        ),
    };

    super::typed_confirm::view(
        title,
        vec![
            text(what).size(13).color(theme::TEXT_PRIMARY).into(),
            text(format!("Note: {}", backup))
                .size(12)
                .color(theme::ACCENT_SUCCESS)
                .into(),
            text("Type CONFIRM below to proceed.")
                .size(13)
                .color(theme::ACCENT_WARNING)
                .into(),
        ],
        confirm_text,
        "APPLY",
        true,
    )
}
