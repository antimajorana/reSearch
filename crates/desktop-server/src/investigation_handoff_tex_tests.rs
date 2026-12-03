use super::*;

fn mac(name: &str, arity: u8, body: &str) -> MacroDef {
    MacroDef { name: name.into(), arity, body: body.into() }
}

/// Eq. (2) of hep-th/0603001 as the skeleton span carries it (inner eqnarray lines only).
const EQ2_SPAN: &str = "S_A&=&\\frac{c}{3}\\cdot\\log\\left(\\f{L}{\\pi a}\\sin\\left(\\f{\\pi l}{L}\\right)\\right),\n\\label{eq: EE for CFT_2}";

#[test]
fn clean_display_math_strips_label_alignment_and_trailing_comma() {
    let got = clean_display_math(EQ2_SPAN);
    assert_eq!(got, "S_A = \\frac{c}{3}\\cdot\\log\\left(\\f{L}{\\pi a}\\sin\\left(\\f{\\pi l}{L}\\right)\\right)");
    let wrapped = format!("\\begin{{eqnarray}}\n{EQ2_SPAN}\n\\end{{eqnarray}}");
    assert_eq!(clean_display_math(&wrapped), got);
    let multi = "\\begin{align}\na &= b \\nonumber \\\\\n  &= c + \\& d. \\label{x}\n\\end{align}";
    assert_eq!(clean_display_math(multi), "a = b\n= c + \\& d");
}

#[test]
fn expand_paper_macros_uses_def_macros_but_keeps_protected_builtins() {
    let macros = vec![mac("\\f", 0, "\\frac"), mac("\\frac", 2, "{#1\\over #2}"), mac("\\half", 0, "{1\\over 2}")];
    let got = expand_paper_macros("\\f{L}{\\pi a}+\\half x", &macros);
    assert_eq!(got, "\\frac{L}{\\pi a}+{1\\over 2} x");
    let args = vec![mac("\\pair", 2, "(#1,#2)")];
    assert_eq!(expand_paper_macros("\\pair{a}{\\beta}", &args), "(a,\\beta)");
    // A self-referential macro stops after the bounded passes instead of looping forever.
    let looping = vec![mac("\\x", 0, "\\x\\x")];
    assert!(expand_paper_macros("\\x", &looping).len() <= MAX_EXPANDED_BYTES);
}

#[test]
fn equation_free_symbols_lists_the_equation_variables() {
    let macros = vec![mac("\\f", 0, "\\frac")];
    let math = expand_paper_macros(&clean_display_math(EQ2_SPAN), &macros);
    assert_eq!(equation_free_symbols(&math), vec!["S_A", "c", "L", "a", "l"]);
    assert_eq!(equation_free_symbols("\\int_0^1 x^2\\,dx + {\\rm Re}\\,\\gamma_{A}"), vec!["x", "\\gamma_A"]);
    assert_eq!(equation_free_symbols("\\sigma^x_j \\text{for all} \\label{q} L_{a,b}"), vec!["\\sigma", "x", "j", "L_{a,b}"]);
}

#[test]
fn merge_symbols_puts_equation_symbols_first_and_dedupes() {
    let table = vec![
        SymbolSpec { name: "l".into(), assumptions: Vec::new() },
        SymbolSpec { name: "\\gamma_{A}".into(), assumptions: Vec::new() },
    ];
    let merged = merge_symbols(vec!["S_A".into(), "l".into(), "\\gamma_A".into()], table, 64);
    let names: Vec<&str> = merged.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["S_A", "l", "\\gamma_A"]);
    assert_eq!(merge_symbols(vec!["a".into(), "b".into()], Vec::new(), 1).len(), 1);
}
