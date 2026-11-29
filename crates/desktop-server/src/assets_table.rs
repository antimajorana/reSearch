//! Extended static asset table extracted from `assets.rs` to keep `assets.rs`
//! well under the 600-line ceiling.

use crate::assets::StaticAsset;

pub(crate) fn lookup_extended_asset(clean: &str) -> Option<StaticAsset> {
    match clean {
        "/assets/investigation.css" => Some(StaticAsset {
            content_type: "text/css; charset=utf-8",
            bytes: include_bytes!("../assets/investigation.css"),
        }),
        "/assets/investigation.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation.js"),
        }),
        "/assets/investigation_map.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_map.js"),
        }),
        "/assets/investigation_graph.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_graph.js"),
        }),
        "/assets/investigation_conventions.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_conventions.js"),
        }),
        "/assets/investigation_state.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_state.js"),
        }),
        "/assets/investigation_answer.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_answer.js"),
        }),
        "/assets/investigation_scope.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_scope.js"),
        }),
        "/assets/investigation_outline.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_outline.js"),
        }),
        "/assets/investigation_results.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_results.js"),
        }),
        "/assets/investigation_node.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_node.js"),
        }),
        "/assets/investigation_v3_shell.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_v3_shell.js"),
        }),
        "/assets/investigation_shell.css" => Some(StaticAsset {
            content_type: "text/css; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_shell.css"),
        }),
        "/assets/investigation_entry.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_entry.js"),
        }),
        "/assets/investigation_skip.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_skip.js"),
        }),
        "/assets/investigation_wholemap_model.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_wholemap_model.js"),
        }),
        "/assets/investigation_wholemap.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_wholemap.js"),
        }),
        "/assets/investigation_wholemap.css" => Some(StaticAsset {
            content_type: "text/css; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_wholemap.css"),
        }),
        "/assets/investigation_badges.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_badges.js"),
        }),
        "/assets/investigation_node_model.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_node_model.js"),
        }),
        "/assets/investigation_notes_ui.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_notes_ui.js"),
        }),
        "/assets/investigation_context.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_context.js"),
        }),
        "/assets/investigation_context_cards.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_context_cards.js"),
        }),
        "/assets/investigation_orient_ui.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_orient_ui.js"),
        }),
        "/assets/investigation_share_ui.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_share_ui.js"),
        }),
        "/assets/investigation_handoff_ui.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_handoff_ui.js"),
        }),
        "/assets/investigation_legacy.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/investigation_legacy.js"),
        }),
        "/assets/model_catalog_client.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/model_catalog_client.js"),
        }),
        "/assets/model_picker_3step.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/model_picker_3step.js"),
        }),
        "/assets/model_settings.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/model_settings.js"),
        }),
        "/assets/idea_sharpen_ui.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/idea_sharpen_ui.js"),
        }),
        "/assets/solve_handoff_seed.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/solve_handoff_seed.js"),
        }),
        "/assets/solve_state_roles.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/solve_state_roles.js"),
        }),
        "/assets/solve_why_helpers.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/solve_why_helpers.js"),
        }),
        "/assets/step_cites.js" => Some(StaticAsset {
            content_type: "application/javascript; charset=utf-8",
            bytes: include_bytes!("../assets/step_cites.js"),
        }),
        _ => None,
    }
}
