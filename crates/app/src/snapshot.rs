//! Optional single-frame export of an explicitly requested local preview.
//! No desktop access: only the current egui viewport is captured.
use eframe::egui::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

#[derive(Default)]
pub(crate) struct Snapshot {
    requested: bool,
    completed: Arc<AtomicBool>,
}
impl Snapshot {
    pub(crate) fn update(&mut self, ctx: &Context, age: f32) {
        if !self.requested && age > 1.0 {
            self.requested = true;
            let done = self.completed.clone();
            ctx.request_screenshot(move |frame| {
                // Never overwrite an existing file or follow a pre-existing link.
                if let Ok(file) = std::fs::File::create_new("preview.png") {
                    let mut encoder =
                        png::Encoder::new(std::io::BufWriter::new(file), frame.width() as u32, frame.height() as u32);
                    encoder.set_depth(png::BitDepth::Eight);
                    encoder.set_color(png::ColorType::Rgba);
                    encoder.set_compression(png::Compression::Fastest);
                    if let Ok(mut writer) = encoder.write_header() {
                        let bytes: Vec<_> = frame.pixels().iter().flat_map(|p| p.to_array()).collect();
                        let _ = writer.write_image_data(&bytes);
                        let _ = writer.finish();
                    }
                }
                done.store(true, Ordering::Release);
            });
        }
        if self.completed.load(Ordering::Acquire) || age > 15. {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else {
            ctx.request_repaint_after(Duration::from_millis(32));
        }
    }
}
