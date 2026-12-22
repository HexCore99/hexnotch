use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};
use windows::{
    Win32::Graphics::{DirectWrite::*, Gdi::*},
    core::{BOOL, PCWSTR, w},
};

/// GDI face names have a fixed 32 UTF-16 code-unit buffer, including the terminator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontFamily([u16; 32]);
impl Default for FontFamily {
    fn default() -> Self {
        Self::new("Segoe UI").unwrap()
    }
}
impl FontFamily {
    pub fn new(name: &str) -> Option<Self> {
        let name = name.trim();
        if name.is_empty() || name.chars().any(char::is_control) {
            return None;
        }
        let units: Vec<_> = name.encode_utf16().collect();
        if units.len() >= 32 {
            return None;
        }
        let mut family = [0; 32];
        family[..units.len()].copy_from_slice(&units);
        Some(Self(family))
    }
    pub fn name(self) -> String {
        String::from_utf16_lossy(&self.0[..self.0.iter().position(|&c| c == 0).unwrap_or(32)])
    }
    pub(super) fn wide(&self) -> PCWSTR {
        PCWSTR(self.0.as_ptr())
    }
}
impl Serialize for FontFamily {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.name())
    }
}
impl<'de> Deserialize<'de> for FontFamily {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Ok(Self::new(&name).unwrap_or_default())
    }
}

pub struct PrivateFont {
    pub path: PathBuf,
    pub family: FontFamily,
    pub preview_family: String,
    pub bytes: Vec<u8>,
}
impl Drop for PrivateFont {
    fn drop(&mut self) {
        let path = windows::core::HSTRING::from(self.path.as_os_str());
        unsafe {
            let _ = RemoveFontResourceExW(&path, FR_PRIVATE.0, None);
        }
    }
}

pub(super) fn localized(names: &IDWriteLocalizedStrings) -> windows::core::Result<String> {
    unsafe {
        let mut index = 0;
        let mut exists = BOOL::default();
        names.FindLocaleName(w!("en-us"), &mut index, &mut exists)?;
        if !exists.as_bool() {
            index = 0;
        }
        let mut text = vec![0u16; names.GetStringLength(index)? as usize + 1];
        names.GetString(index, &mut text)?;
        text.pop();
        Ok(String::from_utf16_lossy(&text))
    }
}

pub fn load(path: &Path) -> Result<PrivateFont, &'static str> {
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    if !["ttf", "otf"]
        .iter()
        .any(|ext| extension.eq_ignore_ascii_case(ext))
    {
        return Err("Choose a TTF or OTF font file.");
    }
    let file = fs::File::open(path).map_err(|_| "Couldn’t open the font file.")?;
    if !(1..=20 * 1024 * 1024).contains(
        &file
            .metadata()
            .map_err(|_| "Couldn’t read the font file.")?
            .len(),
    ) {
        return Err("Choose a font file smaller than 20 MB.");
    }
    let mut bytes = Vec::new();
    file.take(20 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Couldn’t read the font file.")?;
    if bytes.len() > 20 * 1024 * 1024 {
        return Err("Choose a font file smaller than 20 MB.");
    }
    let wide = windows::core::HSTRING::from(path.as_os_str());
    let (family, preview_family) = unsafe {
        let factory: IDWriteFactory3 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
            .map_err(|_| "Windows font support is unavailable.")?;
        let reference = factory
            .CreateFontFaceReference2(&wide, None, 0, DWRITE_FONT_SIMULATIONS_NONE)
            .map_err(|_| "Windows couldn’t read this font.")?;
        let face = reference
            .CreateFontFace()
            .map_err(|_| "This font file is invalid or unsupported.")?;
        let names = face
            .GetFamilyNames()
            .map_err(|_| "Couldn’t read the font family.")?;
        let preview_family = localized(&names).map_err(|_| "Couldn’t read the font family.")?;
        let mut legacy = None;
        let mut exists = BOOL::default();
        let _ = face.GetInformationalStrings(
            DWRITE_INFORMATIONAL_STRING_WIN32_FAMILY_NAMES,
            &mut legacy,
            &mut exists,
        );
        let name = legacy
            .and_then(|names| localized(&names).ok())
            .unwrap_or_else(|| preview_family.clone());
        let family = FontFamily::new(&name)
            .ok_or("This font’s family name is too long for the FPS overlay.")?;
        (family, preview_family)
    };
    if unsafe { AddFontResourceExW(&wide, FR_PRIVATE, None) } == 0 {
        return Err("Windows couldn’t load this font.");
    }
    Ok(PrivateFont {
        path: path.to_owned(),
        family,
        preview_family,
        bytes,
    })
}

pub fn import(path: &Path) -> Result<PrivateFont, &'static str> {
    // Validate before keeping an app-owned copy. Loading is private to this process.
    let font = load(path)?;
    let directory = crate::appearance::settings_directory()
        .ok_or("App data is unavailable.")?
        .join("fonts");
    fs::create_dir_all(&directory).map_err(|_| "Couldn’t create the font folder.")?;
    let id = unsafe { windows::Win32::System::Com::CoCreateGuid() }
        .map_err(|_| "Couldn’t prepare the font import.")?;
    let file = directory.join(format!(
        "{:032x}.{}",
        id.to_u128(),
        path.extension().unwrap().to_string_lossy()
    ));
    fs::write(&file, &font.bytes).map_err(|_| "Couldn’t save the imported font.")?;
    drop(font);
    match load(&file) {
        Ok(font) => Ok(font),
        Err(error) => {
            let _ = fs::remove_file(file);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::FontFamily;
    #[test]
    fn native_font_loader_validates_ttf_and_rejects_invalid_files() {
        let dir = tempfile::tempdir().unwrap();
        let invalid = dir.path().join("invalid.ttf");
        std::fs::write(&invalid, b"not a font").unwrap();
        assert!(super::load(&invalid).is_err());
        assert!(super::load(&dir.path().join("font.txt")).is_err());
        let source =
            std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("Fonts/consola.ttf");
        let copy = dir.path().join("custom.ttf");
        std::fs::copy(source, &copy).unwrap();
        let font = super::load(&copy).unwrap();
        assert_eq!(font.family.name(), "Consolas");
        assert!(!font.bytes.is_empty());
        drop(font);
    }

    #[test]
    fn font_names_preserve_unicode_and_fit_the_native_buffer() {
        for name in ["Segoe UI", "Consolas", "游ゴシック"] {
            let font = FontFamily::new(name).unwrap();
            assert_eq!(font.name(), name);
            assert_eq!(
                serde_json::from_str::<FontFamily>(&serde_json::to_string(&font).unwrap()).unwrap(),
                font
            );
        }
        assert!(FontFamily::new(" ").is_none());
        assert!(FontFamily::new("bad\0font").is_none());
        assert!(FontFamily::new(&"x".repeat(32)).is_none());
    }
}
