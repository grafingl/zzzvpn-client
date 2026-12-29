//! Local fallback for the complete grapheme. egui caches both the bitmap and
//! advance by cluster, family and physical size in its font atlas. Only the
//! requested cluster ever reaches DirectWrite. No provider text leaves the PC.
use eframe::egui::*;
use windows::{
    Win32::{
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Imaging::*,
        },
        System::Com::*,
    },
    core::w,
};
use zzzvpn_core::country::flag_code;

pub fn install(ctx: &Context) {
    ctx.add_glyph_rasterizer(
        GlyphRasterizer::new("zzzvpn.emoji", |request| {
            if !has_emoji_presentation(request.cluster) {
                return None;
            }
            if let Some(cc) = flag_code(request.cluster) {
                return flag(cc, request.font_size_px);
            }
            native(request).ok()
        })
        .with_priority(FontPriority::Highest),
    );
    ctx.add_glyph_rasterizer(GlyphRasterizer::new("zzzvpn.system", |request| native(request).ok()));
}

fn flag(cc: &str, px: f32) -> Option<RasterizedGlyph> {
    let mut bytes = include_bytes!("../assets/flags.bin").as_slice();
    while bytes.len() >= 6 {
        let n = u32::from_le_bytes(bytes[2..6].try_into().ok()?) as usize;
        if &bytes[..2] == cc.as_bytes() {
            let source = crate::art::png(bytes.get(6..6 + n)?);
            let width = (px * 1.35).round().clamp(8., 128.) as usize;
            let height = (width as f32 * 0.68).round() as usize;
            let mut image = ColorImage::filled([width, height], Color32::TRANSPARENT);
            for y in 0..height {
                for x in 0..width {
                    let u = ((2 * x + 1) * source.width() / (width * 2)).min(source.width() - 1);
                    let v = ((2 * y + 1) * source.height() / (height * 2)).min(source.height() - 1);
                    image[(x, y)] = source[(u, v)];
                }
            }
            return Some(RasterizedGlyph {
                bitmap: GlyphBitmap { image, offset_px: vec2(0., -(px * 0.71).round()), is_color: true },
                advance_px: width as f32 + px * 0.08,
            });
        }
        bytes = bytes.get(6 + n..)?;
    }
    None
}

struct Apartment(bool);
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances exactly one successful CoInitializeEx on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

fn native(req: &GlyphRasterizerRequest<'_>) -> windows::core::Result<RasterizedGlyph> {
    let px = req.font_size_px.clamp(8., 96.);
    let side = (px * 1.6).ceil() as u32;
    let u16s: Vec<_> = req.cluster.encode_utf16().collect();
    // SAFETY: all COM objects and backing buffers stay local to this call.
    // A pre-existing STA is usable even if CoInitializeEx reports changed mode.
    unsafe {
        let _apartment = Apartment(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let image = wic.CreateBitmap(side, side, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
        let rt = d2d.CreateWicBitmapRenderTarget(
            &image,
            &D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.,
                dpiY: 96.,
                ..Default::default()
            },
        )?;
        let family = if has_emoji_presentation(req.cluster) { w!("Segoe UI Emoji") } else { w!("Segoe UI") };
        let format = dw.CreateTextFormat(
            family,
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            px,
            w!("ru-RU"),
        )?;
        format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        let brush = rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 1., g: 1., b: 1., a: 1. }, None)?;
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        rt.BeginDraw();
        rt.Clear(None);
        rt.DrawText(
            &u16s,
            &format,
            &D2D_RECT_F { left: 0., top: 0., right: side as f32, bottom: side as f32 },
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            DWRITE_MEASURING_MODE_NATURAL,
        );
        rt.EndDraw(None, None)?;
        drop(brush);
        drop(rt);
        let mut pixels = vec![0u8; (side * side * 4) as usize];
        image.CopyPixels(std::ptr::null(), side * 4, &mut pixels)?;
        let mut color = false;
        for data in pixels.as_chunks_mut::<4>().0 {
            data.swap(0, 2);
            color |= data[0] != data[1] || data[1] != data[2];
        }
        let advance = px * 1.16;
        Ok(RasterizedGlyph {
            bitmap: GlyphBitmap {
                image: ColorImage::from_rgba_premultiplied([side as usize; 2], &pixels),
                offset_px: vec2(((advance - side as f32) * 0.5).round(), -(side as f32 * 0.5 + px * 0.36).round()),
                is_color: color,
            },
            advance_px: advance,
        })
    }
}
#[test]
fn windows_draws_the_provider_clusters() {
    let family = FontFamily::Proportional;
    for cluster in ["⚡️", "🚀", "👩🏽‍💻", "🇩🇪", "🇸🇪"] {
        let r = GlyphRasterizerRequest { cluster, family: &family, font_size_px: 32., subpixel_offset_px: 0. };
        let glyph = if let Some(code) = flag_code(cluster) { flag(code, 32.).unwrap() } else { native(&r).unwrap() };
        assert!(glyph.bitmap.image.pixels().iter().filter(|c| c.a() > 32).count() > 70, "{cluster}");
        assert!(glyph.bitmap.is_color, "{cluster}");
    }
}
