//! Own the session override only while a functioning manager is installed.
//! Disable docking specifically. The master WINARRANGING switch also
//! controls pulling maximized windows down from the title bar.
//! Leaving SPIF_UPDATEINIFILE out keeps the user's sign-in default intact.
use ::windows::{
    Win32::UI::WindowsAndMessaging::{
        SPI_GETDOCKMOVING, SPI_SETDOCKMOVING, SPIF_SENDCHANGE, SystemParametersInfoW,
    },
    core::{BOOL, Result},
};

fn enabled() -> Result<bool> {
    let mut value = BOOL::default();
    unsafe {
        SystemParametersInfoW(
            SPI_GETDOCKMOVING,
            0,
            Some((&raw mut value).cast()),
            Default::default(),
        )?;
    }
    Ok(value.as_bool())
}

fn set_enabled(value: bool) -> Result<()> {
    // Some Windows builds read uiParam even though the documented switch
    // is pvParam. Pass the same BOOL value in both and verify the result.
    unsafe {
        SystemParametersInfoW(
            SPI_SETDOCKMOVING,
            u32::from(value),
            value.then_some(std::ptr::without_provenance_mut(1)),
            SPIF_SENDCHANGE,
        )?;
    }
    Ok(())
}

#[derive(Default)]
pub struct Snap {
    restore: bool,
}

impl Snap {
    pub fn sync(&mut self, active: bool) -> bool {
        let result = self.apply(active, enabled, set_enabled);
        if !matches!(result, Ok(true)) {
            crate::diagnostic_error!(
                "Could not synchronize Windows Snap (manager active {active}): {result:?}"
            );
        }
        matches!(result, Ok(true))
    }

    fn apply(
        &mut self,
        active: bool,
        mut read: impl FnMut() -> Result<bool>,
        mut write: impl FnMut(bool) -> Result<()>,
    ) -> Result<bool> {
        if !active && !self.restore {
            return Ok(true);
        }
        if active {
            if !read()? {
                return Ok(true);
            }
            write(false)?;
            self.restore = true;
            return read().map(|on| !on);
        }
        if !read()? {
            write(true)?;
            if !read()? {
                return Ok(false);
            }
        }
        self.restore = false;
        Ok(true)
    }
}

impl Drop for Snap {
    fn drop(&mut self) {
        self.sync(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn only_restore_when_we_disabled_snap() {
        for initial in [true, false] {
            let value = Cell::new(initial);
            let mut writes = vec![];
            let mut snap = std::mem::ManuallyDrop::new(Snap::default());
            for active in [false, true, true, false, false] {
                assert!(
                    snap.apply(
                        active,
                        || Ok(value.get()),
                        |set| {
                            writes.push(set);
                            value.set(set);
                            Ok(())
                        }
                    )
                    .unwrap()
                );
                assert_eq!(value.get(), initial && !active);
            }
            assert_eq!(writes, if initial { vec![false, true] } else { vec![] });
        }
    }

    #[test]
    #[ignore = "temporarily suspends Windows Snap on the interactive desktop"]
    fn live_toggle_restores_original_setting() {
        use ::windows::Win32::UI::WindowsAndMessaging::{
            SPI_GETDRAGFROMMAXIMIZE, SPI_GETWINARRANGING,
        };
        let setting = |action| {
            let mut v = BOOL::default();
            unsafe {
                SystemParametersInfoW(action, 0, Some((&raw mut v).cast()), Default::default())
                    .unwrap()
            };
            v.as_bool()
        };
        let master = setting(SPI_GETWINARRANGING);
        let drag = setting(SPI_GETDRAGFROMMAXIMIZE);
        let initial = enabled().unwrap();
        {
            let mut snap = Snap::default();
            assert!(snap.sync(true));
            assert!(!enabled().unwrap());
            assert_eq!(setting(SPI_GETWINARRANGING), master);
            assert_eq!(setting(SPI_GETDRAGFROMMAXIMIZE), drag);
            assert!(snap.sync(true));
        }
        assert_eq!(enabled().unwrap(), initial);
        assert_eq!(setting(SPI_GETDRAGFROMMAXIMIZE), drag);
    }
}
