use windows::{
    Data::Xml::Dom::XmlDocument,
    UI::Notifications::{ToastNotification, ToastNotificationManager, ToastNotifier},
    Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW},
    core::{HSTRING, PCWSTR, Result, w},
};

// Packaged builds already have a Windows identity. Installer and portable builds
// register their own per-user display name, without a separate snipping identity.
fn notifier() -> Result<ToastNotifier> {
    if super::super::startup::is_packaged() {
        return ToastNotificationManager::CreateToastNotifier();
    }
    const ID: &str = "HexNotch.Desktop";
    let key = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{ID}"));
    for (name, value) in [
        (w!("DisplayName"), HSTRING::from("HexNotch")),
        (
            w!("IconUri"),
            HSTRING::from(std::env::current_exe()?.as_os_str()),
        ),
    ] {
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &key,
                name,
                REG_SZ.0,
                Some(value.as_ptr().cast()),
                ((value.len() + 1) * 2) as u32,
            )
            .ok()?;
        }
    }
    ToastNotificationManager::CreateToastNotifierWithId(&ID.into())
}

fn content(title: &str, detail: &str) -> Result<XmlDocument> {
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(r#"<toast><visual><binding template="ToastGeneric"><text/><text/></binding></visual></toast>"#))?;
    let lines = xml.GetElementsByTagName(&HSTRING::from("text"))?;
    for (index, value) in [title, detail].into_iter().enumerate() {
        lines
            .Item(index as u32)?
            .SetInnerText(&HSTRING::from(value))?;
    }
    Ok(xml)
}

fn show(title: &str, detail: &str) -> Result<()> {
    let toast = ToastNotification::CreateToastNotification(&content(title, detail)?)?;
    notifier()?.Show(&toast)
}

// Called from the capture worker's STA. Windows delivers the toast to the same
// listener used by previews and the notch's notification center.
pub(super) unsafe extern "C" fn publish(title: PCWSTR, detail: PCWSTR) {
    let _ = std::panic::catch_unwind(|| {
        let title = String::from_utf16_lossy(unsafe { title.as_wide() });
        let detail = String::from_utf16_lossy(unsafe { detail.as_wide() });
        if let Err(error) = show(&title, &detail) {
            crate::diagnostic_error!("Windows could not show a snip notification: {error}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filename_stays_in_the_second_toast_line() {
        let xml = content("Screenshot saved", "A & B.png").unwrap();
        let nodes = xml.GetElementsByTagName(&HSTRING::from("text")).unwrap();
        assert_eq!(nodes.Length().unwrap(), 2);
        assert_eq!(
            nodes.Item(1).unwrap().InnerText().unwrap().to_string(),
            "A & B.png"
        );
    }
}
