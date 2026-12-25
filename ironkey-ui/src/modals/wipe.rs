//! Secure wipe confirmation modal.

use iced::widget::text;
use iced::Element;

use crate::app::Message;
use crate::theme;

pub fn view<'a>(device: &'a str, confirm_text: &'a str) -> Element<'a, Message> {
    let warning = text(
        "⚠ THIS WILL IRREVERSIBLY DESTROY ALL DATA ON THIS PARTITION ⚠\n\
         Signatures are cleared (wipefs -a), then every byte is overwritten \
         with zeros and synced to disk. The partition must be unmounted.\n\
         Type CONFIRM below to proceed.",
    )
    .size(13)
    .color(theme::ACCENT_WARNING);

    super::typed_confirm::view(
        format!("SECURE WIPE /dev/{}", device),
        vec![warning.into()],
        confirm_text,
        "WIPE",
        true,
    )
}
