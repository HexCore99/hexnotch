use super::{
    notification_history::{EDGE_STABLE_PACKAGE, find_payload, open_history},
    notifications::{Toast, browser_start_app_id},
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
    core::{GUID, HSTRING, PCWSTR, w},
};

// Edge Stable declares this activator for its notification helper.
const EDGE_STABLE_ACTIVATOR: GUID = GUID::from_u128(0x628ace20_b77a_456f_a88d_547db6ceedd5);

pub(super) fn is_edge(app_id: &str) -> bool {
    app_id == "MSEdge" || app_id.starts_with(EDGE_STABLE_PACKAGE)
}

enum Activation {
    Delivered,
    Protocol {
        link: String,
        target: Option<String>,
    },
}

pub(super) async fn activate(toast: Toast, executor: &gpui::BackgroundExecutor) -> bool {
    match executor.spawn(async move { dispatch(&toast) }).await {
        Some(Activation::Delivered) => true,
        Some(Activation::Protocol { link, target }) => launch_protocol(&link, target.as_deref())
            .await
            .unwrap_or(false),
        None => false,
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

fn dispatch(toast: &Toast) -> Option<Activation> {
    let (app_id, payload) = find_payload(&open_history()?, toast)?;
    let xml = std::str::from_utf8(&payload).ok()?;
    let document = roxmltree::Document::parse(xml).ok()?;
    if let Some(link) = protocol_link(document.root_element()) {
        let target = document
            .root_element()
            .attribute("protocolActivationTargetApplicationPfn")
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        return Some(Activation::Protocol {
            link: link.to_owned(),
            target,
        });
    }
    let args = launch_arguments(document.root_element(), &app_id)?;

    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()? };
    let result = send_to_app(&app_id, args);
    unsafe { CoUninitialize() };
    result.map(|_| Activation::Delivered)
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

fn send_to_app(app_id: &str, args: &str) -> Option<()> {
    let activator = app_activator(app_id)?;
    unsafe {
        let _ = CoAllowSetForegroundWindow(&activator, None);
        activator.Activate(&HSTRING::from(app_id), &HSTRING::from(args), &[])
    }
    .ok()
}

fn app_activator(app_id: &str) -> Option<INotificationActivationCallback> {
    let clsid = if is_edge(app_id) {
        EDGE_STABLE_ACTIVATOR
    } else {
        registered_activator(app_id)
            .or_else(|| package_activator(app_id))
            .or_else(|| shortcut_activator(app_id))?
    };
    unsafe { CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER | CLSCTX_NO_CODE_DOWNLOAD) }.ok()
}

// Packaged apps can declare different callbacks for each application in
// the same package. Resolve the installed package through Windows.
fn package_activator(app_id: &str) -> Option<GUID> {
    let (family, application) = app_id.split_once('!')?;
    let info =
        windows::ApplicationModel::AppInfo::GetFromAppUserModelId(&HSTRING::from(app_id)).ok()?;
    let package = info.Package().ok()?;
    if package.Id().ok()?.FamilyName().ok()?.to_string() != family {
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
    let guid = tag
        .attribute("ToastActivatorCLSID")?
        .trim_matches(['{', '}']);
    let id = unsafe { CLSIDFromString(&HSTRING::from(format!("{{{guid}}}"))) }.ok()?;
    (id != GUID::zeroed()).then_some(id)
}

// Some desktop apps (including Spark Desktop) declare their toast callback
// only on the Start menu shortcut. Match the actual app ID, never the title.
fn shortcut_activator(app_id: &str) -> Option<GUID> {
    use std::os::windows::fs::MetadataExt;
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
            let Ok(item): Result<IShellItem2, _> =
                (unsafe { SHCreateItemFromParsingName(&HSTRING::from(path.as_path()), None) })
            else {
                continue;
            };
            let id = unsafe { item.GetString(&PKEY_AppUserModel_ID) }
                .ok()
                .and_then(shell_string);
            if id.as_deref() == Some(app_id)
                && let Ok(clsid) = unsafe { item.GetCLSID(&PKEY_AppUserModel_ToastActivatorCLSID) }
                && clsid != GUID::zeroed()
            {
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
        CLSIDFromString(PCWSTR(value.as_ptr())).ok()
    }
}

#[cfg(test)]
mod tests {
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
        let xml = r#"<toast launch='{"messageId":124,"folder":"a&amp;b"}'>
            <actions><action arguments="archive"/></actions>
        </toast>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        assert_eq!(
            launch_arguments(doc.root_element(), "com.readdle.SparkDesktop"),
            Some(r#"{"messageId":124,"folder":"a&b"}"#)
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
        toast.app_id = "OtherBrowser".into();
        assert_eq!(find_payload(&db, &toast), None);
    }
}
