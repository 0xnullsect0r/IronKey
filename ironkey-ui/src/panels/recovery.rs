//! Recovery panel: OS detection + boot, password reset, file carving, and
//! extract-all. Mirrors the look of `panels/drives.rs`.

use iced::widget::{button, column, container, row, scrollable, text, text_input, Space};
use iced::{Element, Length};
use ironkey_recovery::{CarveTool, OsKind};

use crate::app::{IronKeyApp, Message};
use crate::theme;

pub fn view(app: &IronKeyApp) -> Element<'_, Message> {
    let title = text("RECOVERY TOOLING")
        .size(11)
        .color(theme::TEXT_SECONDARY);

    let mut items: Vec<Element<Message>> = vec![title.into(), Space::new().height(6).into()];

    // Status line
    if !app.recovery_status().is_empty() {
        items.push(
            text(app.recovery_status())
                .size(12)
                .color(if app.recovery_busy() {
                    theme::ACCENT_WARNING
                } else if app.recovery_status().starts_with("Error")
                    || app.recovery_status().contains("failed")
                {
                    theme::ACCENT_DANGER
                } else {
                    theme::ACCENT_SUCCESS
                })
                .into(),
        );
        items.push(Space::new().height(6).into());
    }

    let sel = app
        .selected_partition()
        .map(|d| format!("/dev/{}", d))
        .unwrap_or_else(|| "(no partition selected)".to_string());

    // ── Shared paths ──────────────────────────────────────────────────────
    items.push(section_header("PATHS"));
    items.push(labeled_input(
        "Mounted volume (source / OS root):",
        "/mnt/ironkey/sdb1",
        app.recovery_mount(),
        Message::RecoveryMountChanged,
    ));
    items.push(labeled_input(
        "Destination directory:",
        "/mnt/ironkey/recovered",
        app.recovery_dest(),
        Message::RecoveryDestChanged,
    ));
    items.push(Space::new().height(8).into());

    // ── Boot an installed OS ──────────────────────────────────────────────
    items.push(section_header("BOOT AN INSTALLED OS"));
    items.push(action_button(
        "DETECT INSTALLED OS",
        Message::RecoveryDetectOs,
        !app.recovery_busy(),
    ));
    for (idx, os) in app.recovery_os_list().iter().enumerate() {
        let kindstr = match os.kind {
            OsKind::Linux => "Linux",
            OsKind::Windows => "Windows",
            OsKind::MacOs => "macOS",
            OsKind::Unknown => "Unknown",
        };
        let line = format!("{}  [{}]  {}", os.device, kindstr, os.name);
        let can_boot = os.kind.kexec_capable() && !app.recovery_busy();
        items.push(
            row![
                text(line)
                    .size(12)
                    .color(theme::TEXT_PRIMARY)
                    .width(Length::Fill),
                action_button_small("BOOT", Message::RecoveryBootOs(idx), can_boot),
            ]
            .spacing(6)
            .align_y(iced::Center)
            .into(),
        );
    }
    items.push(Space::new().height(8).into());

    // ── Password reset ────────────────────────────────────────────────────
    items.push(section_header("PASSWORD RESET"));
    items.push(
        text(
            "Requires typing CONFIRM. Original SAM/SYSTEM hives and /etc/shadow \
             are backed up before modification.",
        )
        .size(11)
        .color(theme::TEXT_SECONDARY)
        .into(),
    );
    items.push(labeled_input(
        "Username:",
        "Administrator / root",
        app.recovery_username(),
        Message::RecoveryUsernameChanged,
    ));
    items.push(labeled_input(
        "New password (blank = clear):",
        "leave empty to blank password",
        app.recovery_password(),
        Message::RecoveryPasswordChanged,
    ));
    items.push(
        row![
            action_button(
                "LIST WINDOWS ACCOUNTS",
                Message::RecoveryListWinAccounts,
                !app.recovery_busy()
            ),
            action_button(
                "RESET LINUX PW",
                Message::RecoveryResetLinuxPassword,
                !app.recovery_busy()
            ),
        ]
        .spacing(6)
        .into(),
    );
    for acct in app.recovery_win_accounts() {
        let badge = if acct.admin { " (admin)" } else { "" };
        let line = format!("{}  RID {}{}", acct.username, acct.rid, badge);
        let uname = acct.username.clone();
        items.push(
            row![
                text(line)
                    .size(12)
                    .color(theme::TEXT_PRIMARY)
                    .width(Length::Fill),
                action_button_small(
                    "CLEAR PW",
                    Message::RecoveryClearWinPassword(uname),
                    !app.recovery_busy()
                ),
            ]
            .spacing(6)
            .align_y(iced::Center)
            .into(),
        );
    }
    items.push(Space::new().height(8).into());

    // ── File recovery / carving ───────────────────────────────────────────
    items.push(section_header("FILE RECOVERY / CARVING"));
    items.push(
        text(format!("Source: {}  →  Destination dir above", sel))
            .size(11)
            .color(theme::TEXT_SECONDARY)
            .into(),
    );
    let can_carve = app.selected_partition().is_some() && !app.recovery_busy();
    items.push(
        row![
            action_button(
                "DDRESCUE IMAGE",
                Message::RecoveryCarve(CarveTool::Ddrescue),
                can_carve
            ),
            action_button(
                "PHOTOREC",
                Message::RecoveryCarve(CarveTool::Photorec),
                can_carve
            ),
        ]
        .spacing(6)
        .into(),
    );
    items.push(
        row![
            action_button(
                "FOREMOST",
                Message::RecoveryCarve(CarveTool::Foremost),
                can_carve
            ),
            action_button(
                "TESTDISK SCAN",
                Message::RecoveryCarve(CarveTool::Testdisk),
                can_carve
            ),
        ]
        .spacing(6)
        .into(),
    );
    items.push(Space::new().height(8).into());

    // ── Extract all ───────────────────────────────────────────────────────
    items.push(section_header("EXTRACT ALL FILES"));
    items.push(
        text("Copies every file from the mounted volume above into the destination dir.")
            .size(11)
            .color(theme::TEXT_SECONDARY)
            .into(),
    );
    items.push(action_button(
        "EXTRACT ALL",
        Message::RecoveryExtract,
        !app.recovery_busy(),
    ));
    items.push(Space::new().height(8).into());

    // ── Audit log ─────────────────────────────────────────────────────────
    items.push(section_header("AUDIT LOG"));
    items.push(
        text("Exports the session audit log into the destination dir above.")
            .size(11)
            .color(theme::TEXT_SECONDARY)
            .into(),
    );
    items.push(action_button(
        "EXPORT AUDIT LOG",
        Message::RecoveryExportAudit,
        !app.recovery_busy(),
    ));

    let scroll =
        scrollable(column(items).spacing(4).padding(8).width(Length::Fill)).height(Length::Fill);

    container(scroll)
        .style(theme::panel_style)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

// ──────────────────────────────────────────────────────────────────────────────
// Small view helpers
// ──────────────────────────────────────────────────────────────────────────────

fn section_header<'a>(label: &'a str) -> Element<'a, Message> {
    text(label).size(12).color(theme::ACCENT_PRIMARY).into()
}

fn labeled_input<'a>(
    label: &'a str,
    placeholder: &'a str,
    value: &'a str,
    on_input: impl Fn(String) -> Message + 'a,
) -> Element<'a, Message> {
    column![
        text(label).size(11).color(theme::TEXT_SECONDARY),
        text_input(placeholder, value)
            .on_input(on_input)
            .size(13)
            .width(Length::Fill),
    ]
    .spacing(2)
    .into()
}

fn action_button<'a>(label: &'a str, msg: Message, enabled: bool) -> Element<'a, Message> {
    let b = button(text(label).size(12));
    if enabled { b.on_press(msg) } else { b }
        .padding([4, 10])
        .into()
}

fn action_button_small<'a>(label: &'a str, msg: Message, enabled: bool) -> Element<'a, Message> {
    let b = button(text(label).size(11));
    if enabled { b.on_press(msg) } else { b }
        .padding([2, 8])
        .into()
}
