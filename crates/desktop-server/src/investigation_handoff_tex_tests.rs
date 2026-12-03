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

/// Review finding 8: only the outer alignment is stripped; `&` and `\\` inside a nested matrix,
/// cases or array environment (or a brace group) are the equation's own structure.
#[test]
fn clean_display_math_keeps_nested_environment_separators() {
    let matrix = "\\begin{equation} M=\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix} \\label{m}\\end{equation}";
    assert_eq!(clean_display_math(matrix), "M=\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}");
    let cases = "\\begin{align} f(x) &= \\begin{cases} 1 & x>0 \\\\ 0 & x\\le 0\\end{cases} \\\\ g &= \\sum_{\\substack{i \\\\ j}} 1 \\end{align}";
    assert_eq!(
        clean_display_math(cases),
        "f(x) = \\begin{cases} 1 & x>0 \\\\ 0 & x\\le 0\\end{cases}\ng = \\sum_{\\substack{i \\\\ j}} 1"
    );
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
    assert_eq!(equation_free_symbols("\\int_0^1 x^2\\,dx + {\\rm Re}\\,\\gamma_{A}"), vec!["x", "gamma_A"]);
    assert_eq!(equation_free_symbols("\\sigma^x_j \\text{for all} \\label{q} L_{a,b}"), vec!["sigma", "x", "j", "L_ab"]);
}

/// Review finding 7: every seeded name must pass Solve setup's symbol validator, or the whole
/// `POST solve/setup` is refused (`\sigma`, `\gamma_A`, `L_{a,b}` were emitted verbatim).
#[test]
fn equation_and_table_symbols_use_solve_identifier_names() {
    let toric = equation_free_symbols("A_s = \\prod_{j\\in s}\\sigma^x_j + \\varepsilon\\,\\xi_{\\rm eff}");
    assert_eq!(toric, vec!["A_s", "j", "s", "sigma", "x", "eps", "xi_eff"]);
    let table: Vec<SymbolSpec> = ["\\xi", "L_{a,b}", "\\gamma_{A}", "z_*", "\\hat{x}", "T_{\\mathrm{eff}}"]
        .into_iter()
        .map(|n| SymbolSpec { name: n.into(), assumptions: Vec::new() })
        .collect();
    let merged = merge_symbols(vec!["sigma".into()], table, 64);
    let names: Vec<&str> = merged.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["sigma", "xi", "L_ab", "gamma_A", "T_eff"]);
    for name in names {
        assert!(validate_expr_name(name).is_ok(), "Solve setup rejects `{name}`");
    }
}

/// Review finding 10: the differential `d` is not a symbol in `d^4x`, `d x`, `d\theta` or
/// `\frac{d}{dt}`, but a real `d` survives; an unbraced top-level `\cal L` / `\rm d` hides one token,
/// not the rest of the equation.
#[test]
fn equation_free_symbols_skip_differentials_and_scope_unbraced_font_switches() {
    assert_eq!(equation_free_symbols("S=\\int d^4x\\,\\sqrt{-g}\\,R"), vec!["S", "x", "g", "R"]);
    assert_eq!(equation_free_symbols("\\frac{d}{dt} x = -\\gamma x"), vec!["t", "x", "gamma"]);
    assert_eq!(equation_free_symbols("\\int d\\theta\\, f + \\int d y\\, g"), vec!["theta", "f", "y", "g"]);
    assert_eq!(equation_free_symbols("\\frac{d^2 u}{dx^2} = k"), vec!["u", "x", "k"]);
    assert_eq!(equation_free_symbols("d = 3 + d^2"), vec!["d"]);
    assert_eq!(equation_free_symbols("\\frac{d}{2} + y"), vec!["d", "y"]);
    let z = equation_free_symbols("Z = \\cal L\\, e^{-\\beta H}");
    assert!(z.contains(&"beta".to_string()) && z.contains(&"H".to_string()), "{z:?}");
    assert!(!z.contains(&"L".to_string()), "{z:?}");
    assert_eq!(equation_free_symbols("\\rm d x + \\cal{F} = q"), vec!["x", "q"]);
}

#[test]
fn merge_symbols_puts_equation_symbols_first_and_dedupes() {
    let table = vec![
        SymbolSpec { name: "l".into(), assumptions: Vec::new() },
        SymbolSpec { name: "\\gamma_{A}".into(), assumptions: Vec::new() },
    ];
    let merged = merge_symbols(vec!["S_A".into(), "l".into(), "\\gamma_A".into()], table, 64);
    let names: Vec<&str> = merged.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["S_A", "l", "gamma_A"]);
    assert_eq!(merge_symbols(vec!["a".into(), "b".into()], Vec::new(), 1).len(), 1);
}
