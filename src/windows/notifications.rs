pub use super::toast_activation::desktop::run_click_worker;
use std::{cmp::Reverse, collections::HashMap};

use ::windows::{
    ApplicationModel::AppDisplayInfo,
    Foundation::Size,
    UI::Notifications::{
        KnownNotificationBindings,
        Management::{
            UserNotificationListener, UserNotificationListenerAccessStatus as AccessStatus,
        },
        NotificationKinds, UserNotification,
    },
    Win32::{
        Foundation::{E_ACCESSDENIED, E_FAIL, E_INVALIDARG, ERROR_FILE_NOT_FOUND},
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
        UI::{
            Shell::{
                IShellItem, SEE_MASK_FLAG_NO_UI, SEE_MASK_INVOKEIDLIST, SEE_MASK_NOASYNC,
                SHCreateItemFromParsingName, SHELLEXECUTEINFOW, SHGetIDListFromObject,
                ShellExecuteExW,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{Error, HRESULT, HSTRING},
};

use super::{
    notification_history, streams::read_image_stream, toast_activation, window::focus_app_window,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Unavailable,
    Unspecified,
    Denied,
    Allowed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ToastKey {
    pub id: u32,
    pub created: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toast {
    pub key: ToastKey,
    pub app_id: String,
    pub app_name: String,
    pub title: String,
    pub body: String,
}

#[derive(Default)]
pub struct Snapshot {
    pub toasts: Vec<Toast>,
    pub apps: HashMap<String, Option<AppDisplayInfo>>,
}

pub struct Listener(UserNotificationListener);

#[derive(Debug, PartialEq, Eq)]
pub enum OpenOutcome {
    CallbackAccepted,
    ProtocolAccepted,
    AppOnly,
    Stale,
    Cancelled,
}

pub async fn open_notification(
    toast: Toast,
    executor: &gpui::BackgroundExecutor,
) -> ::windows::core::Result<OpenOutcome> {
    if toast.app_id.is_empty() || toast.app_id.contains('\0') {
        return Err(Error::new(E_INVALIDARG, "Invalid app ID"));
    }
    toast_activation::activate(toast, executor).await
}

// Shell extensions may block or need an STA. The thread exits immediately
// after dispatch, so ShellExecute must finish its handoff before returning.
pub(super) async fn open_app(app_id: String) -> ::windows::core::Result<OpenOutcome> {
    use ::windows::Win32::System::Com::COINIT_APARTMENTTHREADED;
    let (tx, rx) = async_channel::bounded(1);
    std::thread::Builder::new()
        .name("notification-app".into())
        .spawn(move || {
            let result = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
                .ok()
                .and_then(|_| {
                    let result = focus_or_launch(&app_id);
                    unsafe { CoUninitialize() };
                    result
                });
            let _ = tx.try_send(result);
        })
        .map_err(|_| Error::from_hresult(E_FAIL))?;
    rx.recv().await.map_err(|_| Error::from_hresult(E_FAIL))??;
    Ok(OpenOutcome::AppOnly)
}

pub(super) const NVIDIA_APP_ID: &str = "com.nvidia.nvapp";

fn focus_or_launch(app_id: &str) -> ::windows::core::Result<()> {
    let browser_id = browser_start_app_id(app_id);
    if !app_id.eq_ignore_ascii_case(NVIDIA_APP_ID)
        && matches!(focus_app_window(browser_id.unwrap_or(app_id)), Ok(true))
    {
        return Ok(());
    }
    if !valid_start_entry(app_id) {
        return Err(Error::new(E_INVALIDARG, "Invalid AppsFolder entry"));
    }
    match open_start_app(app_id) {
        Err(error) if error.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0) => {
            if let Some(start_id) = browser_id {
                open_start_app(start_id)
            } else {
                Err(error)
            }
        }
        result => result,
    }
}

pub(super) fn browser_start_app_id(app_id: &str) -> Option<&str> {
    // These desktop browsers use a separate toast ID built from their Start menu ID.
    let install_hash = app_id
        .strip_prefix("ZenToast-")
        .or_else(|| app_id.strip_prefix("FirefoxToast-"))?;
    (!install_hash.is_empty()
        && install_hash.len() <= 16
        && install_hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
    .then_some(install_hash)
}

// Windows can generate a desktop AUMID from a known folder and relative path.
pub(super) fn valid_start_entry(id: &str) -> bool {
    if id.is_empty() || id.contains(['/', ':', '\0']) || id.chars().any(char::is_control) {
        return false;
    }
    let Some((folder, path)) = id.split_once('\\') else {
        return !matches!(id, "." | "..");
    };
    folder.starts_with('{')
        && folder.ends_with('}')
        && toast_activation::parse_clsid(folder).is_some()
        && path
            .split('\\')
            .all(|part| !part.is_empty() && !part.ends_with(['.', ' ']))
}

fn open_start_app(app_id: &str) -> ::windows::core::Result<()> {
    // Invoke the resolved AppsFolder item's default action, including for desktop apps.
    let target = HSTRING::from(format!("shell:AppsFolder\\{app_id}"));
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(&target, None)? };
    let pidl = unsafe { SHGetIDListFromObject(&item)? };
    let mut launch = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpIDList: pidl.cast(),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    let result = unsafe { ShellExecuteExW(&mut launch) };
    unsafe { CoTaskMemFree(Some(pidl.cast())) };
    result
}

impl Listener {
    pub fn connect() -> Result<Self, Access> {
        UserNotificationListener::Current()
            .map(Self)
            .map_err(|_| Access::Unavailable)
    }

    pub fn access(&self) -> Access {
        match self.0.GetAccessStatus() {
            Ok(AccessStatus::Allowed) => Access::Allowed,
            Ok(AccessStatus::Denied) => Access::Denied,
            Ok(AccessStatus::Unspecified) => Access::Unspecified,
            _ => Access::Unavailable,
        }
    }

    // GetNotification can return a null object for a removed ID. Never
    // fall back to launching an app if the clicked snapshot is no longer live.
    pub(super) fn current(&self, toast: &Toast) -> ::windows::core::Result<bool> {
        if self.access() != Access::Allowed {
            return Err(Error::from_hresult(E_ACCESSDENIED));
        }
        let Ok(item) = self.0.GetNotification(toast.key.id) else {
            return Ok(false);
        };
        let expiry = item
            .Notification()?
            .ExpirationTime()
            .and_then(|t| t.Value())
            .ok();
        if let Some(expiry) = expiry {
            let now =
                unsafe { ::windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
            let ticks = (i64::from(now.dwHighDateTime) << 32) | i64::from(now.dwLowDateTime);
            if expiry.UniversalTime <= ticks {
                return Ok(false);
            }
        }
        Ok(read_toast(&item, &mut HashMap::new()).as_ref() == Some(toast))
    }

    pub fn dismiss(&self, key: ToastKey) -> ::windows::core::Result<()> {
        if self.access() != Access::Allowed {
            return Err(Error::from_hresult(E_ACCESSDENIED));
        }
        let notification = self.0.GetNotification(key.id)?;
        if notification.CreationTime()?.UniversalTime == key.created {
            self.0.RemoveNotification(key.id)?;
        }
        Ok(())
    }

    // Run on a background worker: only remove the snapshot the user chose to clear.
    // One rejected system notification must not prevent clearing other apps' toasts.
    pub fn clear_all(keys: Vec<ToastKey>) -> ::windows::core::Result<Vec<ToastKey>> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        let result = (|| {
            let listener = Self::connect().map_err(|_| Error::from_hresult(E_FAIL))?;
            if listener.access() != Access::Allowed {
                return Err(Error::from_hresult(E_ACCESSDENIED));
            }
            for key in &keys {
                if let Err(error) = listener.dismiss(*key) {
                    crate::diagnostic_error!("Failed to dismiss notification {}: {error}", key.id);
                }
            }
            // Some Windows notifications cannot be dismissed, even if a removal call
            // succeeds. Confirm disappearance before removing anything from our list.
            let notifications = listener
                .0
                .GetNotificationsAsync(NotificationKinds::Toast)?
                .get()?;
            let mut remaining = std::collections::HashSet::new();
            for index in 0..notifications.Size()? {
                let notification = notifications.GetAt(index)?;
                remaining.insert(ToastKey {
                    id: notification.Id()?,
                    created: notification.CreationTime()?.UniversalTime,
                });
            }
            if listener.access() != Access::Allowed {
                return Err(Error::from_hresult(E_ACCESSDENIED));
            }
            Ok(keys
                .into_iter()
                .filter(|key| !remaining.contains(key))
                .collect())
        })();
        unsafe { CoUninitialize() };
        result
    }

    // Call this from the GPUI foreground task started by the Enable button.
    pub async fn request_access(&self) -> Access {
        let Ok(request) = self.0.RequestAccessAsync() else {
            return Access::Unavailable;
        };
        match request.await {
            Ok(AccessStatus::Allowed) => Access::Allowed,
            Ok(AccessStatus::Denied) => Access::Denied,
            Ok(AccessStatus::Unspecified) => Access::Unspecified,
            _ => Access::Unavailable,
        }
    }

    pub fn poll() -> (Access, Option<Snapshot>) {
        // Create the listener in the same COM apartment that reads from it.
        if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }.is_err() {
            return (Access::Unavailable, None);
        }

        let snapshot = match Self::connect() {
            Ok(listener) => listener.read_snapshot(),
            Err(access) => (access, None),
        };
        unsafe { CoUninitialize() };
        snapshot
    }

    fn read_snapshot(&self) -> (Access, Option<Snapshot>) {
        let mut access = self.access();
        let snapshot = if access == Access::Allowed {
            let snapshot = self.read().ok();
            // Access can be revoked while waiting for Windows.
            access = self.access();
            snapshot.filter(|_| access == Access::Allowed)
        } else {
            None
        };

        (access, snapshot)
    }

    fn read(&self) -> ::windows::core::Result<Snapshot> {
        let notifications = self
            .0
            .GetNotificationsAsync(NotificationKinds::Toast)?
            .get()?;
        let mut snapshot = Snapshot::default();
        for index in 0..notifications.Size()? {
            if let Ok(notification) = notifications.GetAt(index)
                && let Some(toast) = read_toast(&notification, &mut snapshot.apps)
            {
                snapshot.toasts.push(toast);
            }
        }
        snapshot
            .toasts
            .sort_unstable_by_key(|toast| Reverse((toast.key.created, toast.key.id)));
        snapshot.toasts.dedup_by_key(|toast| toast.key);
        Ok(snapshot)
    }
}

fn read_toast(
    notification: &UserNotification,
    apps: &mut HashMap<String, Option<AppDisplayInfo>>,
) -> Option<Toast> {
    let key = ToastKey {
        id: notification.Id().ok()?,
        created: notification.CreationTime().ok()?.UniversalTime,
    };
    let app = notification.AppInfo().ok();
    let app_id = app
        .as_ref()
        .and_then(|app| app.AppUserModelId().ok())
        .unwrap_or_default()
        .to_string();
    let display = app.and_then(|app| app.DisplayInfo().ok());
    let app_name = display
        .as_ref()
        .and_then(|display| display.DisplayName().ok())
        .map(|name| name.to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Windows".into());
    if !app_id.is_empty() {
        let known_display = apps.entry(app_id.clone()).or_default();
        if known_display.is_none() {
            *known_display = display;
        }
    }

    let lines = toast_text(notification).unwrap_or_default();
    let mut lines = lines.into_iter();
    let title = lines.next().unwrap_or_else(|| app_name.clone());
    let body = lines.collect::<Vec<_>>().join(" ");
    Some(Toast {
        key,
        app_id,
        app_name,
        title,
        body,
    })
}

fn toast_text(notification: &UserNotification) -> Option<Vec<String>> {
    let binding = notification
        .Notification()
        .ok()?
        .Visual()
        .ok()?
        .GetBinding(&KnownNotificationBindings::ToastGeneric().ok()?)
        .ok()?;
    let elements = binding.GetTextElements().ok()?;
    Some(
        (0..elements.Size().ok()?)
            .filter_map(|index| elements.GetAt(index).ok()?.Text().ok())
            .map(|text| {
                text.to_string()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .filter(|text| !text.is_empty())
            .collect(),
    )
}

pub async fn read_icon(app: AppDisplayInfo) -> Option<Vec<u8>> {
    let logo = app
        .GetLogo(Size {
            Width: 64.0,
            Height: 64.0,
        })
        .ok()?;
    let stream = logo.OpenReadAsync().ok()?.await.ok()?;
    let (_, bytes) = read_image_stream(stream, 1024 * 1024).await?;
    Some(bytes)
}

pub fn read_artwork(toasts: &[Toast]) -> Option<impl Iterator<Item = (ToastKey, Vec<u8>)> + '_> {
    let db = notification_history::open_history()?;
    Some(toasts.iter().filter_map(move |toast| {
        Some((toast.key, notification_history::read_artwork(&db, toast)?))
    }))
}

#[cfg(test)]
mod tests {
    use super::browser_start_app_id;

    #[test]
    #[ignore = "opens NVIDIA App on an interactive Windows desktop"]
    fn opens_nvidia_app() {
        futures_lite::future::block_on(super::open_app(super::NVIDIA_APP_ID.into())).unwrap();
    }

    #[test]
    fn apps_folder_accepts_desktop_ids_without_accepting_arbitrary_paths() {
        assert!(super::valid_start_entry(
            r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe"
        ));
        assert!(super::valid_start_entry("Example_123!App"));
        for id in [
            "",
            "..",
            "bad\0id",
            r"dir\other",
            r"C:\app.exe",
            "https://site",
            r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\..\other",
        ] {
            assert!(!super::valid_start_entry(id));
        }
    }

    #[test]
    fn only_recognized_browser_toast_ids_map_to_start_entries() {
        assert_eq!(
            browser_start_app_id("ZenToast-F0DC299D809B9700"),
            Some("F0DC299D809B9700")
        );
        assert_eq!(
            browser_start_app_id("FirefoxToast-308046B0AF4A39CB"),
            Some("308046B0AF4A39CB")
        );
        for app_id in [
            "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App",
            "OtherToast-F0DC299D809B9700",
            "ZenToast-",
            "ZenToast-not-a-hash",
            "ZenToast-0123456789ABCDEF0",
        ] {
            assert_eq!(browser_start_app_id(app_id), None);
        }
    }
}
