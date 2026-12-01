//! Extended core shared static asset table extracted from `assets.rs` to keep
//! `assets.rs` well under the 600-line ceiling (`ModeDriver` tables hold per-mode assets).

use crate::assets::StaticAsset;
use crate::mode_driver::AssetEntry;

pub const EXTENDED_CORE_ASSETS: &[AssetEntry] = &[
    AssetEntry {
        path: "/assets/model_catalog_client.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/model_catalog_client.js"),
    },
    AssetEntry {
        path: "/assets/model_picker_3step.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/model_picker_3step.js"),
    },
    AssetEntry {
        path: "/assets/model_settings.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/model_settings.js"),
    },
    AssetEntry {
        path: "/assets/step_cites.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/step_cites.js"),
    },
    AssetEntry {
        path: "/assets/mode_stages_helpers.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/mode_stages_helpers.js"),
    },
    AssetEntry {
        path: "/assets/workbench_canvas.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/workbench_canvas.js"),
    },
    AssetEntry {
        path: "/assets/library_dialog.js",
        content_type: "application/javascript; charset=utf-8",
        bytes: include_bytes!("../assets/library_dialog.js"),
    },
    AssetEntry {
        path: "/assets/components_hitl.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../assets/components_hitl.css"),
    },
];

pub(crate) fn lookup_extended_asset(clean: &str) -> Option<StaticAsset> {
    EXTENDED_CORE_ASSETS
        .iter()
        .find(|entry| entry.path == clean)
        .map(|entry| entry.into_static_asset())
}
