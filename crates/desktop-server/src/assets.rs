//! Static asset and offline KaTeX vendor bundle serving via `include_bytes!`.
//!
//! Core shared shell assets live in [`CORE_ASSETS`] and [`crate::assets_table::EXTENDED_CORE_ASSETS`];
//! per-mode assets are declared by each [`crate::mode_driver::ModeDriver`] and resolved via
//! [`crate::mode_driver::MODE_DRIVERS`].

pub use crate::assets_table::EXTENDED_CORE_ASSETS;
use crate::mode_driver::AssetEntry;

pub struct StaticAsset {
    pub content_type: &'static str,
    pub bytes: &'static [u8],
}

pub const INDEX_HTML: &str = include_str!("../assets/index.html");

const INDEX_PARTIALS: &[(&str, &str)] = &[
    (
        "      <!-- INCLUDE:index_investigation.html -->\n",
        include_str!("../assets/index_investigation.html"),
    ),
    (
        "          <!-- INCLUDE:index_latex_body.html -->\n",
        include_str!("../assets/index_latex_body.html"),
    ),
    (
        "          <!-- INCLUDE:index_dag_top.html -->\n",
        include_str!("../assets/index_dag_top.html"),
    ),
    (
        "        <!-- INCLUDE:index_sources.html -->\n",
        include_str!("../assets/index_sources.html"),
    ),
    (
        "    <!-- INCLUDE:index_source_reader.html -->\n",
        include_str!("../assets/index_source_reader.html"),
    ),
    (
        "  <!-- INCLUDE:index_dialogs.html -->\n",
        include_str!("../assets/index_dialogs.html"),
    ),
];

/// Returns the complete desktop UI document by splicing the extracted HTML partials
/// into `assets/index.html`.
pub fn render_index_html() -> String {
    let mut html = INDEX_HTML.to_string();
    for (marker, partial) in INDEX_PARTIALS {
        // Normalize CRLF on Windows checkouts if needed while preserving LF checkouts byte-for-byte.
        let crlf_marker = marker.replace('\n', "\r\n");
        if html.contains(marker) {
            html = html.replacen(marker, partial, 1);
        } else if html.contains(&crlf_marker) {
            html = html.replacen(&crlf_marker, partial, 1);
        }
    }
    html
}

fn pdf_renderer_asset(name: &str) -> Option<StaticAsset> {
    const BUNDLE: &[u8] = include_bytes!("../vendor/pdfjs/renderer.zip");
    let mut assets = zip::ZipArchive::new(std::io::Cursor::new(BUNDLE)).ok()?;
    let file = assets.by_name(name).ok()?;
    let start = usize::try_from(file.data_start()?).ok()?;
    let size = usize::try_from(file.size()).ok()?;
    let content_type = match name.rsplit('.').next() {
        Some("mjs" | "js") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("ttf") => "font/ttf",
        _ => "application/octet-stream",
    };
    Some(StaticAsset {
        content_type,
        bytes: BUNDLE.get(start..start.checked_add(size)?)?,
    })
}

/// Core shared shell static assets served across modes.
pub const CORE_ASSETS: &[AssetEntry] = &[
    AssetEntry {
        path: "/assets/pdf_preview.js",
        content_type: "text/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/pdf_preview.js"),
    },
    AssetEntry {
        path: "/assets/pdf_preview.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/pdf_preview.css"),
    },
    AssetEntry {
        path: "/assets/re-search-icon.png",
        content_type: "image/png",
        bytes: include_bytes!("../assets/re-search-icon.png"),
    },
    AssetEntry {
        path: "/assets/tokens.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/tokens.css"),
    },
    AssetEntry {
        path: "/assets/layout.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/layout.css"),
    },
    AssetEntry {
        path: "/assets/components.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/components.css"),
    },
    AssetEntry {
        path: "/assets/workbench.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/workbench.css"),
    },
    AssetEntry {
        path: "/assets/modals.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/modals.css"),
    },
    AssetEntry {
        path: "/assets/dag.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/dag.css"),
    },
    AssetEntry {
        path: "/assets/projects.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/projects.css"),
    },
    AssetEntry {
        path: "/assets/project_library.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/project_library.css"),
    },
    AssetEntry {
        path: "/assets/project_validation.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/project_validation.css"),
    },
    AssetEntry {
        path: "/assets/experiments.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/experiments.css"),
    },
    AssetEntry {
        path: "/assets/graph_layout.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/graph_layout.js"),
    },
    AssetEntry {
        path: "/assets/graph_view.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/graph_view.js"),
    },
    AssetEntry {
        path: "/assets/ui_badge.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/ui_badge.js"),
    },
    AssetEntry {
        path: "/assets/run_bar.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/run_bar.js"),
    },
    AssetEntry {
        path: "/assets/quote_chip.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/quote_chip.js"),
    },
    AssetEntry {
        path: "/assets/approval_card.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/approval_card.js"),
    },
    AssetEntry {
        path: "/assets/dom_focus.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/dom_focus.js"),
    },
    AssetEntry {
        path: "/assets/writeup_btn.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/writeup_btn.js"),
    },
    AssetEntry {
        path: "/assets/formula_transcription.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/formula_transcription.js"),
    },
    AssetEntry {
        path: "/assets/paper_cites.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/paper_cites.js"),
    },
    AssetEntry {
        path: "/assets/mode_stages.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/mode_stages.js"),
    },
    AssetEntry {
        path: "/assets/api.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/api.js"),
    },
    AssetEntry {
        path: "/assets/math.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/math.js"),
    },
    AssetEntry {
        path: "/assets/code_highlight.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/code_highlight.js"),
    },
    AssetEntry {
        path: "/assets/math_scan.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/math_scan.js"),
    },
    AssetEntry {
        path: "/assets/math_katex.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/math_katex.js"),
    },
    AssetEntry {
        path: "/assets/math_equations.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/math_equations.js"),
    },
    AssetEntry {
        path: "/assets/markdown.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/markdown.js"),
    },
    AssetEntry {
        path: "/assets/tex_preview.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/tex_preview.js"),
    },
    AssetEntry {
        path: "/assets/rich_render.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/rich_render.js"),
    },
    AssetEntry {
        path: "/assets/trace_cards.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/trace_cards.js"),
    },
    AssetEntry {
        path: "/assets/workbench.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/workbench.js"),
    },
    AssetEntry {
        path: "/assets/session_rail.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/session_rail.js"),
    },
    AssetEntry {
        path: "/assets/new_menu.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/new_menu.js"),
    },
    AssetEntry {
        path: "/assets/session_folders.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/session_folders.js"),
    },
    AssetEntry {
        path: "/assets/stream.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/stream.js"),
    },
    AssetEntry {
        path: "/assets/stream_turns.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/stream_turns.js"),
    },
    AssetEntry {
        path: "/assets/composer.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/composer.js"),
    },
    AssetEntry {
        path: "/assets/model_picker.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/model_picker.js"),
    },
    AssetEntry {
        path: "/assets/effort_picker.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/effort_picker.js"),
    },
    AssetEntry {
        path: "/assets/subagents.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/subagents.js"),
    },
    AssetEntry {
        path: "/assets/guide.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/guide.js"),
    },
    AssetEntry {
        path: "/assets/source_links.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/source_links.js"),
    },
    AssetEntry {
        path: "/assets/connect.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/connect.js"),
    },
    AssetEntry {
        path: "/assets/canvas_latex.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/canvas_latex.js"),
    },
    AssetEntry {
        path: "/assets/canvas_latex_draft.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/canvas_latex_draft.js"),
    },
    AssetEntry {
        path: "/assets/canvas_dag.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/canvas_dag.js"),
    },
    AssetEntry {
        path: "/assets/canvas_dag_detail.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/canvas_dag_detail.js"),
    },
    AssetEntry {
        path: "/assets/canvas_sources.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/canvas_sources.js"),
    },
    AssetEntry {
        path: "/assets/library.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/library.js"),
    },
    AssetEntry {
        path: "/assets/library_sources.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/library_sources.js"),
    },
    AssetEntry {
        path: "/assets/library_send_back.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/library_send_back.js"),
    },
    AssetEntry {
        path: "/assets/lessons.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/lessons.js"),
    },
    AssetEntry {
        path: "/assets/lesson_remember.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/lesson_remember.js"),
    },
    AssetEntry {
        path: "/assets/projects.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/projects.js"),
    },
    AssetEntry {
        path: "/assets/project_library.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/project_library.js"),
    },
    AssetEntry {
        path: "/assets/project_edits.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/project_edits.js"),
    },
    AssetEntry {
        path: "/assets/project_validation.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/project_validation.js"),
    },
    AssetEntry {
        path: "/assets/experiments.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/experiments.js"),
    },
    AssetEntry {
        path: "/assets/hitl.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/hitl.js"),
    },
    AssetEntry {
        path: "/assets/worker_activity.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/worker_activity.js"),
    },
    AssetEntry {
        path: "/assets/ocr_settings.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/ocr_settings.js"),
    },
    AssetEntry {
        path: "/assets/page_image_viewer.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/page_image_viewer.js"),
    },
    AssetEntry {
        path: "/assets/usage_tracker.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/usage_tracker.js"),
    },
    AssetEntry {
        path: "/assets/app_topbar.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/app_topbar.js"),
    },
    AssetEntry {
        path: "/assets/app_sse.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/app_sse.js"),
    },
    AssetEntry {
        path: "/assets/canvas_sources_search.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/canvas_sources_search.js"),
    },
    AssetEntry {
        path: "/assets/projects_tabs.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/projects_tabs.js"),
    },
    AssetEntry {
        path: "/assets/app.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/app.js"),
    },
];

pub fn lookup_asset(path: &str) -> Option<StaticAsset> {
    let clean = path.split('?').next().unwrap_or(path);
    if let Some(name) = clean.strip_prefix("/vendor/pdfjs/") {
        return pdf_renderer_asset(name);
    }
    if let Some(entry) = CORE_ASSETS.iter().find(|entry| entry.path == clean) {
        return Some(entry.into_static_asset());
    }
    match clean {
        "/vendor/katex/katex.min.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../vendor/katex/katex.min.js"),
        }),
        "/vendor/katex/auto-render.min.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../vendor/katex/auto-render.min.js"),
        }),
        "/vendor/katex/katex.min.css" => Some(StaticAsset {
            content_type: "text/css; charset=utf-8",
            bytes: include_bytes!("../vendor/katex/katex.min.css"),
        }),
        _ => crate::assets_table::lookup_extended_asset(clean)
            .or_else(|| crate::mode_driver::lookup_mode_asset(clean))
            .or_else(|| crate::assets_fonts::lookup_katex_font(clean)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_index_html_expands_all_partials_cleanly() {
        let html = render_index_html();
        assert!(!html.contains("<!-- INCLUDE:"), "unexpanded partial marker in rendered index.html");
        for id in [
            "investigation-panel",
            "latex-editor",
            "dag-fork-bar",
            "panel-sources",
            "source-reader-body",
            "workspace-dialog",
            "session-folder-dialog",
            "worked-example",
            "settings-tab-models",
            "settings-panel-models",
            "settings-tab-usage",
            "settings-panel-usage",
            "session-usage-line",
            "home-explore-card",
            "explore-session-stage",
        ] {
            assert!(
                html.contains(&format!("id=\"{id}\"")),
                "missing #{id} in rendered index.html"
            );
        }
    }
}
