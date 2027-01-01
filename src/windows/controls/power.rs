//! Enumerate the user's installed power plans; never create or overwrite plans.
use super::devices::{Choice, Target};
use windows::{
    Win32::{
        Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, HLOCAL, LocalFree},
        System::Power::{
            ACCESS_SCHEME, PowerEnumerate, PowerGetActiveScheme, PowerReadFriendlyName,
            PowerSetActiveScheme,
        },
    },
    core::{GUID, Result},
};

fn active() -> Result<GUID> {
    let mut ptr = std::ptr::null_mut();
    unsafe {
        PowerGetActiveScheme(None, &mut ptr).ok()?;
        let guid = *ptr;
        let _ = LocalFree(Some(HLOCAL(ptr.cast())));
        Ok(guid)
    }
}

fn name(guid: &GUID) -> Result<String> {
    let mut bytes = 0;
    let status = unsafe { PowerReadFriendlyName(None, Some(guid), None, None, None, &mut bytes) };
    if status != ERROR_MORE_DATA {
        status.ok()?;
    }
    let mut buffer = vec![0u16; (bytes as usize).div_ceil(2)];
    unsafe {
        PowerReadFriendlyName(
            None,
            Some(guid),
            None,
            None,
            Some(buffer.as_mut_ptr().cast()),
            &mut bytes,
        )
        .ok()?;
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Ok(String::from_utf16_lossy(&buffer[..end]))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub id: GUID,
    pub name: String,
}

pub fn current() -> Result<Plan> {
    let id = active()?;
    Ok(Plan {
        id,
        name: name(&id)?,
    })
}

pub fn plans() -> Result<Vec<Choice>> {
    let selected = active()?;
    let mut plans = Vec::new();
    for index in 0.. {
        let mut guid = GUID::zeroed();
        let mut bytes = std::mem::size_of::<GUID>() as u32;
        let status = unsafe {
            PowerEnumerate(
                None,
                None,
                None,
                ACCESS_SCHEME,
                index,
                Some((&mut guid as *mut GUID).cast()),
                &mut bytes,
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        status.ok()?;
        plans.push(Choice {
            name: name(&guid).unwrap_or_else(|_| format!("Power plan {guid:?}")),
            selected: selected == guid,
            status: if selected == guid { "Active" } else { "Select" }.into(),
            target: Target::PowerScheme(guid),
        });
    }
    plans.sort_by_key(|a| a.name.to_lowercase());
    Ok(plans)
}

pub fn select(guid: GUID) -> Result<()> {
    unsafe {
        PowerSetActiveScheme(None, Some(&guid)).ok()?;
    }
    if active()? != guid {
        return Err(windows::core::Error::from_hresult(
            windows::Win32::Foundation::E_FAIL,
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "temporarily switches Windows power plans, then restores the original plan"]
    fn native_plans_match_active_and_allow_selection() {
        let active = super::active().unwrap();
        struct Restore(windows::core::GUID);
        impl Drop for Restore {
            fn drop(&mut self) {
                let _ = super::select(self.0);
            }
        }
        let restore = Restore(active);
        let plans = super::plans().unwrap();
        assert!(!plans.is_empty());
        assert_eq!(plans.iter().filter(|p| p.selected).count(), 1);
        assert_eq!(
            plans.iter().find(|p| p.selected).unwrap().name,
            super::current().unwrap().name
        );
        super::select(active).unwrap();
        assert_eq!(super::active().unwrap(), active);
        if let Some(alternative) = plans.iter().find(|p| !p.selected) {
            let super::Target::PowerScheme(guid) = alternative.target else {
                unreachable!()
            };
            super::select(guid).unwrap();
            assert_eq!(super::current().unwrap().name, alternative.name);
        }
        drop(restore);
        assert_eq!(
            super::active().unwrap(),
            active,
            "original power plan was not restored"
        );
        for plan in plans {
            eprintln!(
                "{}{}",
                plan.name,
                if plan.selected { " (active)" } else { "" }
            );
        }
    }
}
