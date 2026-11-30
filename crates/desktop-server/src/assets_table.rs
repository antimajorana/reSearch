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
];

pub(crate) fn lookup_extended_asset(clean: &str) -> Option<StaticAsset> {
    EXTENDED_CORE_ASSETS
        .iter()
        .find(|entry| entry.path == clean)
        .map(|entry| entry.into_static_asset())
}
