//! Read-only ADLX bindings. Vtable prefixes follow GPUOpen's SDK/Include
//! ISystem.h and IPerformanceMonitoring.h (1.0 through 2.0), plus the
//! optional IADLXGPU2 from ISystem2.h. Unused slots are pointer-sized.
use std::{
    ffi::c_void,
    ptr,
    sync::{Mutex, MutexGuard},
};
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HMODULE, LUID},
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::{s, w},
};

type Raw = *mut c_void;
type Out = *mut Raw;
type Get = unsafe extern "system" fn(Raw, Out) -> i32;
type Power = unsafe extern "system" fn(Raw, *mut f64) -> i32;
type Terminate = unsafe extern "C" fn() -> i32;

// IADLXSystem is owned by the runtime and has no IADLXInterface prefix.
#[repr(C)]
struct System {
    _hybrid: usize,
    gpus: Get,
    _unused: [usize; 7],
    monitoring: Get,
}

#[repr(C)]
struct Interface {
    _acquire: usize,
    release: unsafe extern "system" fn(Raw) -> i32,
    query: unsafe extern "system" fn(Raw, *const u16, Out) -> i32,
}

#[repr(C)]
struct List {
    base: Interface,
    size: unsafe extern "system" fn(Raw) -> u32,
    _unused: [usize; 7],
    at_gpu: unsafe extern "system" fn(Raw, u32, Out) -> i32,
}

#[repr(C)]
struct Gpu2 {
    base: Interface,
    _unused: [usize; 31],
    luid: unsafe extern "system" fn(Raw, *mut LUID) -> i32,
}

#[repr(C)]
struct Monitoring {
    base: Interface,
    _unused: [usize; 15],
    current: unsafe extern "system" fn(Raw, Raw, Out) -> i32,
}

#[repr(C)]
struct Metrics {
    base: Interface,
    _unused: [usize; 6],
    gpu: Power,
    board: Power,
}

// All objects except System own one reference and begin with Interface.
// Only construct inside the live session with the matching ADLX out parameter.
struct Object<T>(Raw, std::marker::PhantomData<T>);
impl<T> Object<T> {
    unsafe fn get(call: impl FnOnce(Out) -> i32) -> Option<Self> {
        let mut raw = ptr::null_mut();
        (call(&mut raw) == 0 && !raw.is_null()).then(|| Self(raw, std::marker::PhantomData))
    }
    fn table(&self) -> &T {
        unsafe { &**self.0.cast::<*const T>() }
    }
}
impl<T> Drop for Object<T> {
    fn drop(&mut self) {
        unsafe {
            ((**self.0.cast::<*const Interface>()).release)(self.0);
        }
    }
}

struct Library(HMODULE);
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}

pub(super) struct Adlx {
    system: Raw,
    terminate: Terminate,
    _library: Library,
    _session: MutexGuard<'static, ()>,
}
impl Drop for Adlx {
    fn drop(&mut self) {
        unsafe {
            (self.terminate)();
        }
    }
}

impl Adlx {
    pub(super) fn load() -> Option<Self> {
        // Meter workers can briefly overlap when settings change. ADLX
        // initialization and termination are process-wide.
        static SESSION: Mutex<()> = Mutex::new(());
        let guard = SESSION.lock().ok()?;
        #[cfg(target_pointer_width = "64")]
        let name = w!("amdadlx64.dll");
        #[cfg(target_pointer_width = "32")]
        let name = w!("amdadlx32.dll");
        unsafe {
            let library = Library(LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?);
            let version: unsafe extern "C" fn(*mut u64) -> i32 =
                std::mem::transmute(GetProcAddress(library.0, s!("ADLXQueryFullVersion"))?);
            let init: unsafe extern "C" fn(u64, Out) -> i32 =
                std::mem::transmute(GetProcAddress(library.0, s!("ADLXInitialize"))?);
            let terminate: Terminate =
                std::mem::transmute(GetProcAddress(library.0, s!("ADLXTerminate"))?);
            let mut full = 0;
            let mut system = ptr::null_mut();
            if version(&mut full) != 0
                || !matches!(full >> 48, 1 | 2)
                || init(full, &mut system) != 0
            {
                return None;
            }
            let session = Self {
                system,
                terminate,
                _library: library,
                _session: guard,
            };
            (!system.is_null()).then_some(session)
        }
    }

    pub(super) fn watts(&self, id: LUID, single_amd: bool) -> Option<f64> {
        unsafe {
            let system = &**self.system.cast::<*const System>();
            let list = Object::<List>::get(|out| (system.gpus)(self.system, out))?;
            let count = (list.table().size)(list.0);
            for i in 0..count {
                let Some(gpu) =
                    Object::<Interface>::get(|out| (list.table().at_gpu)(list.0, i, out))
                else {
                    continue;
                };
                let actual = Object::<Gpu2>::get(|out| {
                    (gpu.table().query)(gpu.0, w!("IADLXGPU2").as_ptr(), out)
                })
                .and_then(|gpu2| {
                    let mut luid = LUID::default();
                    ((gpu2.table().luid)(gpu2.0, &mut luid) == 0).then_some(luid)
                });
                if !matches_adapter(id, actual, single_amd && count == 1) {
                    continue;
                }
                let monitor =
                    Object::<Monitoring>::get(|out| (system.monitoring)(self.system, out))?;
                let metrics =
                    Object::<Metrics>::get(|out| (monitor.table().current)(monitor.0, gpu.0, out))?;
                return read_power(|out| (metrics.table().board)(metrics.0, out))
                    .or_else(|| read_power(|out| (metrics.table().gpu)(metrics.0, out)));
            }
        }
        None
    }
}

fn matches_adapter(expected: LUID, actual: Option<LUID>, unambiguous: bool) -> bool {
    // Older drivers lack IADLXGPU2. Never guess between multiple AMD GPUs.
    actual.map_or(unambiguous, |id| id == expected)
}

fn read_power(read: impl FnOnce(&mut f64) -> i32) -> Option<f64> {
    let mut value = 0.;
    (read(&mut value) == 0 && value > 0. && value <= 2000.).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_drivers_require_one_radeon() {
        let id = LUID {
            LowPart: 5,
            HighPart: 1,
        };
        assert!(matches_adapter(id, Some(id), false));
        assert!(!matches_adapter(id, Some(LUID { HighPart: 2, ..id }), true));
        assert!(matches_adapter(id, None, true));
        assert!(!matches_adapter(id, None, false));
    }

    #[test]
    fn rejects_errors_and_invalid_watts() {
        for (status, watts) in [(3, 100.), (0, 0.), (0, -1.), (0, f64::NAN), (0, 2001.)] {
            assert_eq!(
                read_power(|v| {
                    *v = watts;
                    status
                }),
                None
            );
        }
        assert_eq!(
            read_power(|v| {
                *v = 123.5;
                0
            }),
            Some(123.5)
        );
    }
}
