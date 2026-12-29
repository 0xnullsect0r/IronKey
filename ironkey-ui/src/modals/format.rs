//! Format partition modal dialog.

use iced::widget::{button, row, text, Space};
use iced::Element;
use ironkey_drives::ops::FormatFsType;

use crate::app::Message;
use crate::theme;

const FILESYSTEMS: [FormatFsType; 6] = [
    FormatFsType::Ext4,
    FormatFsType::Fat32,
    FormatFsType::ExFat,
    FormatFsType::Ntfs,
    FormatFsType::Btrfs,
    FormatFsType::Xfs,
];

pub fn view<'a>(
    device: &'a str,
    confirm_text: &'a str,
    selected: &FormatFsType,
) -> Element<'a, Message> {
    let warning = text(
        "⚠ THIS WILL PERMANENTLY ERASE ALL DATA ON THIS PARTITION ⚠\n\
         Choose a filesystem, then type CONFIRM below to proceed.",
    )
    .size(13)
    .color(theme::ACCENT_WARNING);

    // The chosen filesystem is the disabled button marked with a dot.
    let choices = FILESYSTEMS.into_iter().map(|fs| {
        if fs == *selected {
            button(text(format!("● {}", fs.display_name())).size(12))
                .padding([4, 8])
                .into()
        } else {
            button(text(fs.display_name()).size(12))
                .on_press(Message::ModalFsTypeChanged(fs))
                .padding([4, 8])
                .into()
        }
    });

    super::typed_confirm::view(
        format!("FORMAT /dev/{} AS {}", device, selected.display_name()),
        vec![
            warning.into(),
            Space::new().height(8).into(),
            row(choices).spacing(6).into(),
        ],
        confirm_text,
        "FORMAT",
        true,
    )
}
