use super::*;
use agent::ProviderKind;

fn item(id: &str, label: &str, created_s: Option<i64>, is_default: bool) -> (String, String, Option<i64>, bool) {
    (id.to_string(), label.to_string(), created_s, is_default)
}

fn find<'a>(catalog: &'a [Value], base_id: &str) -> &'a Value {
    catalog
        .iter()
        .find(|v| v["base_id"] == base_id)
        .unwrap_or_else(|| panic!("missing base_id `{base_id}` in {catalog:#?}"))
}

fn effort_ids(v: &Value) -> Vec<String> {
    v["efforts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn short_labels_and_bundled_fallbacks_cover_all_providers() {
    assert_eq!(short_provider_label("chatgpt"), "ChatGPT");
    assert_eq!(short_provider_label("claude-cli"), "Claude Code");
    assert_eq!(short_provider_label("antigravity"), "Antigravity");
    assert_eq!(short_provider_label("anthropic"), "Anthropic");
    assert_eq!(short_provider_label("openai"), "OpenAI");
    assert_eq!(short_provider_label("gemini"), "Gemini");
    assert_eq!(short_provider_label("ollama"), "Ollama");
    assert_eq!(short_provider_label("custom"), "custom");

    let cg: Vec<&str> = bundled_fallback_models(ProviderKind::ChatGpt).into_iter().map(|(id, _)| id).collect();
    assert_eq!(cg, ["gpt-6.2-astra", "gpt-6.2-sol", "gpt-6.1-terra"]);
    let ant: Vec<&str> = bundled_fallback_models(ProviderKind::Anthropic).into_iter().map(|(id, _)| id).collect();
    assert_eq!(ant, ["claude-fable-5-2", "claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-4-5"]);
    let oa: Vec<&str> = bundled_fallback_models(ProviderKind::OpenAi).into_iter().map(|(id, _)| id).collect();
    assert_eq!(oa, ["gpt-5.4", "gpt-4.1", "gpt-4.1-mini", "o4-mini"]);
    let gem: Vec<&str> = bundled_fallback_models(ProviderKind::Gemini).into_iter().map(|(id, _)| id).collect();
    assert_eq!(gem, ["gemini-2.5-pro", "gemini-2.5-flash"]);
}

// Note: `antigravity::model_group` filters out orchestrator presets before calling `build_provider_catalog`;
// this test verifies the generic catalog builder collapses effort variants and preserves unsuffixed IDs.
#[test]
fn antigravity_collapses_effort_variants_and_preserves_unsuffixed_ids() {
    let input = vec![
        item("gemini-4-neon-high", "Gemini 4 Neon (High)", None, false),
        item("gemini-4-neon-xhigh", "Gemini 4 Neon (XHigh)", None, false),
        item("gemini-4-neon-medium", "Gemini 4 Neon (Medium)", None, false),
        item("gemini-4-neon-low", "Gemini 4 Neon (Low)", None, false),
        item("gemini-3.8-flash-high", "Gemini 3.8 Flash (High) (built-in list)", None, false),
        item("gemini-3.8-flash-medium", "Gemini 3.8 Flash (Medium) (built-in list)", None, true),
        item("gemini-3.8-flash-low", "Gemini 3.8 Flash (Low) (built-in list)", None, false),
        item("gemini-pro-orchestrator", "Orchestrator (Carbon)", None, false),
        item("claude-opus-5-5-low", "Claude Opus 5.5 (Low)", None, false),
        item("claude-opus-5-5-medium", "Claude Opus 5.5 (Medium)", None, false),
        item("claude-opus-5-5-high", "Claude Opus 5.5 (High)", None, false),
        item("gpt-oss-120b-medium", "GPT-OSS 120B (Medium)", None, false),
    ];

    let cat = build_provider_catalog("antigravity", &input);
    assert_eq!(cat.len(), 5);

    let neon = find(&cat, "gemini-4-neon");
    assert_eq!(neon["id"], "gemini-4-neon-medium");
    assert_eq!(neon["label"], "Gemini 4 Neon");
    assert_eq!(neon["family"], "gemini-neon");
    assert_eq!(neon["version"], "4");
    assert_eq!(neon["default_effort"], "medium");
    assert_eq!(neon["is_latest"], true);
    assert_eq!(effort_ids(neon), ["low", "medium", "high", "xhigh"]);
    assert_eq!(neon["efforts"][3]["label"], "Extra High");
    assert_eq!(neon["effort_models"]["xhigh"], "gemini-4-neon-xhigh");

    let flash = find(&cat, "gemini-3.8-flash");
    assert_eq!(flash["id"], "gemini-3.8-flash-medium");
    assert_eq!(flash["label"], "Gemini 3.8 Flash");
    assert_eq!(flash["default"], true);
    assert_eq!(effort_ids(flash), ["low", "medium", "high"]);

    let orch = find(&cat, "gemini-pro-orchestrator");
    assert_eq!(orch["label"], "Orchestrator (Carbon)");
    assert_eq!(orch["default_effort"], "");
    assert!(orch["effort_models"].is_null());
    assert_eq!(effort_ids(orch), [""]);

    let opus = find(&cat, "claude-opus-5-5");
    assert_eq!(opus["label"], "Claude Opus 5.5");
    assert_eq!(opus["family"], "claude-opus");
    assert_eq!(opus["version"], "5.5");

    let oss = find(&cat, "gpt-oss-120b");
    assert_eq!(oss["family"], "gpt-oss-120b");
    assert!(oss["version"].is_null(), "120b param size must not be parsed as version");
    assert_eq!(effort_ids(oss), ["medium"]);
}

#[test]
fn claude_families_group_across_naming_schemes_and_rank_latest() {
    let input = vec![
        item("claude-opus-5-5", "Claude Opus 5.5", Some(500), false),
        item("claude-3-opus-20240229", "Claude 3 Opus", Some(100), false),
        item("claude-sonnet-5-5", "Claude Sonnet 5.5", Some(500), true),
        item("claude-3-7-sonnet-20250219", "Claude 3.7 Sonnet", Some(300), false),
        item("claude-sonnet-4-5-20250929", "Claude Sonnet 4.5", Some(400), false),
        item("claude-fable-5-2", "Claude Fable 5.2", Some(500), false),
        item("claude-haiku-4-5", "Claude Haiku 4.5", Some(400), false),
        item("claude-3-haiku-20240307", "Claude 3 Haiku", Some(100), false),
    ];

    let cat = build_provider_catalog("anthropic", &input);
    assert_eq!(find(&cat, "claude-opus-5-5")["family"], "claude-opus");
    assert_eq!(find(&cat, "claude-opus-5-5")["is_latest"], true);
    assert_eq!(find(&cat, "claude-opus-5-5")["label"], "Opus 5.5");
    assert_eq!(find(&cat, "claude-3-opus-20240229")["family"], "claude-opus");
    assert_eq!(find(&cat, "claude-3-opus-20240229")["is_latest"], false);

    assert_eq!(find(&cat, "claude-sonnet-5-5")["is_latest"], true);
    assert_eq!(find(&cat, "claude-sonnet-4-5-20250929")["is_latest"], false);
    assert_eq!(find(&cat, "claude-3-7-sonnet-20250219")["family"], "claude-sonnet");
    assert_eq!(find(&cat, "claude-3-7-sonnet-20250219")["is_latest"], false);

    assert_eq!(find(&cat, "claude-fable-5-2")["label"], "Fable 5.2");
    assert_eq!(find(&cat, "claude-fable-5-2")["is_latest"], true);
    assert_eq!(effort_ids(find(&cat, "claude-fable-5-2")), ["", "low", "medium", "high", "max"]);

    assert_eq!(find(&cat, "claude-haiku-4-5")["is_latest"], true);
    assert_eq!(find(&cat, "claude-3-haiku-20240307")["is_latest"], false);
    assert_eq!(effort_ids(find(&cat, "claude-3-haiku-20240307")), [""]);
}

#[test]
fn chatgpt_openai_gemini_claude_cli_and_ollama_rules_are_wire_honest() {
    let cg = build_provider_catalog(
        "chatgpt",
        &[
            item("gpt-6.2-astra", "Astra 6.2", Some(200), true),
            item("gpt-6.1-astra", "Astra 6.1", Some(100), false),
            item("gpt-6.2-sol", "Sol 6.2", Some(200), false),
            item("gpt-6.1-terra", "Terra 6.1", Some(150), false),
            item("gpt-4o", "GPT-4o", Some(50), false),
        ],
    );
    assert_eq!(find(&cg, "gpt-6.2-astra")["family"], "astra");
    assert_eq!(find(&cg, "gpt-6.2-astra")["is_latest"], true);
    assert_eq!(find(&cg, "gpt-6.1-astra")["family"], "astra");
    assert_eq!(find(&cg, "gpt-6.1-astra")["is_latest"], false);
    assert_eq!(effort_ids(find(&cg, "gpt-6.2-astra")), ["", "low", "medium", "high", "xhigh"]);
    assert_eq!(effort_ids(find(&cg, "gpt-4o")), [""]);

    let oa = build_provider_catalog(
        "openai",
        &[
            item("gpt-5.4", "GPT-5.4", Some(300), false),
            item("gpt-4.1", "GPT-4.1", Some(200), false),
            item("gpt-4.1-mini", "GPT-4.1 Mini", Some(200), true),
            item("o4-mini", "o4-mini", Some(250), false),
            item("o3-mini", "o3-mini", Some(150), false),
        ],
    );
    assert_eq!(find(&oa, "gpt-5.4")["is_latest"], true);
    assert_eq!(find(&oa, "gpt-4.1")["is_latest"], false);
    assert_eq!(find(&oa, "gpt-4.1-mini")["is_latest"], true);
    assert_eq!(effort_ids(find(&oa, "gpt-5.4")), ["", "low", "medium", "high"]);
    assert_eq!(effort_ids(find(&oa, "gpt-4.1")), [""]);
    assert_eq!(find(&oa, "o4-mini")["family"], "o-mini");
    assert_eq!(find(&oa, "o4-mini")["is_latest"], true);
    assert_eq!(find(&oa, "o3-mini")["is_latest"], false);
    assert_eq!(effort_ids(find(&oa, "o4-mini")), ["", "low", "medium", "high"]);

    let gem = build_provider_catalog(
        "gemini",
        &[
            item("gemini-2.5-pro", "Gemini 2.5 Pro", None, true),
            item("gemini-1.5-pro", "Gemini 1.5 Pro", None, false),
            item("gemini-a", "<b>Gemini A</b>", None, false),
        ],
    );
    assert_eq!(find(&gem, "gemini-2.5-pro")["is_latest"], true);
    assert_eq!(find(&gem, "gemini-1.5-pro")["is_latest"], false);
    assert_eq!(find(&gem, "gemini-a")["label"], "<b>Gemini A</b>");
    assert_eq!(effort_ids(find(&gem, "gemini-a")), ["", "low", "medium", "high"]);

    let cli = build_provider_catalog(
        "claude-cli",
        &[
            item("opus", "Claude Opus (latest)", None, false),
            item("haiku", "Claude Haiku (latest)", None, false),
        ],
    );
    assert_eq!(find(&cli, "opus")["label"], "Opus");
    assert_eq!(effort_ids(find(&cli, "opus")), ["", "low", "medium", "high", "xhigh", "max"]);
    assert_eq!(effort_ids(find(&cli, "haiku")), ["", "low", "medium", "high"]);

    let oll = build_provider_catalog(
        "ollama",
        &[
            item("qwen2.5:7b", "qwen2.5:7b", Some(10), false),
            item("qwen2.5:32b", "qwen2.5:32b", Some(20), true),
        ],
    );
    assert_eq!(find(&oll, "qwen2.5:7b")["family"], "qwen-7b");
    assert_eq!(find(&oll, "qwen2.5:32b")["family"], "qwen-32b");
    assert_eq!(find(&oll, "qwen2.5:7b")["is_latest"], true);
    assert_eq!(find(&oll, "qwen2.5:32b")["is_latest"], true);
    assert_eq!(effort_ids(find(&oll, "qwen2.5:32b")), [""]);
}

#[test]
fn canonical_aliases_beat_dated_snapshots_and_preview_tags_group_cleanly() {
    let oa = build_provider_catalog(
        "openai",
        &[
            item("gpt-4.1-2025-04-14", "GPT-4.1 (2025-04-14)", Some(200), false),
            item("gpt-4.1", "GPT-4.1", Some(190), false),
        ],
    );
    assert_eq!(find(&oa, "gpt-4.1")["family"], "gpt");
    assert_eq!(find(&oa, "gpt-4.1-2025-04-14")["family"], "gpt");
    assert_eq!(find(&oa, "gpt-4.1")["is_latest"], true);
    assert_eq!(find(&oa, "gpt-4.1-2025-04-14")["is_latest"], false);

    let cg = build_provider_catalog(
        "chatgpt",
        &[
            item("gpt-4o-2024-11-20", "GPT-4o (2024-11-20)", Some(150), false),
            item("gpt-4o", "GPT-4o", Some(100), false),
            item("gpt-4-turbo", "GPT-4 Turbo", Some(80), false),
        ],
    );
    assert_eq!(find(&cg, "gpt-4o")["family"], "gpt-4o");
    assert_eq!(find(&cg, "gpt-4o-2024-11-20")["family"], "gpt-4o");
    assert_eq!(find(&cg, "gpt-4o")["is_latest"], true);
    assert_eq!(find(&cg, "gpt-4o-2024-11-20")["is_latest"], false);
    assert_eq!(effort_ids(find(&cg, "gpt-4-turbo")), [""]);

    let ant = build_provider_catalog(
        "anthropic",
        &[
            item("claude-3-5-sonnet-20241022", "Claude 3.5 Sonnet", Some(200), false),
            item("claude-3-5-sonnet-latest", "Claude 3.5 Sonnet (latest)", Some(190), false),
        ],
    );
    assert_eq!(find(&ant, "claude-3-5-sonnet-latest")["family"], "claude-sonnet");
    assert_eq!(find(&ant, "claude-3-5-sonnet-latest")["is_latest"], true);
    assert_eq!(find(&ant, "claude-3-5-sonnet-20241022")["is_latest"], false);

    let gem_with_stable = build_provider_catalog(
        "gemini",
        &[
            item("gemini-2.5-pro-preview-05-06", "Gemini 2.5 Pro Preview", None, false),
            item("gemini-2.5-pro", "Gemini 2.5 Pro", None, false),
            item("gemini-1.5-pro", "Gemini 1.5 Pro", None, false),
        ],
    );
    assert_eq!(find(&gem_with_stable, "gemini-2.5-pro")["family"], "gemini-pro");
    assert_eq!(find(&gem_with_stable, "gemini-2.5-pro-preview-05-06")["family"], "gemini-pro");
    assert_eq!(find(&gem_with_stable, "gemini-2.5-pro")["is_latest"], true);
    assert_eq!(find(&gem_with_stable, "gemini-2.5-pro-preview-05-06")["is_latest"], false);
    assert_eq!(find(&gem_with_stable, "gemini-1.5-pro")["is_latest"], false);

    let gem_preview_only = build_provider_catalog(
        "gemini",
        &[
            item("gemini-2.5-pro-preview-05-06", "Gemini 2.5 Pro Preview", None, false),
            item("gemini-1.5-pro", "Gemini 1.5 Pro", None, false),
        ],
    );
    assert_eq!(find(&gem_preview_only, "gemini-2.5-pro-preview-05-06")["is_latest"], true);
    assert_eq!(find(&gem_preview_only, "gemini-1.5-pro")["is_latest"], false);
}

#[test]
fn antigravity_full_27_model_fixture_groups_families_and_short_labels() {
    let raw = include_str!("../../cli-route/fixtures/agy_models_1_5_13.txt");
    let parsed = cli_route::antigravity::parse_models(raw);
    assert_eq!(parsed.len(), 27);
    let items: Vec<_> = parsed
        .iter()
        .map(|m| item(&m.id, &m.label, None, m.id == "gemini-3.8-flash-medium"))
        .collect();
    let cat = build_provider_catalog("antigravity", &items);
    assert_eq!(find(&cat, "gemini-4-neon")["is_latest"], true);
    assert_eq!(find(&cat, "gemini-4-carbon")["is_latest"], true);
    assert_eq!(find(&cat, "gemini-4-hydrogen")["is_latest"], true);
    assert_eq!(find(&cat, "gemini-4-argon")["is_latest"], true);
    assert_eq!(find(&cat, "gemini-3.8-flash")["is_latest"], true);
    assert_eq!(find(&cat, "claude-opus-5-5")["is_latest"], true);
    assert_eq!(find(&cat, "claude-sonnet-5-5")["is_latest"], true);
    assert_eq!(find(&cat, "gemini-pro-orchestrator")["label"], "Orchestrator (Carbon)");
    assert_eq!(effort_ids(find(&cat, "gemini-4-neon")), ["low", "medium", "high", "xhigh"]);
    assert_eq!(effort_ids(find(&cat, "gemini-4-carbon")), ["low", "medium", "high"]);
    assert_eq!(effort_ids(find(&cat, "gemini-4-hydrogen")), ["low", "medium", "high", "xhigh"]);
}
