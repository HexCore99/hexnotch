//! App-lifetime ownership of privately loaded FPS fonts and GPUI preview data.
use crate::windows::meter::fonts::{FontFamily, PrivateFont};
use gpui::{App, Global};
use std::path::{Path, PathBuf};

#[derive(Default)]
struct ImportedFonts(Vec<PrivateFont>);
impl Global for ImportedFonts {}

pub(crate) fn register(mut font: PrivateFont, cx: &mut App) -> Result<FontFamily, &'static str> {
    cx.text_system()
        .add_fonts(vec![std::mem::take(&mut font.bytes).into()])
        .map_err(|_| "Couldn’t load this font for the preview.")?;
    let family = font.family;
    let library = cx.default_global::<ImportedFonts>();
    library.0.retain(|previous| previous.family != family);
    library.0.push(font);
    Ok(family)
}
pub(crate) fn load_saved(path: &Path, cx: &mut App) -> Result<(), &'static str> {
    register(crate::windows::meter::fonts::load(path)?, cx).map(|_| ())
}
pub(crate) fn path_for(family: FontFamily, cx: &App) -> Option<PathBuf> {
    cx.try_global::<ImportedFonts>()?
        .0
        .iter()
        .rev()
        .find(|font| font.family == family)
        .map(|font| font.path.clone())
}
pub(crate) fn preview_family(family: FontFamily, cx: &App) -> String {
    cx.try_global::<ImportedFonts>()
        .and_then(|fonts| fonts.0.iter().rev().find(|font| font.family == family))
        .map(|font| font.preview_family.clone())
        .unwrap_or_else(|| family.name())
}
pub(crate) fn native_family(name: &str, cx: &App) -> Option<FontFamily> {
    cx.try_global::<ImportedFonts>()
        .and_then(|fonts| {
            fonts
                .0
                .iter()
                .rev()
                .find(|font| font.preview_family == name)
        })
        .map(|font| font.family)
        .or_else(|| FontFamily::new(name))
}
