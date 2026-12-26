//! Shell file-message drops across the administrator/desktop boundary.
mod hover;
use super::{DropEvent, DropState, drop_paths};
use ::windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Shell::{DefSubclassProc, DragFinish, HDROP, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                ChangeWindowMessageFilterEx, MSGFLT_ALLOW, WM_COPYDATA, WM_DROPFILES, WM_NCDESTROY,
                WM_TIMER,
            },
        },
    },
    core::{Error, Result},
};

struct Target {
    state: DropState,
    events: async_channel::Sender<DropEvent>,
    hover: hover::Hover,
}

pub(super) fn register(
    hwnd: HWND,
    state: DropState,
    events: async_channel::Sender<DropEvent>,
) -> Result<()> {
    // Only allow the Shell's file-drop protocol on this HWND, not general
    // messages or process-wide filters. 0x49 carries its shared global data.
    unsafe {
        for message in [WM_DROPFILES, WM_COPYDATA, 0x0049] {
            ChangeWindowMessageFilterEx(hwnd, message, MSGFLT_ALLOW, None)?;
        }
        let target = Box::new(Target {
            state: state.clone(),
            hover: hover::Hover::install(hwnd, state.clone(), events.clone())?,
            events,
        });
        let raw = Box::into_raw(target);
        if !SetWindowSubclass(hwnd, Some(window_proc), 1, raw as usize).as_bool() {
            drop(Box::from_raw(raw));
            return Err(Error::from_win32());
        }
        state.0.legacy_window.set(Some(hwnd));
        state.sync_legacy();
    }
    Ok(())
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    let target = unsafe { &*(data as *const Target) };
    match message {
        WM_DROPFILES => {
            target.hover.dropped();
            let drop = HDROP(wparam.0 as *mut _);
            let paths = if target.state.accepts_files() {
                drop_paths(drop)
            } else {
                Vec::new()
            };
            // WM_DROPFILES transfers the HDROP to the receiver, unlike the OLE
            // STGMEDIUM path, which is released by ReleaseStgMedium.
            unsafe { DragFinish(drop) };
            if !paths.is_empty() {
                let _ = target.events.try_send(DropEvent::Dropped(paths));
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == hover::RELEASE_TIMER => {
            target.hover.released();
            LRESULT(0)
        }
        WM_NCDESTROY => {
            target.state.0.legacy_window.set(None);
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(window_proc), id);
                drop(Box::from_raw(data as *mut Target));
                DefSubclassProc(hwnd, message, wparam, lparam)
            }
        }
        _ => unsafe { DefSubclassProc(hwnd, message, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::clipboard::{ClipboardMemory, dropfiles_bytes};
    use ::windows::{
        Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GWL_EXSTYLE, GetWindowLongW, SendMessageW,
            WINDOW_EX_STYLE, WS_EX_ACCEPTFILES, WS_POPUP,
        },
        core::w,
    };

    struct TestWindow(HWND);
    impl Drop for TestWindow {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }

    #[test]
    fn shell_file_messages_stage_unicode_paths_and_release_window_state() {
        let window = TestWindow(unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("Shelf test"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        });
        let directory = tempfile::tempdir().unwrap();
        let paths = vec![
            directory.path().join("試験 📂.txt"),
            directory.path().join("Folder"),
        ];
        std::fs::write(&paths[0], "original").unwrap();
        std::fs::create_dir(&paths[1]).unwrap();
        let state = DropState::default();
        let (send, receive) = async_channel::unbounded();
        register(window.0, state.clone(), send).unwrap();
        let accepting =
            || unsafe { GetWindowLongW(window.0, GWL_EXSTYLE) as u32 & WS_EX_ACCEPTFILES.0 != 0 };
        let deliver = || {
            let memory = ClipboardMemory::new(&dropfiles_bytes(&paths)).unwrap();
            let handle = memory.0;
            std::mem::forget(memory);
            unsafe {
                SendMessageW(
                    window.0,
                    WM_DROPFILES,
                    Some(WPARAM(handle.0 as usize)),
                    None,
                )
            };
        };
        assert!(!accepting());
        state.set_enabled(true);
        assert!(accepting());
        deliver();
        assert!(matches!(receive.try_recv(), Ok(DropEvent::Dropped(p)) if p == paths));
        assert_eq!(std::fs::read_to_string(&paths[0]).unwrap(), "original");
        assert!(paths[1].is_dir());

        state.set_outgoing(true);
        assert!(!accepting());
        deliver();
        assert!(receive.is_empty());
        state.set_outgoing(false);
        assert!(accepting());
        state.set_enabled(false);
        assert!(!accepting());
        deliver();
        assert!(receive.is_empty());

        drop(window);
        assert!(state.0.legacy_window.get().is_none());
        assert_eq!(std::rc::Rc::strong_count(&state.0), 1);
        assert!(receive.is_closed());
    }
}
