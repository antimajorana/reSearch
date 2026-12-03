//! Preamble `\DeclareUnicodeCharacter` lines that make an exported `.tex` compile under
//! pdflatex with `inputenc` utf8 (N2). Recorded text keeps raw Unicode in places where no
//! macro can be inserted (`verbatim` blocks, and characters the text escaper does not map),
//! so every such character in the finished document gets a declaration. A declaration is
//! tokenized in the preamble, so it also works inside `verbatim`.

use crate::latex_render::unicode_math_macro;
use std::collections::BTreeSet;
use std::fmt::Write as _;

/// Characters that pdflatex's utf8 + T1 setup typesets without help. utf8.def (with the
/// kernel's textcomp symbols) already defines the whole Latin-1 block U+00A0-00FF, so only the
/// characters this module maps on purpose (math symbols such as ± × · ÷ ¬ ° µ and the script
/// digits ¹ ² ³) are redeclared there; the rest of that block is left to utf8.def.
fn natively_supported(ch: char) -> bool {
    let c = ch as u32;
    ((0x00A0..=0x00FF).contains(&c) && !has_mapping(ch))
        || ((0x0100..=0x017F).contains(&c) && ch != 'ħ')
        || matches!(ch, '–' | '—' | '‘' | '’' | '“' | '”' | '…' | '•')
}

/// Whether this module maps `ch` to a math macro or a script digit on purpose.
fn has_mapping(ch: char) -> bool {
    unicode_math_macro(ch).is_some() || extra_macro(ch).is_some() || script_digit(ch).is_some()
}

fn extra_macro(ch: char) -> Option<&'static str> {
    Some(match ch {
        '−' => "-",
        '÷' => r"\div",
        '¬' => r"\neg",
        '°' => r"^\circ",
        'µ' => r"\mu",
        'ħ' => r"\hbar",
        'ℓ' => r"\ell",
        '′' => "'",
        '″' => "''",
        '√' => r"\surd",
        '∗' => r"\ast",
        '⋅' => r"\cdot",
        '∘' => r"\circ",
        '∝' => r"\propto",
        '∼' => r"\sim",
        '≃' => r"\simeq",
        '≅' => r"\cong",
        '≪' => r"\ll",
        '≫' => r"\gg",
        '≲' => r"\lesssim",
        '≳' => r"\gtrsim",
        '∅' => r"\emptyset",
        '∩' => r"\cap",
        '∪' => r"\cup",
        '⊂' => r"\subset",
        '⊆' => r"\subseteq",
        '⊃' => r"\supset",
        '⊇' => r"\supseteq",
        '⊥' => r"\perp",
        '∥' => r"\parallel",
        '⋯' => r"\cdots",
        '∮' => r"\oint",
        '←' => r"\leftarrow",
        '↔' => r"\leftrightarrow",
        '↦' => r"\mapsto",
        '⟨' => r"\langle",
        '⟩' => r"\rangle",
        'ϑ' => r"\vartheta",
        'ς' => r"\varsigma",
        'ϱ' => r"\varrho",
        'Ξ' => r"\Xi",
        'Π' => r"\Pi",
        'Υ' => r"\Upsilon",
        'υ' => r"\upsilon",
        'ο' => "o",
        'ℝ' => r"\mathbb{R}",
        'ℂ' => r"\mathbb{C}",
        'ℕ' => r"\mathbb{N}",
        'ℤ' => r"\mathbb{Z}",
        'ℚ' => r"\mathbb{Q}",
        '∧' => r"\wedge",
        '∨' => r"\vee",
        '↑' => r"\uparrow",
        '↓' => r"\downarrow",
        '⟹' => r"\Longrightarrow",
        '⇐' => r"\Leftarrow",
        '∆' => r"\Delta",
        _ => return None,
    })
}

/// Superscript/subscript digits, signs (⁻ ⁺ ⁼ ⁽ ⁾ ₋ ₊ ₌ ₍ ₎) and modifier letters (ˣ ⁿ ᵢ …).
fn script_digit(ch: char) -> Option<String> {
    let c = ch as u32;
    let (sup, body) = match c {
        0x00B9 => (true, "1".to_string()),
        0x00B2 => (true, "2".to_string()),
        0x00B3 => (true, "3".to_string()),
        0x2070 => (true, "0".to_string()),
        0x2074..=0x2079 => (true, (c - 0x2070).to_string()),
        0x2080..=0x2089 => (false, (c - 0x2080).to_string()),
        0x207A..=0x207E => (true, script_sign(c - 0x207A).to_string()),
        0x208A..=0x208E => (false, script_sign(c - 0x208A).to_string()),
        _ => {
            let (sup, letter) = script_letter(ch)?;
            (sup, format!(r"\mathrm{{{letter}}}"))
        }
    };
    Some(format!("{{}}{}{{{body}}}", if sup { "^" } else { "_" }))
}

/// `+ - = ( )` in the order of U+207A..207E and U+208A..208E.
fn script_sign(offset: u32) -> &'static str {
    ["+", "-", "=", "(", ")"][offset as usize]
}

fn script_letter(ch: char) -> Option<(bool, char)> {
    const SUP: &[(char, char)] = &[
        ('ⁱ', 'i'), ('ⁿ', 'n'), ('ʰ', 'h'), ('ʲ', 'j'), ('ʳ', 'r'), ('ʷ', 'w'), ('ʸ', 'y'),
        ('ˡ', 'l'), ('ˢ', 's'), ('ˣ', 'x'), ('ᵃ', 'a'), ('ᵇ', 'b'), ('ᵈ', 'd'), ('ᵉ', 'e'),
        ('ᵍ', 'g'), ('ᵏ', 'k'), ('ᵐ', 'm'), ('ᵒ', 'o'), ('ᵖ', 'p'), ('ᵗ', 't'), ('ᵘ', 'u'),
        ('ᵛ', 'v'), ('ᶜ', 'c'), ('ᶠ', 'f'), ('ᶻ', 'z'), ('ᴬ', 'A'), ('ᴮ', 'B'), ('ᴰ', 'D'),
        ('ᴱ', 'E'), ('ᴳ', 'G'), ('ᴴ', 'H'), ('ᴵ', 'I'), ('ᴶ', 'J'), ('ᴷ', 'K'), ('ᴸ', 'L'),
        ('ᴹ', 'M'), ('ᴺ', 'N'), ('ᴼ', 'O'), ('ᴾ', 'P'), ('ᴿ', 'R'), ('ᵀ', 'T'), ('ᵁ', 'U'),
        ('ᵂ', 'W'),
    ];
    const SUB: &[(char, char)] = &[
        ('ₐ', 'a'), ('ₑ', 'e'), ('ₒ', 'o'), ('ₓ', 'x'), ('ₕ', 'h'), ('ₖ', 'k'), ('ₗ', 'l'),
        ('ₘ', 'm'), ('ₙ', 'n'), ('ₚ', 'p'), ('ₛ', 's'), ('ₜ', 't'), ('ᵢ', 'i'), ('ᵣ', 'r'),
        ('ᵤ', 'u'), ('ᵥ', 'v'), ('ⱼ', 'j'),
    ];
    let find = |table: &[(char, char)]| table.iter().find(|(s, _)| *s == ch).map(|&(_, l)| l);
    find(SUP).map(|l| (true, l)).or_else(|| find(SUB).map(|l| (false, l)))
}

fn declaration_body(ch: char) -> String {
    match ch {
        '\u{2009}' | '\u{202F}' => return r"\,".to_string(),
        '\u{200B}' | '\u{FEFF}' => return "{}".to_string(),
        '‐' | '‑' => return "-".to_string(),
        _ => {}
    }
    let math = match ch {
        '√' => Some(r"\surd".to_string()),
        _ => unicode_math_macro(ch)
            .map(str::to_string)
            .or_else(|| extra_macro(ch).map(str::to_string))
            .or_else(|| script_digit(ch)),
    };
    match math {
        Some(m) => format!(r"\ensuremath{{{m}}}"),
        None => format!(r"\texttt{{<U+{:04X}>}}", ch as u32),
    }
}

/// `\DeclareUnicodeCharacter` lines for every character in `doc` that pdflatex cannot typeset
/// natively, in code-point order (deterministic output).
pub(crate) fn unicode_declarations(doc: &str) -> String {
    let chars: BTreeSet<char> = doc.chars().filter(|c| !c.is_ascii() && !natively_supported(*c)).collect();
    let mut out = String::new();
    for ch in chars {
        let _ = writeln!(out, r"\DeclareUnicodeCharacter{{{:04X}}}{{{}}}", ch as u32, declaration_body(ch));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declares_math_and_script_characters_but_not_latin_letters() {
        let decl = unicode_declarations("sin(πx)/(πx)=∏(1 − x²/n²); Σ ℓ₂ café ⟨ψ⟩ \u{1D49C}");
        for line in [
            r"\DeclareUnicodeCharacter{03C0}{\ensuremath{\pi}}",
            r"\DeclareUnicodeCharacter{220F}{\ensuremath{\prod}}",
            r"\DeclareUnicodeCharacter{2212}{\ensuremath{-}}",
            r"\DeclareUnicodeCharacter{00B2}{\ensuremath{{}^{2}}}",
            r"\DeclareUnicodeCharacter{03A3}{\ensuremath{\Sigma}}",
            r"\DeclareUnicodeCharacter{2113}{\ensuremath{\ell}}",
            r"\DeclareUnicodeCharacter{2082}{\ensuremath{{}_{2}}}",
            r"\DeclareUnicodeCharacter{27E8}{\ensuremath{\langle}}",
            r"\DeclareUnicodeCharacter{1D49C}{\texttt{<U+1D49C>}}",
        ] {
            assert!(decl.contains(line), "missing `{line}` in:\n{decl}");
        }
        assert!(!decl.contains("{00E9}"), "é is native to T1: {decl}");
    }

    #[test]
    fn script_signs_and_modifier_letters_get_math_declarations() {
        // E5: the sweep's s-d7db02ad5ff7db3c (10⁻³) and s-066f4f2ef8c45b74 (ˣ) got placeholders.
        let decl = unicode_declarations("10⁻³ x⁺ a⁼ ⁽ ⁾ h₋ h₊ ₌ ₍ ₎ eˣ xⁿ aᵢ yₓ");
        assert!(!decl.contains("<U+"), "a script sign or letter got the placeholder:\n{decl}");
        for line in [
            r"\DeclareUnicodeCharacter{207B}{\ensuremath{{}^{-}}}",
            r"\DeclareUnicodeCharacter{207A}{\ensuremath{{}^{+}}}",
            r"\DeclareUnicodeCharacter{207C}{\ensuremath{{}^{=}}}",
            r"\DeclareUnicodeCharacter{207D}{\ensuremath{{}^{(}}}",
            r"\DeclareUnicodeCharacter{207E}{\ensuremath{{}^{)}}}",
            r"\DeclareUnicodeCharacter{208B}{\ensuremath{{}_{-}}}",
            r"\DeclareUnicodeCharacter{208A}{\ensuremath{{}_{+}}}",
            r"\DeclareUnicodeCharacter{208C}{\ensuremath{{}_{=}}}",
            r"\DeclareUnicodeCharacter{208D}{\ensuremath{{}_{(}}}",
            r"\DeclareUnicodeCharacter{208E}{\ensuremath{{}_{)}}}",
            r"\DeclareUnicodeCharacter{02E3}{\ensuremath{{}^{\mathrm{x}}}}",
            r"\DeclareUnicodeCharacter{207F}{\ensuremath{{}^{\mathrm{n}}}}",
            r"\DeclareUnicodeCharacter{1D62}{\ensuremath{{}_{\mathrm{i}}}}",
            r"\DeclareUnicodeCharacter{2093}{\ensuremath{{}_{\mathrm{x}}}}",
        ] {
            assert!(decl.contains(line), "missing `{line}` in:\n{decl}");
        }
    }

    #[test]
    fn latin1_block_is_native_except_mapped_symbols() {
        let decl = unicode_declarations("é ü ß ° ± × ½ ¢ ¥ \u{00AD} ℝ");
        assert!(!decl.contains("<U+"), "a Latin-1 character or ℝ got the placeholder:\n{decl}");
        for native in ["00E9", "00FC", "00DF", "00BD", "00A2", "00A5", "00AD"] {
            assert!(!decl.contains(&format!("{{{native}}}")), "U+{native} is native to utf8.def:\n{decl}");
        }
        for line in [
            r"\DeclareUnicodeCharacter{00B0}{\ensuremath{^\circ}}",
            r"\DeclareUnicodeCharacter{00B1}{\ensuremath{\pm}}",
            r"\DeclareUnicodeCharacter{00D7}{\ensuremath{\times}}",
            r"\DeclareUnicodeCharacter{211D}{\ensuremath{\mathbb{R}}}",
        ] {
            assert!(decl.contains(line), "missing `{line}` in:\n{decl}");
        }
    }
}
