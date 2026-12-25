//! Clone partition modal: source = selected partition, destination = device
//! or image file path.

use iced::widget::{column, text, text_input};
use iced::{Element, Length};

use crate::app::Message;
use crate::theme;

pub fn view<'a>(
    source: &'a str,
    dest: &'a str,
    confirm_text: &'a str,
    error: Option<&'a str>,
) -> Element<'a, Message> {
    let mut body: Vec<Element<'a, Message>> = vec![
        text(format!("Source: /dev/{}", source))
            .size(13)
            .color(theme::TEXT_PRIMARY)
            .into(),
        column![
            text("Destination (block device such as /dev/sdc1, or an image file path):")
                .size(11)
                .color(theme::TEXT_SECONDARY),
            text_input("/mnt/evidence/image.img  or  /dev/sdX1", dest)
                .on_input(Message::ModalCloneDestChanged)
                .size(14)
                .width(Length::Fill),
        ]
        .spacing(2)
        .into(),
        text(
            "⚠ A destination DEVICE will be completely overwritten. Uses ddrescue \
             (mapfile saved next to an image, or under /tmp for devices) and falls \
             back to a block copy if ddrescue is missing.\n\
             Type CONFIRM below to proceed.",
        )
        .size(12)
        .color(theme::ACCENT_WARNING)
        .into(),
    ];
    if let Some(err) = error {
        body.push(text(err).size(12).color(theme::ACCENT_DANGER).into());
    }

    super::typed_confirm::view(
        format!("CLONE /dev/{}", source),
        body,
        confirm_text,
        "CLONE",
        !dest.trim().is_empty(),
    )
}
