use rustc_hash::FxHashMap;
use std::sync::OnceLock;
use typst_syntax::ast::{self, Arg, AstNode, Expr, MathAccess, MathTextKind};

const OPERATORS: &[&str] = &[
    "arccos", "arcsin", "arctan", "arg", "cos", "cosh", "cot", "coth", "csc", "deg", "det", "dim",
    "exp", "gcd", "hom", "inf", "ker", "lg", "lim", "liminf", "limsup", "ln", "log", "max", "min",
    "Pr", "sec", "sin", "sinh", "sup", "tan", "tanh",
];

fn symbol(name: &str) -> Option<&'static str> {
    static MAP: OnceLock<FxHashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| {
        crate::symbols()
            .iter()
            .map(|s| (s.name.as_str(), s.value.as_str()))
            .collect()
    })
    .get(name)
    .copied()
}

fn char_tex(c: char) -> String {
    match c {
        '{' | '}' | '#' | '%' | '&' | '_' | '$' => format!("\\{c}"),
        '\\' => "\\backslash ".into(),
        '−' => "-".into(),
        '∗' => "*".into(),
        c if c.is_ascii() => c.to_string(),
        c => crate::latex_for(c).map_or_else(|| c.to_string(), |t| format!("{t} ")),
    }
}

fn text_arg(s: &str) -> Option<String> {
    if s.contains(['\\', '$']) {
        return None;
    }
    Some(s.chars().fold(String::new(), |mut o, c| {
        match c {
            '%' | '#' | '&' | '_' | '{' | '}' => o.extend(['\\', c]),
            '^' | '~' => o.extend(['\\', c, '{', '}']),
            c => o.push(c),
        }
        o
    }))
}

fn text_tex(s: &str) -> String {
    s.chars().map(char_tex).collect()
}

fn access_name(a: MathAccess) -> String {
    match a {
        MathAccess::MathIdent(i) => i.as_str().to_string(),
        MathAccess::MathFieldAccess(f) => {
            format!("{}.{}", access_name(f.target()), f.field().as_str())
        }
    }
}

fn name_tex(name: &str) -> Option<String> {
    if name.chars().count() == 1 {
        return Some(text_tex(name));
    }
    if OPERATORS.contains(&name) {
        return Some(format!("\\{name} "));
    }
    match name {
        "dif" => return Some("\\mathrm{d}".into()),
        "mod" => return Some("\\bmod ".into()),
        _ => {}
    }
    Some(text_tex(symbol(name)?))
}

fn group(e: Expr) -> Option<String> {
    Some(format!("{{{}}}", expr(e)?.trim()))
}

fn positional(call: ast::MathCall) -> Option<Vec<(Expr, bool)>> {
    call.args()
        .arg_items()
        .map(|a| match a.arg {
            Arg::Pos(e) => Some((e, a.ends_in_semicolon)),
            _ => None,
        })
        .collect()
}

fn named<'a>(call: ast::MathCall<'a>, key: &str) -> Option<Expr<'a>> {
    call.args().arg_items().find_map(|a| match a.arg {
        Arg::Named(n) if n.name().as_str() == key => Some(n.expr()),
        _ => None,
    })
}

fn call(c: ast::MathCall) -> Option<String> {
    let name = access_name(c.callee());
    let delim = named(c, "delim");
    let others = c.args().arg_items().any(|a| {
        matches!(a.arg, Arg::Named(n) if n.name().as_str() != "delim")
            || matches!(a.arg, Arg::Spread(_))
    });
    if others || (delim.is_some() && !matches!(name.as_str(), "mat" | "vec")) {
        return None;
    }
    let args: Vec<(Expr, bool)> = positional(c)?;
    let one = |cmd: &str| -> Option<String> {
        match args.as_slice() {
            [(a, _)] => Some(format!("\\{cmd}{}", group(*a)?)),
            _ => None,
        }
    };
    let fence = |l: &str, r: &str| -> Option<String> {
        match args.as_slice() {
            [(a, _)] => Some(format!("\\left{l} {} \\right{r}", expr(*a)?.trim())),
            _ => None,
        }
    };
    match name.as_str() {
        "frac" | "binom" => match args.as_slice() {
            [(a, _), (b, _)] => Some(format!("\\{name}{}{}", group(*a)?, group(*b)?)),
            _ => None,
        },
        "sqrt" => one("sqrt"),
        "root" => match args.as_slice() {
            [(n, _), (x, _)] => Some(format!("\\sqrt[{}]{}", expr(*n)?.trim(), group(*x)?)),
            _ => None,
        },
        "abs" => fence("|", "|"),
        "norm" => fence("\\|", "\\|"),
        "floor" => fence("\\lfloor", "\\rfloor"),
        "ceil" => fence("\\lceil", "\\rceil"),
        "bold" => one("mathbf"),
        "italic" => one("mathit"),
        "upright" => one("mathrm"),
        "cal" => one("mathcal"),
        "bb" => one("mathbb"),
        "frak" => one("mathfrak"),
        "sans" => one("mathsf"),
        "mono" => one("mathtt"),
        "hat" => one("hat"),
        "tilde" => one("tilde"),
        "bar" | "macron" => one("bar"),
        "overline" => one("overline"),
        "underline" => one("underline"),
        "dot" => one("dot"),
        "dot.double" => one("ddot"),
        "arrow" => one("vec"),
        "overbrace" => one("overbrace"),
        "underbrace" => one("underbrace"),
        "op" => match args.as_slice() {
            [(Expr::Str(s), _)] => Some(format!("\\operatorname{{{}}}", text_arg(&s.get())?)),
            _ => None,
        },
        "vec" | "mat" | "cases" => {
            let env = match (name.as_str(), delim.map(|d| d.to_untyped().full_text())) {
                ("cases", _) => "cases",
                (_, None) => "pmatrix",
                (_, Some(d)) => match d.trim_matches('"') {
                    "(" => "pmatrix",
                    "[" => "bmatrix",
                    "{" => "Bmatrix",
                    "|" => "vmatrix",
                    "||" => "Vmatrix",
                    _ => return None,
                },
            };
            let mut body = String::new();
            for (k, (a, row_end)) in args.iter().enumerate() {
                body.push_str(expr(*a)?.trim());
                if k + 1 < args.len() {
                    body.push_str(if *row_end || name != "mat" {
                        " \\\\ "
                    } else {
                        " & "
                    });
                }
            }
            Some(format!("\\begin{{{env}}} {body} \\end{{{env}}}"))
        }
        n if OPERATORS.contains(&n) => {
            let inner: Option<Vec<String>> = args.iter().map(|(a, _)| expr(*a)).collect();
            Some(format!("\\{n} \\left( {} \\right)", inner?.join(", ")))
        }
        _ => None,
    }
}

fn delimiter(e: Expr) -> Option<String> {
    let t = expr(e)?;
    let t = t.trim();
    Some(match t {
        "(" | ")" | "[" | "]" | "|" | "." | "/" => t.to_string(),
        "\\{" | "\\}" | "\\langle" | "\\rangle" | "\\|" | "\\lfloor" | "\\rfloor" | "\\lceil"
        | "\\rceil" => t.to_string(),
        "‖" => "\\|".into(),
        _ => return None,
    })
}

fn expr(e: Expr) -> Option<String> {
    Some(match e {
        Expr::Math(m) => {
            let mut s = String::new();
            for x in m.exprs() {
                s.push_str(&expr(x)?);
            }
            s
        }
        Expr::Space(_) => " ".into(),
        Expr::Linebreak(_) => " \\\\ ".into(),
        Expr::MathAlignPoint(_) => " & ".into(),
        Expr::Escape(x) => char_tex(x.get()),
        Expr::Str(x) => format!("\\text{{{}}}", text_arg(&x.get())?),
        Expr::MathText(t) => match t.get() {
            MathTextKind::Number(n) => n.to_string(),
            MathTextKind::Grapheme(g) => text_tex(g),
        },
        Expr::MathIdent(i) => name_tex(i.as_str())?,
        Expr::MathFieldAccess(f) => text_tex(symbol(&access_name(MathAccess::MathFieldAccess(f)))?),
        Expr::MathShorthand(s) => char_tex(s.get()),
        Expr::MathPrimes(p) => "'".repeat(p.count()),
        Expr::MathFrac(f) => format!("\\frac{}{}", group(f.num())?, group(f.denom())?),
        Expr::MathRoot(r) => match r.index() {
            Some(n) => format!("\\sqrt[{n}]{}", group(r.radicand())?),
            None => format!("\\sqrt{}", group(r.radicand())?),
        },
        Expr::MathAttach(a) => {
            let mut s = expr(a.base())?.trim_end().to_string();
            if let Some(p) = a.primes() {
                s.push_str(&"'".repeat(p.count()));
            }
            if let Some(b) = a.bottom() {
                s.push('_');
                s.push_str(&group(b)?);
            }
            if let Some(t) = a.top() {
                s.push('^');
                s.push_str(&group(t)?);
            }
            s
        }
        Expr::MathDelimited(d) => {
            let body = expr(Expr::Math(d.body()))?;
            match (delimiter(d.open()), delimiter(d.close())) {
                (Some(l), Some(r)) => format!("\\left{l} {} \\right{r}", body.trim()),
                _ => format!("{}{}{}", expr(d.open())?, body, expr(d.close())?),
            }
        }
        Expr::MathCall(c) => call(c)?,
        _ => return None,
    })
}

pub fn typst_math_to_latex(src: &str) -> Option<String> {
    let root = typst_syntax::parse_math(src);
    if root.diagnosis().errors {
        return None;
    }
    let math: ast::Math = root.cast()?;
    let s = expr(Expr::Math(math))?;
    Some(s.split_whitespace().collect::<Vec<_>>().join(" "))
}

#[cfg(test)]
mod tests {
    use super::typst_math_to_latex as t;

    #[test]
    fn common_formulas_convert() {
        let cases = [
            ("a/b", "\\frac{a}{b}"),
            ("(a+b)/2", "\\frac{a+b}{2}"),
            ("x^2 + y_1", "x^{2} + y_{1}"),
            ("x_(i+1)^n", "x_{i+1}^{n}"),
            ("alpha + beta", "\\alpha + \\beta"),
            ("sum_(i=1)^n i", "\\sum_{i=1}^{n} i"),
            ("sqrt(x) + root(3, y)", "\\sqrt{x} + \\sqrt[3]{y}"),
            ("sin x + log(y)", "\\sin x + \\log \\left( y \\right)"),
            ("a <= b != c", "a \\leq b \\neq c"),
            ("x -> oo", "x \\to \\infty"),
            (
                "mat(1, 2; 3, 4)",
                "\\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}",
            ),
            ("vec(a, b)", "\\begin{pmatrix} a \\\\ b \\end{pmatrix}"),
            ("abs(x)", "\\left| x \\right|"),
            ("bb(R)", "\\mathbb{R}"),
            ("f'(x)", "f'\\left( x \\right)"),
            ("x \"if\" y", "x \\text{if} y"),
            ("arrow.r", "\\to"),
            ("{a, b}", "\\left\\{ a, b \\right\\}"),
        ];
        let bad: Vec<_> = cases
            .iter()
            .filter(|(src, want)| t(src).as_deref() != Some(*want))
            .map(|(src, want)| format!("{src}: {:?} != {want}", t(src)))
            .collect();
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn unknown_or_broken_formulas_are_refused() {
        assert_eq!(
            t(r#"x "50% of a_b & c^2 ~ {d} #1""#).as_deref(),
            Some(r"x \text{50\% of a\_b \& c\^{}2 \~{} \{d\} \#1}")
        );
        assert_eq!(t(r#"op("a_b")"#).as_deref(), Some(r"\operatorname{a\_b}"));
        for src in [
            r#""a$b""#,
            r#""a\\b""#,
            "foo(x)",
            "nosuchsymbol",
            "x^",
            "mat(delim: \"x\", 1)",
            "#let a = 1",
        ] {
            assert_eq!(t(src), None, "{src}");
        }
    }
}
