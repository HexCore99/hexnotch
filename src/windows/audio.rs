use std::{
    os::windows::ffi::OsStrExt,
    path::Path,
    sync::atomic::{AtomicU8, Ordering},
};

use ::windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    Media::Audio::{
        Endpoints::{IAudioEndpointVolume, IAudioMeterInformation},
        IMMDeviceEnumerator, MMDeviceEnumerator, PlaySoundW, SND_ASYNC, SND_FILENAME, SND_FLAGS,
        SND_MEMORY, SND_NODEFAULT, SND_NOSTOP, SND_SYSTEM, eMultimedia, eRender,
    },
    System::{
        Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize,
        },
        LibraryLoader::GetModuleHandleW,
    },
    UI::{
        Input::KeyboardAndMouse::{VK_VOLUME_DOWN, VK_VOLUME_UP},
        WindowsAndMessaging::{
            CallNextHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, SetWindowsHookExW,
            UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_SYSKEYDOWN,
        },
    },
};
use ::windows::{
    Foundation::{TimeSpan, TypedEventHandler},
    Media::{
        Core::MediaSource,
        Playback::{MediaPlayer, MediaPlayerAudioCategory},
    },
    Storage::{
        StorageFile,
        Streams::{DataWriter, InMemoryRandomAccessStream},
    },
    core::{HSTRING, PCWSTR},
};

use crate::appearance::{AlertSound, NotificationSounds};

pub mod mixer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Volume {
    pub percent: u8,
    pub muted: bool,
}

pub struct OutputVolume {
    pub device_id: String,
    pub volume: Volume,
    pub peak: Option<f32>,
}

const VOLUME_UP: u8 = 1;
const VOLUME_DOWN: u8 = 2;
static PRESSED_VOLUME_KEYS: AtomicU8 = AtomicU8::new(0);

const SOUND_FLAGS: SND_FLAGS = SND_FLAGS(SND_ASYNC.0 | SND_NODEFAULT.0 | SND_SYSTEM.0);
const TIMER_WAV: &[u8] = include_bytes!("../../assets/sounds/pomodoro.wav");

pub struct TimerAlarm {
    player: MediaPlayer,
    ended: async_channel::Receiver<()>,
}

impl TimerAlarm {
    pub async fn start(custom_file: Option<&Path>) -> ::windows::core::Result<Self> {
        let source = match custom_file {
            Some(path) => Self::file_source(path).await,
            None => None,
        };
        let source = match source {
            Some(source) => source,
            None => {
                let stream = InMemoryRandomAccessStream::new()?;
                let writer = DataWriter::CreateDataWriter(&stream.GetOutputStreamAt(0)?)?;
                writer.WriteBytes(TIMER_WAV)?;
                writer.StoreAsync()?.await?;
                writer.DetachStream()?;
                stream.Seek(0)?;
                MediaSource::CreateFromStream(&stream, &HSTRING::from("audio/wav"))?
            }
        };
        let (sender, ended) = async_channel::bounded(1);
        let alarm = Self {
            player: MediaPlayer::new()?,
            ended,
        };
        let player = &alarm.player;
        player.CommandManager()?.SetIsEnabled(false)?;
        player.SystemMediaTransportControls()?.SetIsEnabled(false)?;
        player.SetAudioCategory(MediaPlayerAudioCategory::Alerts)?;
        player.MediaEnded(&TypedEventHandler::new(move |_, _| {
            let _ = sender.try_send(());
            Ok(())
        }))?;
        player.SetSource(&source)?;
        player.Play()?;
        Ok(alarm)
    }

    pub async fn wait_for_end(&self) -> bool {
        self.ended.recv().await.is_ok()
    }

    pub fn replay(&self) -> ::windows::core::Result<()> {
        self.player
            .PlaybackSession()?
            .SetPosition(TimeSpan { Duration: 0 })?;
        self.player.Play()
    }

    async fn file_source(path: &Path) -> Option<MediaSource> {
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))
            .ok()?
            .await
            .ok()?;
        MediaSource::CreateFromStorageFile(&file).ok()
    }
}

impl Drop for TimerAlarm {
    fn drop(&mut self) {
        let _ = self.player.Close();
    }
}

pub fn play_alert_sound(sound: AlertSound, settings: &NotificationSounds) {
    let setting = settings.get(sound);
    if !setting.enabled {
        return;
    }
    let mut flags = SOUND_FLAGS;
    if sound == AlertSound::Notification {
        flags |= SND_NOSTOP;
    }
    if !setting
        .custom_file
        .as_deref()
        .is_some_and(|path| play_sound_file(path, flags))
    {
        play_builtin_sound(sound, flags);
    }
}

pub fn preview_alert_sound(sound: AlertSound, settings: &NotificationSounds) -> bool {
    match settings.get(sound).custom_file.as_deref() {
        Some(path) => play_sound_file(path, SOUND_FLAGS),
        None => play_builtin_sound(sound, SOUND_FLAGS),
    }
}

fn play_sound_file(path: &Path, flags: SND_FLAGS) -> bool {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe { PlaySoundW(PCWSTR(path.as_ptr()), None, flags | SND_FILENAME).as_bool() }
}

fn play_builtin_sound(sound: AlertSound, flags: SND_FLAGS) -> bool {
    // The embedded bytes stay valid for the duration of asynchronous playback.
    let wav: &'static [u8] = match sound {
        AlertSound::Notification => include_bytes!(concat!(env!("OUT_DIR"), "/notification.wav")),
        AlertSound::Prayer => include_bytes!("../../assets/sounds/prayer.wav"),
        AlertSound::Pomodoro | AlertSound::Timer => TIMER_WAV,
    };
    unsafe { PlaySoundW(PCWSTR(wav.as_ptr().cast()), None, flags | SND_MEMORY).as_bool() }
}

#[derive(Default)]
pub struct VolumeKeyPresses {
    pub up: bool,
    pub down: bool,
}

pub struct VolumeKeyWatch(HHOOK);

impl VolumeKeyWatch {
    pub fn start() -> ::windows::core::Result<Self> {
        let module = unsafe { GetModuleHandleW(None) }?;
        unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_volume_key), Some(module.into()), 0) }
            .map(Self)
    }

    pub fn take_presses(&self) -> VolumeKeyPresses {
        let keys = PRESSED_VOLUME_KEYS.swap(0, Ordering::Relaxed);
        VolumeKeyPresses {
            up: keys & VOLUME_UP != 0,
            down: keys & VOLUME_DOWN != 0,
        }
    }
}

impl Drop for VolumeKeyWatch {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWindowsHookEx(self.0) };
        PRESSED_VOLUME_KEYS.store(0, Ordering::Relaxed);
    }
}

unsafe extern "system" fn on_volume_key(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && matches!(message.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN) {
        let key = unsafe { &*(data.0 as *const KBDLLHOOKSTRUCT) };
        let flag = match key.vkCode {
            code if code == u32::from(VK_VOLUME_UP.0) => VOLUME_UP,
            code if code == u32::from(VK_VOLUME_DOWN.0) => VOLUME_DOWN,
            _ => 0,
        };
        if flag != 0 {
            // Windows handles the key. This only lets the HUD react at an unchanged limit.
            PRESSED_VOLUME_KEYS.fetch_or(flag, Ordering::Relaxed);
        }
    }
    unsafe { CallNextHookEx(None, code, message, data) }
}

pub enum OutputChange {
    Level(f32),
    ToggleMute,
}

pub fn change_output(change: OutputChange) -> ::windows::core::Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let result = (|| unsafe {
        let devices: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)?;
        let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_INPROC_SERVER, None)?;
        match change {
            OutputChange::Level(level) => {
                endpoint.SetMasterVolumeLevelScalar(level.clamp(0., 1.), std::ptr::null())
            }
            OutputChange::ToggleMute => {
                endpoint.SetMute(!endpoint.GetMute()?.as_bool(), std::ptr::null())
            }
        }
    })();
    unsafe { CoUninitialize() };
    result
}

/// Called off the UI thread. Use the displayed endpoint's ID so a device switch
/// during a drag cannot redirect the request to a different output.
pub fn set_output_level(device_id: &str, percent: u8) -> ::windows::core::Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let result = (|| unsafe {
        let devices: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)?;
        let id: Vec<_> = device_id.encode_utf16().chain(Some(0)).collect();
        let device = devices.GetDevice(PCWSTR(id.as_ptr()))?;
        let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_INPROC_SERVER, None)?;
        endpoint
            .SetMasterVolumeLevelScalar(f32::from(percent.min(100)) / 100., std::ptr::null())?;
        if percent > 0 {
            endpoint.SetMute(false, std::ptr::null())?;
        }
        Ok(())
    })();
    unsafe { CoUninitialize() };
    result
}

// Share the enumerator for one polling tick, but reacquire default endpoints
// every time so switching a device does not leave a stale volume or mic.
fn with_devices<T>(read: impl FnOnce(&IMMDeviceEnumerator) -> T) -> Option<T> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()? };
    let result = unsafe {
        CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)
    }
    .ok()
    .map(|devices| read(&devices));
    unsafe { CoUninitialize() };
    result
}

pub fn microphone(toggle: bool) -> Option<bool> {
    with_devices(|devices| read_microphone(devices, toggle))?
}

fn read_microphone(devices: &IMMDeviceEnumerator, toggle: bool) -> Option<bool> {
    unsafe {
        let device = devices
            .GetDefaultAudioEndpoint(::windows::Win32::Media::Audio::eCapture, eMultimedia)
            .ok()?;
        let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_INPROC_SERVER, None).ok()?;
        let muted = endpoint.GetMute().ok()?.as_bool();
        if toggle {
            endpoint.SetMute(!muted, std::ptr::null()).ok()?;
        }
        Some(muted ^ toggle)
    }
}

pub fn read_levels(output: bool, peak: bool, mic: bool) -> (Option<OutputVolume>, Option<bool>) {
    with_devices(|devices| {
        (
            output.then(|| read_endpoint(devices, peak)).flatten(),
            mic.then(|| read_microphone(devices, false)).flatten(),
        )
    })
    .unwrap_or_default()
}

fn read_endpoint(devices: &IMMDeviceEnumerator, read_peak: bool) -> Option<OutputVolume> {
    let device = unsafe { devices.GetDefaultAudioEndpoint(eRender, eMultimedia) }.ok()?;
    let id = unsafe { device.GetId() }.ok()?;
    let device_id = unsafe { id.to_string() };
    unsafe { CoTaskMemFree(Some(id.0.cast())) };
    let device_id = device_id.ok()?;

    let endpoint: IAudioEndpointVolume =
        unsafe { device.Activate(CLSCTX_INPROC_SERVER, None) }.ok()?;
    let level = unsafe { endpoint.GetMasterVolumeLevelScalar() }.ok()?;
    let muted = unsafe { endpoint.GetMute() }.ok()?.as_bool();
    // Endpoint peaks are measured before applying volume and mute.
    let peak = if read_peak && !muted && level > 0.0 {
        unsafe { device.Activate::<IAudioMeterInformation>(CLSCTX_INPROC_SERVER, None) }
            .ok()
            .and_then(|meter| unsafe { meter.GetPeakValue() }.ok())
    } else {
        None
    };
    Some(OutputVolume {
        device_id,
        volume: Volume {
            percent: (level.clamp(0.0, 1.0) * 100.0).round() as u8,
            muted,
        },
        peak,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "Reads the Windows output and microphone endpoints without modifying them"]
    fn native_endpoint_selection() {
        let (output, _) = super::read_levels(true, false, true);
        let output = output.expect("No default audio output");
        assert!(output.peak.is_none());
        assert!(output.volume.percent <= 100);
        let (output, _) = super::read_levels(false, false, true);
        assert!(output.is_none());
        let (_, mic) = super::read_levels(true, true, false);
        assert!(mic.is_none());
    }

    #[test]
    #[ignore = "Reads the current Windows output endpoint and volume"]
    fn native_output_volume() {
        let output = super::read_levels(true, false, false)
            .0
            .expect("No default audio output");
        eprintln!(
            "Output {}: {}%, muted={}",
            output.device_id, output.volume.percent, output.volume.muted
        );
    }
}
