pub(super) mod desktop;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use super::{
    notification_history::{EDGE_STABLE_PACKAGE, find_payload, open_history},
    notifications::{Listener, OpenOutcome, Toast, browser_start_app_id, open_app},
    search::{known_folder, shell_string},
};
use ::windows::{
    Win32::{
        Storage::{
            EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_AppUserModel_ToastActivatorCLSID},
            FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
        },
        System::{
            Com::{
                CLSCTX_LOCAL_SERVER, CLSCTX_NO_CODE_DOWNLOAD, CLSIDFromString,
                COINIT_MULTITHREADED, CoAllowSetForegroundWindow, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            Registry::{HKEY_CLASSES_ROOT, RRF_RT_REG_SZ, RegGetValueW},
        },
        UI::Notifications::INotificationActivationCallback,
        UI::Shell::{
            FOLDERID_CommonPrograms, FOLDERID_Programs, IShellItem2, SHCreateItemFromParsingName,
        },
    },
    core::{Error, GUID, HSTRING, Result, w},
};

// Edge Stable declares this activator for its notification helper.
const EDGE_STABLE_ACTIVATOR: GUID = GUID::from_u128(0x628ace20_b77a_456f_a88d_547db6ceedd5);

pub(super) fn is_edge(app_id: &str) -> bool {
    app_id == "MSEdge" || app_id.starts_with(EDGE_STABLE_PACKAGE)
}

enum Activation {
    Finished(OpenOutcome),
    Protocol {
        link: String,
        target: Option<String>,
        original: (String, Vec<u8>),
    },
    AppOnly,
}

pub(super) async fn activate(
    toast: Toast,
    executor: &gpui::BackgroundExecutor,
) -> Result<OpenOutcome> {
    let clicked = toast.clone();
    let action = resolve_with_timeout(executor, move |claimed| dispatch(&clicked, claimed)).await?;
    match action {
        Activation::Finished(outcome) => return Ok(outcome),
        Activation::Protocol {
            link,
            target,
            original,
        } => {
            match launch_protocol(&link, target.as_deref()).await {
                Some(true) => {
                    executor
                        .spawn(async move {
                            let _ = in_apartment(|| {
                                dismiss_after_delivery(&toast, &original);
                                Ok(())
                            });
                        })
                        .await;
                    return Ok(OpenOutcome::ProtocolAccepted);
                }
                // A declined confirmation must not trigger a second launch.
                Some(false) => return Ok(OpenOutcome::Cancelled),
                None => {}
            }
        }
        Activation::AppOnly => {}
    }
    let app_id = toast.app_id.clone();
    if executor
        .spawn(async move { in_apartment(|| current_listener()?.current(&toast)) })
        .await?
    {
        open_app(app_id).await
    } else {
        Ok(OpenOutcome::Stale)
    }
}

// A registered local server can take over 30 seconds to return class-not-available.
// Only one side may claim the click. Once Activate starts, never race it with
// a second launch. The worker releases any late COM object in its own apartment.
async fn resolve_with_timeout(
    executor: &gpui::BackgroundExecutor,
    resolve: impl FnOnce(&AtomicBool) -> Result<Activation> + Send + 'static,
) -> Result<Activation> {
    let claimed = Arc::new(AtomicBool::new(false));
    let worker = claimed.clone();
    let task = executor.spawn(async move { in_apartment(|| resolve(&worker)) });
    futures_lite::future::race(task, async {
        executor.timer(Duration::from_secs(3)).await;
        if claimed.swap(true, Ordering::AcqRel) {
            std::future::pending().await
        } else {
            Ok(Activation::AppOnly)
        }
    })
    .await
}

fn in_apartment<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let result = work();
    unsafe { CoUninitialize() };
    result
}

fn current_listener() -> Result<Listener> {
    Listener::connect().map_err(|_| Error::from_hresult(windows::Win32::Foundation::E_ACCESSDENIED))
}

fn dismiss_after_delivery(toast: &Toast, original: &(String, Vec<u8>)) {
    if let Ok(listener) = current_listener()
        && matches!(listener.current(toast), Ok(true))
        && open_history()
            .and_then(|db| find_payload(&db, toast))
            .as_ref()
            == Some(original)
        && let Err(error) = listener.dismiss(toast.key)
    {
        crate::diagnostic_error!("Couldn't dismiss the activated notification: {error}");
    }
}

// URI launches must begin on the foreground thread. Let Windows select
// the registered handler and request confirmation for custom schemes.
async fn launch_protocol(link: &str, target: Option<&str>) -> Option<bool> {
    use windows::{
        Foundation::Uri,
        System::{Launcher, LauncherOptions},
    };
    let uri = Uri::CreateUri(&HSTRING::from(link)).ok()?;
    let options = LauncherOptions::new().ok()?;
    let web = matches!(
        uri.SchemeName().ok()?.to_string().as_str(),
        "http" | "https"
    );
    if let Some(family) = target {
        options
            .SetTargetApplicationPackageFamilyName(&HSTRING::from(family))
            .ok()?;
    }
    options.SetTreatAsUntrusted(!web).ok()?;
    Launcher::LaunchUriWithOptionsAsync(&uri, &options)
        .ok()?
        .await
        .ok()
}

fn protocol_link<'a>(root: roxmltree::Node<'a, '_>) -> Option<&'a str> {
    if !root.has_tag_name("toast") || root.attribute("activationType") != Some("protocol") {
        return None;
    }
    let link = root.attribute("launch")?;
    let (scheme, target) = link.split_once(':')?;
    if scheme.len() < 2
        || !scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        || !scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        || target.is_empty()
        || link.contains(['\\', '\0'])
        || link.chars().any(char::is_control)
        || matches!(
            scheme.to_ascii_lowercase().as_str(),
            "file" | "shell" | "javascript" | "data" | "vbscript" | "ms-appx" | "ms-appdata"
        )
    {
        return None;
    }
    Some(link)
}

enum BodyAction {
    Protocol {
        link: String,
        target: Option<String>,
    },
    Callback {
        app_id: String,
        args: String,
    },
}

fn body_action(app_id: String, payload: &[u8]) -> Option<BodyAction> {
    let decoded;
    let xml = if let Some(bytes) = payload.strip_prefix(&[0xff, 0xfe]) {
        let (units, remainder) = bytes.as_chunks::<2>();
        if !remainder.is_empty() {
            return None;
        }
        decoded = char::decode_utf16(units.iter().copied().map(u16::from_le_bytes))
            .collect::<std::result::Result<String, _>>()
            .ok()?;
        decoded.as_str()
    } else {
        std::str::from_utf8(payload).ok()?
    }
    .trim_end_matches('\0');
    let document = roxmltree::Document::parse(xml).ok()?;
    let root = document.root_element();
    if let Some(link) = protocol_link(root) {
        // NVIDIA's Rewards URI can be accepted without bringing up the app.
        if app_id.eq_ignore_ascii_case(super::notifications::NVIDIA_APP_ID)
            && link
                .split_once(':')
                .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("nvidiaapp"))
        {
            return None;
        }
        let target = root
            .attribute("protocolActivationTargetApplicationPfn")
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        return Some(BodyAction::Protocol {
            link: link.to_owned(),
            target,
        });
    }
    let args = launch_arguments(root, &app_id)?.to_owned();
    Some(BodyAction::Callback { app_id, args })
}

fn dispatch(toast: &Toast, claimed: &AtomicBool) -> Result<Activation> {
    let listener = current_listener()?;
    if !listener.current(toast)? {
        return Ok(Activation::Finished(OpenOutcome::Stale));
    }
    let Some(original) = open_history().and_then(|db| find_payload(&db, toast)) else {
        return Ok(Activation::AppOnly);
    };
    let (app_id, args) = match body_action(original.0.clone(), &original.1) {
        Some(BodyAction::Protocol { link, target }) => {
            // Our own folder links can be handled directly on this background worker.
            if target.is_none() && link.starts_with(super::snip::FOLDER_PROTOCOL) {
                if claimed.swap(true, Ordering::AcqRel) {
                    return Ok(Activation::Finished(OpenOutcome::Stale));
                }
                if !super::snip::open_folder(&link) {
                    return Ok(Activation::Finished(OpenOutcome::Cancelled));
                }
                dismiss_after_delivery(toast, &original);
                return Ok(Activation::Finished(OpenOutcome::ProtocolAccepted));
            }
            return Ok(Activation::Protocol {
                link,
                target,
                original,
            });
        }
        Some(BodyAction::Callback { app_id, args }) => (app_id, args),
        None => return Ok(Activation::AppOnly),
    };
    let deliver: Box<dyn FnOnce() -> Result<bool>> = if super::startup::is_administrator() {
        let Some(worker) = desktop::prepare(toast.key, &original, claimed) else {
            return Ok(Activation::AppOnly);
        };
        Box::new(move || worker.deliver())
    } else if let Some(activator) = app_activator(&app_id, claimed) {
        Box::new(move || Ok(invoke(&activator, &app_id, &args)))
    } else {
        return Ok(Activation::AppOnly);
    };
    // Resolving a shortcut or starting a COM server can take time.
    // A replacement can even have identical visual content.
    if !listener.current(toast)?
        || open_history()
            .and_then(|db| find_payload(&db, toast))
            .as_ref()
            != Some(&original)
        || claimed.swap(true, Ordering::AcqRel)
    {
        return Ok(Activation::Finished(OpenOutcome::Stale));
    }
    if !deliver()? {
        return Ok(Activation::AppOnly);
    }
    dismiss_after_delivery(toast, &original);
    Ok(Activation::Finished(OpenOutcome::CallbackAccepted))
}

fn invoke(activator: &INotificationActivationCallback, app_id: &str, args: &str) -> bool {
    unsafe {
        let _ = CoAllowSetForegroundWindow(activator, None);
        activator
            .Activate(&HSTRING::from(app_id), &HSTRING::from(args), &[])
            .is_ok()
    }
}

fn launch_arguments<'a>(root: roxmltree::Node<'a, '_>, app_id: &str) -> Option<&'a str> {
    if !root.has_tag_name("toast")
        || !matches!(root.attribute("activationType"), None | Some("foreground"))
    {
        return None;
    }
    let args = root.attribute("launch").filter(|args| !args.is_empty())?;
    // Firefox and Zen require a windowsTag. Other desktop handlers
    // receive the original body launch string without parsing or rewriting it.
    if browser_start_app_id(app_id).is_none() {
        return Some(args);
    }
    let mut fields = args.lines();
    while let Some((key, value)) = fields.next().zip(fields.next()) {
        if key == "windowsTag" && !value.is_empty() {
            return Some(args);
        }
    }
    None
}

fn app_activator(app_id: &str, claimed: &AtomicBool) -> Option<INotificationActivationCallback> {
    // A stale registration need not hide a working shortcut or manifest.
    let create = |clsid: GUID| {
        // Repeated clicks must not pile up blocked workers for one server.
        static CONNECTING: Mutex<Vec<GUID>> = Mutex::new(Vec::new());
        {
            let mut active = CONNECTING.lock().ok()?;
            if claimed.load(Ordering::Acquire) || active.contains(&clsid) {
                return None;
            }
            active.push(clsid);
        }
        let result = unsafe {
            CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER | CLSCTX_NO_CODE_DOWNLOAD)
        };
        CONNECTING.lock().ok()?.retain(|id| *id != clsid);
        result.ok()
    };
    package_activator(app_id)
        .and_then(create)
        .or_else(|| registered_activator(app_id).and_then(create))
        .or_else(|| {
            is_edge(app_id)
                .then_some(EDGE_STABLE_ACTIVATOR)
                .and_then(create)
        })
        .or_else(|| shortcut_activator(app_id).and_then(create))
}

// Packaged apps can declare different callbacks for each application in
// the same package. Resolve the installed package through Windows.
fn package_activator(app_id: &str) -> Option<GUID> {
    let (family, application) = app_id.split_once('!')?;
    let info =
        windows::ApplicationModel::AppInfo::GetFromAppUserModelId(&HSTRING::from(app_id)).ok()?;
    let package = info.Package().ok()?;
    if package.Id().ok()?.FamilyName().ok()? != family {
        return None;
    }
    let path = std::path::PathBuf::from(package.InstalledPath().ok()?.to_os_string())
        .join("AppxManifest.xml");
    let manifest = std::fs::read_to_string(path).ok()?;
    manifest_activator(&manifest, application)
}

fn manifest_activator(manifest: &str, application: &str) -> Option<GUID> {
    let doc = roxmltree::Document::parse(manifest).ok()?;
    let app = doc.descendants().find(|node| {
        node.tag_name().name() == "Application" && node.attribute("Id") == Some(application)
    })?;
    let tag = app.descendants().find(|node| {
        node.tag_name().name() == "ToastNotificationActivation"
            && node.parent().and_then(|p| p.attribute("Category"))
                == Some("windows.toastNotificationActivation")
    })?;
    parse_clsid(tag.attribute("ToastActivatorCLSID")?)
}

pub(super) fn parse_clsid(value: &str) -> Option<GUID> {
    let guid = value
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or(value);
    if guid.len() != 36 || guid.contains('\0') {
        return None;
    }
    let id = unsafe { CLSIDFromString(&HSTRING::from(format!("{{{guid}}}"))) }.ok()?;
    (id != GUID::zeroed()).then_some(id)
}

// Some desktop apps (including Spark Desktop) declare their toast callback
// only on the Start menu shortcut. Match the actual app ID, never the title.
fn shell_activator(item: &IShellItem2, app_id: &str) -> Option<GUID> {
    let id = shell_string(unsafe { item.GetString(&PKEY_AppUserModel_ID) }.ok()?)?;
    if id != app_id {
        return None;
    }
    let clsid = unsafe { item.GetCLSID(&PKEY_AppUserModel_ToastActivatorCLSID) }.ok()?;
    (clsid != GUID::zeroed()).then_some(clsid)
}

fn shortcut_activator(app_id: &str) -> Option<GUID> {
    use std::os::windows::fs::MetadataExt;
    // The virtual AppsFolder can expose the property even without a
    // physical .lnk in either Programs tree. Require the exact declared ID.
    if super::notifications::valid_start_entry(app_id) {
        let path = HSTRING::from(format!(r"shell:AppsFolder\{app_id}"));
        if let Ok(item) = unsafe { SHCreateItemFromParsingName(&path, None) }
            && let Some(id) = shell_activator(&item, app_id)
        {
            return Some(id);
        }
    }
    if app_id.contains('!') {
        return None;
    }
    let mut dirs = [FOLDERID_CommonPrograms, FOLDERID_Programs]
        .into_iter()
        .filter_map(known_folder)
        .collect::<Vec<_>>();
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                continue;
            }
            let path = entry.path();
            if meta.is_dir() {
                dirs.push(path);
                continue;
            }
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
            {
                continue;
            }
            let Ok(item): Result<IShellItem2> =
                (unsafe { SHCreateItemFromParsingName(&HSTRING::from(path.as_path()), None) })
            else {
                continue;
            };
            if let Some(clsid) = shell_activator(&item, app_id) {
                return Some(clsid);
            }
        }
    }
    None
}

fn registered_activator(app_id: &str) -> Option<GUID> {
    if app_id.contains(['\\', '/']) {
        return None;
    }
    let key = HSTRING::from(format!("AppUserModelId\\{app_id}"));
    // A braced GUID plus its trailing null.
    let mut value = [0u16; 39];
    let mut value_bytes = std::mem::size_of_val(&value) as u32;
    unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            &key,
            w!("CustomActivator"),
            RRF_RT_REG_SZ,
            None,
            Some(value.as_mut_ptr().cast()),
            Some(&mut value_bytes),
        )
        .ok()
        .ok()?;
        let end = value.iter().position(|&c| c == 0)?;
        parse_clsid(&String::from_utf16(&value[..end]).ok()?)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "connects to installed notification handlers without delivering clicks"]
    fn installed_desktop_callbacks() {
        use super::*;
        let ids = std::env::var("WINOTCH_TEST_APP_IDS").unwrap();
        in_apartment(|| {
            for id in ids.split(';') {
                assert!(app_activator(id, &AtomicBool::new(false)).is_some(), "{id}");
            }
            Ok(())
        })
        .unwrap();
    }

    #[test]
    #[ignore = "requires the Windows GPUI executor and a simulated slow server"]
    fn late_handler_cannot_activate_after_fallback() {
        use super::*;
        let app = gpui_platform::headless();
        let executor = app.background_executor();
        let (release, wait) = std::sync::mpsc::channel();
        let (tx, rx) = std::sync::mpsc::channel();
        let result =
            futures_lite::future::block_on(resolve_with_timeout(&executor, move |claimed| {
                wait.recv_timeout(Duration::from_secs(10)).unwrap();
                tx.send(claimed.swap(true, Ordering::AcqRel)).unwrap();
                Ok(Activation::Finished(OpenOutcome::CallbackAccepted))
            }))
            .unwrap();
        assert!(matches!(result, Activation::AppOnly));
        release.send(()).unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(2)).unwrap());
    }

    #[test]
    fn nvidia_rewards_uses_the_source_app() {
        let xml =
            br#"<toast activationType="protocol" launch="nvidiaapp://route/#nvapp/rewards"/>"#;
        assert!(super::body_action("com.nvidia.nvapp".into(), xml).is_none());
        assert!(matches!(
            super::body_action("other".into(), xml),
            Some(super::BodyAction::Protocol { .. })
        ));
    }

    #[test]
    fn original_protocol_target_and_opaque_launch_survive_decoding() {
        let xml = r#"<toast activationType="protocol" protocolActivationTargetApplicationPfn="App_123" launch="sample:open?a=1&amp;b=2"><actions><action arguments="delete"/></actions></toast>"#;
        assert!(matches!(super::body_action("app".into(), xml.as_bytes()),
            Some(super::BodyAction::Protocol { link, target:Some(target) }) if link == "sample:open?a=1&b=2" && target=="App_123"));
        let xml = r#"<toast launch="opaque|📨|a&amp;b"/>"#;
        let mut bytes = [0xfeff]
            .into_iter()
            .chain(xml.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        assert!(matches!(super::body_action("app".into(), &bytes),
            Some(super::BodyAction::Callback {app_id,args}) if app_id=="app" && args=="opaque|📨|a&b"));
        bytes.pop();
        assert!(super::body_action("app".into(), &bytes).is_none());
    }

    #[test]
    fn callback_guids_accept_both_registry_formats_and_reject_invalid_values() {
        let guid = "12345678-abcd-1234-abcd-0123456789ab";
        assert!(super::parse_clsid(guid).is_some());
        assert_eq!(
            super::parse_clsid(guid),
            super::parse_clsid(&format!("{{{guid}}}"))
        );
        for invalid in ["00000000-0000-0000-0000-000000000000", "Other.App", "{bad}"] {
            assert!(super::parse_clsid(invalid).is_none());
        }
    }
    use super::{EDGE_STABLE_PACKAGE, find_payload, is_edge, launch_arguments};
    use crate::windows::notifications::{Toast, ToastKey};
    use rusqlite::{Connection, params};

    #[test]
    #[ignore = "requires installed packages specified by WINOTCH_TEST_APP_IDS"]
    fn installed_package_handlers() {
        let ids = std::env::var("WINOTCH_TEST_APP_IDS").unwrap();
        unsafe { super::CoInitializeEx(None, super::COINIT_MULTITHREADED).unwrap() };
        let mut missing = vec![];
        for id in ids.split(';') {
            if super::package_activator(id).is_none() {
                missing.push(id);
            }
        }
        unsafe { super::CoUninitialize() };
        assert!(missing.is_empty(), "unresolved apps: {missing:?}");
    }

    #[test]
    fn manifest_matches_only_the_clicked_application() {
        let xml = r#"<Package xmlns="example" xmlns:d="desktop"><Applications>
        <Application Id="Main"><Extensions><d:Extension Category="windows.toastNotificationActivation">
        <d:ToastNotificationActivation ToastActivatorCLSID="12345678-abcd-1234-abcd-0123456789ab"/>
        </d:Extension></Extensions></Application>
        <Application Id="Helper"/>
        </Applications></Package>"#;
        assert_eq!(
            super::manifest_activator(xml, "Main"),
            Some(super::GUID::from_u128(
                0x12345678_abcd_1234_abcd_0123456789ab
            ))
        );
        assert!(super::manifest_activator(xml, "Helper").is_none());
        assert!(super::manifest_activator(xml, "Missing").is_none());
    }

    #[test]
    fn protocol_click_preserves_link_without_running_button_actions() {
        let xml = r#"<toast activationType="protocol" launch="chat-app://thread/45?a=1&amp;b=2"><actions><action arguments="delete"/></actions></toast>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        assert_eq!(
            super::protocol_link(doc.root_element()),
            Some("chat-app://thread/45?a=1&b=2")
        );
        for value in [
            "file:///test.exe",
            "C:/program.exe",
            "data:text/plain,hello",
            "shell:AppsFolder",
            "not a link",
            "javascript:alert(1)",
        ] {
            let xml = format!(r#"<toast activationType="protocol" launch="{value}"/>"#);
            let doc = roxmltree::Document::parse(&xml).unwrap();
            assert!(super::protocol_link(doc.root_element()).is_none());
        }
    }

    #[test]
    fn desktop_click_preserves_message_identity_and_ignores_buttons() {
        let xml = r#"<toast launch='{"messagePk":124,"type":"test&amp;mail"}'>
            <actions><action arguments="archive"/></actions>
        </toast>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        assert_eq!(
            launch_arguments(doc.root_element(), "com.readdle.SparkDesktop"),
            Some(r#"{"messagePk":124,"type":"test&mail"}"#)
        );
    }

    #[test]
    fn no_body_action_falls_back_to_app() {
        for xml in [
            r#"<toast/>"#,
            r#"<toast launch=""/>"#,
            r#"<toast activationType="protocol" launch="example:test"/>"#,
            r#"<toast activationType="background" launch="dismiss"/>"#,
        ] {
            let doc = roxmltree::Document::parse(xml).unwrap();
            assert_eq!(
                launch_arguments(doc.root_element(), "com.readdle.SparkDesktop"),
                None
            );
        }
    }

    #[test]
    fn browser_body_action_preserves_the_original_arguments() {
        let xml = r#"<toast launch="program&#10;zen&#10;windowsTag&#10;example"><actions>
            <action arguments="different-button-action"/>
        </actions></toast>"#;
        let document = roxmltree::Document::parse(xml).unwrap();
        assert_eq!(
            launch_arguments(document.root_element(), "ZenToast-F0DC299D809B9700"),
            Some("program\nzen\nwindowsTag\nexample")
        );

        for xml in [
            r#"<toast launch="skipNotificationServer&#10;true"/>"#,
            r#"<toast activationType="protocol" launch="windowsTag&#10;example"/>"#,
            r#"<toast launch="program&#10;windowsTag&#10;other&#10;value"/>"#,
        ] {
            let document = roxmltree::Document::parse(xml).unwrap();
            assert_eq!(
                launch_arguments(document.root_element(), "ZenToast-F0DC299D809B9700"),
                None
            );
        }
    }

    #[test]
    fn edge_site_notifications_keep_the_opaque_body_action() {
        assert!(is_edge(
            "Microsoft.MicrosoftEdge.Stable_8wekyb3d8bbwe!https://example.com/"
        ));
        assert!(!is_edge("OtherApp!https://example.com/"));

        let xml = r#"<toast launch="origin|0|Default|action&amp;data"/>"#;
        let document = roxmltree::Document::parse(xml).unwrap();
        assert_eq!(
            launch_arguments(document.root_element(), "MSEdge"),
            Some("origin|0|Default|action&data")
        );
        assert_eq!(
            launch_arguments(document.root_element(), "ZenToast-F0DC299D809B9700"),
            None
        );
    }

    #[test]
    fn edge_main_app_id_resolves_only_the_matching_site_toast() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE NotificationHandler (RecordId INTEGER, PrimaryId TEXT);
             CREATE TABLE Notification (Id INTEGER, ArrivalTime INTEGER, HandlerId INTEGER,
                                        Type TEXT, Payload BLOB);
             INSERT INTO Notification VALUES (7, 42, 1, 'toast', x'01');",
        )
        .unwrap();
        let site_id = format!("{EDGE_STABLE_PACKAGE}https://example.com/");
        db.execute(
            "INSERT INTO NotificationHandler VALUES (1, ?1)",
            params![site_id],
        )
        .unwrap();
        let mut toast = Toast {
            key: ToastKey { id: 7, created: 42 },
            app_id: format!("{EDGE_STABLE_PACKAGE}App"),
            app_name: String::new(),
            title: String::new(),
            body: String::new(),
        };
        assert_eq!(find_payload(&db, &toast), Some((site_id, vec![1])));
        toast.key.created -= 1;
        assert_eq!(find_payload(&db, &toast), None);
        toast.key.created += 1;
        db.execute("UPDATE Notification SET Payload = '<toast/>'", [])
            .unwrap();
        assert_eq!(find_payload(&db, &toast).unwrap().1, b"<toast/>");
        db.execute("INSERT INTO Notification SELECT * FROM Notification", [])
            .unwrap();
        assert_eq!(find_payload(&db, &toast), None);
        db.execute("DELETE FROM Notification WHERE rowid=2", [])
            .unwrap();
        toast.app_id = "OtherBrowser".into();
        assert_eq!(find_payload(&db, &toast), None);
    }
}
