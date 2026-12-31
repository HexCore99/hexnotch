use crate::appearance::{Background, Corners};

unsafe extern "C" {
    fn hexnotch_snip(surface: u32, ink: u32, accent: u32, rounded: i32);
}

pub fn start(background: Background, corners: Corners) {
    let (surface, ink, accent) = (background.color(), background.ink(), background.accent());
    let rounded = i32::from(corners == Corners::Rounded);
    // Native windows and their message loop belong to this worker.
    if let Err(error) = std::thread::Builder::new()
        .name("snip".into())
        .spawn(move || unsafe { hexnotch_snip(surface, ink, accent, rounded) })
    {
        crate::diagnostic_error!("Could not start screen capture: {error}");
    }
}
