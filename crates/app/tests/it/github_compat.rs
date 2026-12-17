use super::own_editor::{H, open, st};
use crate::common::*;
use egui::{Key, Modifiers};

fn doc(h: &mut H) -> String {
    let p = st(h)
        .tabs
        .active_tab()
        .map(|t| t.path.clone())
        .unwrap_or_default();
    st(h)
        .docs
        .get(&p)
        .map(|d| d.text.clone())
        .unwrap_or_default()
}

#[test]
fn ctrl_alt_g_makes_the_note_github_compatible_in_one_undo_step() {
    let fx = Fx::new();
    let text = "# T\n\nSee [[Ideas|my ideas]] and ==this==.\n\nInline $a/b$ and $\\beta$ and $foo(x)$.\n\n$$\nsum_(i=1)^n i\n$$\n";
    let mut h = open(&fx, "G.md", text, true);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::ALT, Key::G);
    settle(&mut h);
    assert_eq!(
        doc(&mut h),
        "# T\n\nSee [my ideas](Ideas.md) and <mark>this</mark>.\n\nInline $\\frac{a}{b}$ and $\\beta$ and $foo(x)$.\n\n$$\n\\sum_{i=1}^{n} i\n$$\n"
    );
    assert!(
        st(&mut h)
            .status
            .current()
            .is_some_and(|m| m.text.contains("1 formulas could not be converted")),
        "the formula left as is is named"
    );
    shot(&mut h, "r3-github-compatible");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    settle(&mut h);
    assert_eq!(doc(&mut h), text, "one undo step restores the note");
}
