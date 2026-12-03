//! Self-contained KaTeX stylesheet for the single-file HTML export (N6).
//!
//! The vendored `katex.min.css` loads its fonts from `fonts/*.woff2` beside the stylesheet,
//! which a standalone `.html` does not have. Here every `@font-face` rule whose font the
//! document can use gets its `src` replaced by an embedded `woff2` `data:` URI; every other
//! rule is dropped, so the browser makes no failed requests. The core fonts are always
//! embedded; the alphabet fonts only when the document uses the command that selects them.

const KATEX_CSS: &str = include_str!("../../desktop-server/vendor/katex/katex.min.css");

macro_rules! font {
    ($name:literal) => {
        ($name, include_bytes!(concat!("../../desktop-server/vendor/katex/fonts/", $name, ".woff2")).as_slice())
    };
}

/// Fonts KaTeX uses for ordinary math: upright and italic text, variables, `\mathbb`/AMS
/// symbols, and the four sizes of large operators and delimiters.
type Font = (&'static str, &'static [u8]);

const CORE_FONTS: &[Font] = &[
    font!("KaTeX_Main-Regular"),
    font!("KaTeX_Main-Bold"),
    font!("KaTeX_Main-Italic"),
    font!("KaTeX_Math-Italic"),
    font!("KaTeX_AMS-Regular"),
    font!("KaTeX_Size1-Regular"),
    font!("KaTeX_Size2-Regular"),
    font!("KaTeX_Size3-Regular"),
    font!("KaTeX_Size4-Regular"),
];

/// Fonts embedded only when one of the listed commands occurs in the document (including
/// KaTeX's short aliases such as `\cal` and `\frak`).
const OPTIONAL_FONTS: &[(&[&str], Font)] = &[
    (&[r"\mathcal", r"\cal"], font!("KaTeX_Caligraphic-Regular")),
    (&[r"\mathfrak", r"\frak"], font!("KaTeX_Fraktur-Regular")),
    (&[r"\mathscr"], font!("KaTeX_Script-Regular")),
    (&[r"\mathsf", r"\textsf", r"\sf", r"\mathsfit"], font!("KaTeX_SansSerif-Regular")),
    (&[r"\mathsfit"], font!("KaTeX_SansSerif-Italic")),
    (&[r"\mathtt", r"\texttt", r"\tt"], font!("KaTeX_Typewriter-Regular")),
    (&[r"\boldsymbol", r"\bm"], font!("KaTeX_Math-BoldItalic")),
    (&[r"\boldsymbol", r"\bm", r"\textbf"], font!("KaTeX_Main-BoldItalic")),
];

/// Whether `document` uses the control word `command` itself: an occurrence followed by a
/// letter is a longer command (`\bm` must not match `\bmod`).
fn uses_command(document: &str, command: &str) -> bool {
    document.match_indices(command).any(|(at, _)| {
        !document[at + command.len()..].starts_with(|c: char| c.is_ascii_alphabetic())
    })
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |acc, (i, b)| acc | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The KaTeX stylesheet with the fonts `document` needs embedded and all other fonts removed.
pub(crate) fn self_contained_katex_css(document: &str) -> String {
    let mut fonts: Vec<Font> = CORE_FONTS.to_vec();
    for (commands, font) in OPTIONAL_FONTS {
        if commands.iter().any(|c| uses_command(document, c)) {
            fonts.push(*font);
        }
    }
    let mut out = String::with_capacity(KATEX_CSS.len());
    let mut rest = KATEX_CSS;
    while let Some(start) = rest.find("@font-face{") {
        out.push_str(&rest[..start]);
        let Some(len) = rest[start..].find('}') else { break };
        let rule = &rest[start..=start + len];
        rest = &rest[start + len + 1..];
        let embedded = fonts.iter().find(|(name, _)| rule.contains(&format!("url(fonts/{name}.woff2)")));
        let (Some((_, bytes)), Some(src)) = (embedded, rule.find("src:")) else { continue };
        out.push_str(&rule[..src]);
        out.push_str("src:url(data:font/woff2;base64,");
        out.push_str(&base64(bytes));
        out.push_str(") format(\"woff2\")}");
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648_vectors() {
        for (raw, enc) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(raw.as_bytes()), enc);
        }
    }

    #[test]
    fn css_has_no_relative_font_urls_and_embeds_only_needed_fonts() {
        let plain = self_contained_katex_css("x^2");
        assert!(!plain.contains("url(fonts/"), "relative font URL left in CSS");
        assert_eq!(plain.matches("@font-face{").count(), CORE_FONTS.len());
        assert!(!plain.contains("@font-face{font-display:block;font-family:KaTeX_Fraktur"));
        let frak = self_contained_katex_css(r"\mathfrak{g}");
        assert_eq!(frak.matches("@font-face{").count(), CORE_FONTS.len() + 1);
        assert!(frak.contains("@font-face{font-display:block;font-family:KaTeX_Fraktur"));
    }

    #[test]
    fn commands_match_at_word_boundary_and_aliases_select_fonts() {
        assert!(!uses_command(r"a \bmod b", r"\bm"));
        assert!(uses_command(r"\bm{x} + \bm x", r"\bm"));
        let bmod = self_contained_katex_css(r"a \bmod b");
        assert_eq!(bmod.matches("@font-face{").count(), CORE_FONTS.len(), r"\bmod must not embed BoldItalic");
        let aliases = self_contained_katex_css(r"{\cal A} + {\frak g} + {\sf X} + {\tt y}");
        assert_eq!(aliases.matches("@font-face{").count(), CORE_FONTS.len() + 4);
        for family in ["KaTeX_Caligraphic;", "KaTeX_Fraktur;", "\"KaTeX_SansSerif\";", "KaTeX_Typewriter;"] {
            let rule = format!("@font-face{{font-display:block;font-family:{family}");
            assert!(aliases.contains(&rule), "{family} not embedded");
        }
        let sfit = self_contained_katex_css(r"\mathsfit{v}");
        assert_eq!(sfit.matches("@font-face{").count(), CORE_FONTS.len() + 2);
        assert!(sfit.contains("font-family:\"KaTeX_SansSerif\";font-style:italic"), r"\mathsfit needs SansSerif-Italic");
    }
}
