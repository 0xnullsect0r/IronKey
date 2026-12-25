//! Shared layout for destructive dialogs that require typing CONFIRM.

use iced::widget::{button, column, container, row, text, text_input, Space};
use iced::{Element, Length};

use crate::app::Message;
use crate::disk_ops;
use crate::theme;

/// Build a danger-styled dialog: `title`, body widgets, a CONFIRM text input
/// and an action button that is only enabled once CONFIRM has been typed
/// (and `extra_ok` is true).
pub fn view<'a>(
    title: String,
    body: Vec<Element<'a, Message>>,
    confirm_text: &'a str,
    action_label: &'a str,
    extra_ok: bool,
) -> Element<'a, Message> {
    let can_confirm = disk_ops::is_confirmed(confirm_text) && extra_ok;

    let input = text_input("Type CONFIRM to proceed…", confirm_text)
        .on_input(Message::ModalConfirmTextChanged)
        .on_submit(Message::ModalConfirm)
        .size(14)
        .width(Length::Fill);

    let ok_btn = if can_confirm {
        button(text(action_label).size(14).color(theme::ACCENT_DANGER))
            .on_press(Message::ModalConfirm)
            .padding([8, 16])
    } else {
        button(text(action_label).size(14).color(theme::TEXT_SECONDARY)).padding([8, 16])
    };
    let cancel_btn = button(text("CANCEL").size(14))
        .on_press(Message::ModalCancel)
        .padding([8, 16]);

    let mut items: Vec<Element<'a, Message>> = vec![
        text(title).size(18).color(theme::ACCENT_DANGER).into(),
        Space::new().height(12).into(),
    ];
    items.extend(body);
    items.push(Space::new().height(12).into());
    items.push(input.into());
    items.push(Space::new().height(12).into());
    items.push(row![cancel_btn, Space::new().width(8), ok_btn].into());

    container(column(items).spacing(4).padding(32).width(560))
        .style(|_| iced::widget::container::Style {
            background: Some(theme::BG_ELEVATED.into()),
            border: iced::Border {
                color: theme::ACCENT_DANGER,
                width: 2.0,
                radius: 8.0.into(),
            },
            ..Default::default()
        })
        .into()
}
