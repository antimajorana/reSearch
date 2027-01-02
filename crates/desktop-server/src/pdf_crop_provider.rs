//! Default PDF page renderer and `PageCropProvider` wiring pure-Rust raster XObject
//! extraction with optional `pdftoppm` fallback when installed on `PATH`.

use crate::routes_pdf_vision::PageCropProvider;
use research_tools::pdf_render::{
    CropRect, ExternalCommandRenderer, FallbackPageRenderer, PdfPageRenderer,
    RasterXObjectRenderer, RenderLimits, DEFAULT_RENDER_DPI,
};
use std::path::PathBuf;

fn find_pdftoppm_on_path() -> Option<PathBuf> {
    let path_os = std::env::var_os("PATH")?;
    #[cfg(windows)]
    let exts: &[&str] = &[".exe", ".cmd", ""];
    #[cfg(not(windows))]
    let exts: &[&str] = &[""];
    std::env::split_paths(&path_os)
        .filter(|d| !d.as_os_str().is_empty())
        .flat_map(|d| exts.iter().map(move |ext| d.join(format!("pdftoppm{ext}"))))
        .find(|p| p.is_file())
}

/// Pure-Rust raster XObject renderer falling back to `pdftoppm` if present on `PATH`.
pub fn default_pdf_page_renderer() -> FallbackPageRenderer {
    let fallback = find_pdftoppm_on_path()
        .map(|exe| Box::new(ExternalCommandRenderer::pdftoppm(exe, RenderLimits::default())) as Box<dyn PdfPageRenderer>);
    FallbackPageRenderer::new(Box::new(RasterXObjectRenderer::default()), fallback)
}

/// Default [`PageCropProvider`] used by `POST /api/sessions/{id}/sources/{source}/transcribe-equations`.
pub struct DefaultPdfCropProvider;

impl PageCropProvider for DefaultPdfCropProvider {
    fn render_crop(
        &self,
        raw_pdf_bytes: &[u8],
        page: usize,
        crop: Option<[u32; 4]>,
    ) -> Result<(String, Vec<u8>), String> {
        let renderer = default_pdf_page_renderer();
        let full = renderer.render_page(raw_pdf_bytes, page, DEFAULT_RENDER_DPI)?;
        let Some([x, y, w, h]) = crop else {
            return Ok(("image/png".to_string(), full.png_bytes));
        };
        if full.width == 0 || full.height == 0 {
            return Err("rendered PDF page has zero dimensions".into());
        }
        let rect = CropRect::new(
            f64::from(x) / f64::from(full.width),
            f64::from(y) / f64::from(full.height),
            f64::from(w) / f64::from(full.width),
            f64::from(h) / f64::from(full.height),
        )?;
        let cropped = renderer.render_crop(raw_pdf_bytes, page, DEFAULT_RENDER_DPI, rect)?;
        Ok(("image/png".to_string(), cropped.png_bytes))
    }
}
