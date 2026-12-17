//! TeX formulas: a parser for the commands QuickNote's courses use, and their layout into glyphs
//! and lines. An unknown command is an error, so the caller can show the source instead of a
//! formula that silently lost a part.

use cpui::{Color, FillRule, Font, FontKind, Frame, LineCap, Path, Rect, StrokeStyle};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Ord,
    Op,
    Bin,
    Rel,
    Open,
    Close,
    Punct,
}

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Symbol {
        text: String,
        class: Class,
        italic: bool,
    },
    /// An upright name such as `lim`, whose scripts go below and above when `limits`.
    Name {
        text: String,
        limits: bool,
    },
    Big {
        symbol: char,
        limits: bool,
    },
    Text(String),
    Space(f32),
    Row(Vec<Node>),
    Fraction {
        top: Box<Node>,
        bottom: Box<Node>,
        bar: bool,
    },
    Root {
        index: Option<Box<Node>>,
        body: Box<Node>,
    },
    Scripts {
        base: Box<Node>,
        below: Option<Box<Node>>,
        above: Option<Box<Node>>,
    },
    Fence {
        open: char,
        close: char,
        body: Box<Node>,
    },
    Accent {
        mark: Mark,
        body: Box<Node>,
    },
    Grid {
        rows: Vec<Vec<Node>>,
        left: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Arrow,
    Bar,
    Hat,
    Dot,
    Under,
}

/// A fence that draws nothing, as in `\left.`.
const NO_FENCE: char = '.';
const MAX_DEPTH: usize = 40;

// ---------------------------------------------------------------------------------- Parsing --

pub struct Formula(Node);

impl Formula {
    pub fn parse(source: &str) -> Result<Formula, String> {
        let mut parser = Parser { chars: source.chars().collect(), at: 0, depth: 0 };
        let row = parser.row(&[])?;
        match parser.peek() {
            None => Ok(Formula(row)),
            Some(c) => Err(format!("« {c} » inattendu")),
        }
    }
}

struct Parser {
    chars: Vec<char>,
    at: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn skip_spaces(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.at += 1;
        }
    }

    /// The command at the cursor, without moving: `\frac` is `frac`, `\\` is `\`.
    fn command(&self) -> Option<String> {
        if self.peek()? != '\\' {
            return None;
        }
        let rest = &self.chars[self.at + 1..];
        let letters: String = rest.iter().take_while(|c| c.is_ascii_alphabetic()).collect();
        if letters.is_empty() { rest.first().map(|c| c.to_string()) } else { Some(letters) }
    }

    fn take_command(&mut self) -> Option<String> {
        let name = self.command()?;
        self.at += 1 + name.chars().count();
        Some(name)
    }

    /// Reads up to one of the commands in `stops`, `}`, `&` or the end.
    fn row(&mut self, stops: &[&str]) -> Result<Node, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("formule trop imbriquée".into());
        }
        let mut nodes = Vec::new();
        loop {
            self.skip_spaces();
            match self.peek() {
                None | Some('}' | '&') => break,
                Some(']') if stops.contains(&"]") => break,
                Some('\\') if self.command().is_some_and(|c| stops.contains(&c.as_str())) => break,
                _ => {}
            }
            let atom = self.atom()?;
            nodes.push(self.scripts(atom)?);
        }
        self.depth -= 1;
        Ok(if nodes.len() == 1 { nodes.remove(0) } else { Node::Row(nodes) })
    }

    fn scripts(&mut self, base: Node) -> Result<Node, String> {
        let (mut below, mut above) = (None, None);
        loop {
            self.skip_spaces();
            match self.peek() {
                Some('_') if below.is_none() => {
                    self.at += 1;
                    below = Some(Box::new(self.argument()?));
                }
                Some('^') if above.is_none() => {
                    self.at += 1;
                    above = Some(Box::new(self.argument()?));
                }
                Some('\'') if above.is_none() => {
                    let mut primes = String::new();
                    while self.peek() == Some('\'') {
                        self.at += 1;
                        primes.push('′');
                    }
                    let mut nodes = vec![ord(primes)];
                    if self.peek() == Some('^') {
                        self.at += 1;
                        nodes.push(self.argument()?);
                    }
                    above = Some(Box::new(Node::Row(nodes)));
                }
                Some('_' | '^') => return Err("exposant ou indice double".into()),
                _ => break,
            }
        }
        if below.is_none() && above.is_none() {
            return Ok(base);
        }
        Ok(Node::Scripts { base: Box::new(base), below, above })
    }

    /// One group in braces, or one atom.
    fn argument(&mut self) -> Result<Node, String> {
        self.skip_spaces();
        match self.peek() {
            None | Some('}' | '&') => Err("argument manquant".into()),
            _ => self.atom(),
        }
    }

    fn group(&mut self) -> Result<Node, String> {
        self.at += 1;
        let row = self.row(&[])?;
        if self.peek() != Some('}') {
            return Err("accolade non fermée".into());
        }
        self.at += 1;
        Ok(match row {
            Node::Row(nodes) => Node::Row(nodes),
            node => Node::Row(vec![node]),
        })
    }

    /// The characters between braces, as they are.
    fn raw_group(&mut self) -> Result<String, String> {
        self.skip_spaces();
        if self.peek() != Some('{') {
            return Err("accolade attendue".into());
        }
        let start = self.at + 1;
        let length = self.chars[start..].iter().position(|&c| c == '}');
        let end = start + length.ok_or("accolade non fermée")?;
        self.at = end + 1;
        Ok(self.chars[start..end].iter().collect())
    }

    fn atom(&mut self) -> Result<Node, String> {
        let Some(c) = self.peek() else { return Err("formule incomplète".into()) };
        if c == '{' {
            return self.group();
        }
        if c == '\\' {
            let name = self.take_command().ok_or("commande vide")?;
            return self.run(&name);
        }
        self.at += 1;
        Ok(match c {
            'a'..='z' | 'A'..='Z' => Node::Symbol { text: c.into(), class: Class::Ord, italic: true },
            '0'..='9' | '.' => {
                let mut number = String::from(c);
                while let Some(next) = self.peek() {
                    let decimal = matches!(next, '.' | ',')
                        && self.chars.get(self.at + 1).is_some_and(char::is_ascii_digit);
                    if !next.is_ascii_digit() && !decimal {
                        break;
                    }
                    number.push(next);
                    self.at += 1;
                }
                ord(number)
            }
            '+' => symbol('+', Class::Bin),
            '-' => symbol('−', Class::Bin),
            '*' => symbol('∗', Class::Bin),
            '=' | '<' | '>' | ':' | '≤' | '≥' | '≠' | '≈' | '→' | '∈' => symbol(c, Class::Rel),
            '(' | '[' => symbol(c, Class::Open),
            ')' | ']' | '!' => symbol(c, Class::Close),
            ',' | ';' => symbol(c, Class::Punct),
            '~' => Node::Space(0.333),
            '#' | '$' | '%' | '^' | '_' => return Err(format!("« {c} » inattendu")),
            _ => symbol(c, Class::Ord),
        })
    }

    fn run(&mut self, name: &str) -> Result<Node, String> {
        if let Some((c, class)) = symbol_named(name) {
            let italic = matches!(c, 'α'..='ω' | 'ϵ' | 'ϑ' | 'ϕ' | 'ϱ' | 'ℓ');
            return Ok(Node::Symbol { text: c.into(), class, italic });
        }
        Ok(match name {
            "frac" | "dfrac" | "tfrac" | "binom" => {
                let top = Box::new(self.argument()?);
                let bottom = Box::new(self.argument()?);
                let fraction = Node::Fraction { top, bottom, bar: name != "binom" };
                match name {
                    "binom" => Node::Fence { open: '(', close: ')', body: Box::new(fraction) },
                    _ => fraction,
                }
            }
            "sqrt" => {
                self.skip_spaces();
                let mut index = None;
                if self.peek() == Some('[') {
                    self.at += 1;
                    index = Some(Box::new(self.row(&["]"])?));
                    if self.peek() != Some(']') {
                        return Err("crochet non fermé".into());
                    }
                    self.at += 1;
                }
                Node::Root { index, body: Box::new(self.argument()?) }
            }
            "left" => {
                let open = self.fence()?;
                let body = Box::new(self.row(&["right"])?);
                if self.take_command().as_deref() != Some("right") {
                    return Err("\\right manquant".into());
                }
                Node::Fence { open, close: self.fence()?, body }
            }
            "big" | "Big" | "bigl" | "bigr" | "Bigl" | "Bigr" => {
                let class = if name.ends_with('r') { Class::Close } else { Class::Open };
                symbol(self.fence()?, class)
            }
            "text" | "textrm" | "mbox" => Node::Text(self.raw_group()?),
            "mathrm" | "operatorname" | "mathbf" | "boldsymbol" | "mathit" => {
                Node::Name { text: self.raw_group()?, limits: false }
            }
            "mathbb" => {
                let letters = self.raw_group()?;
                let doubled = letters.chars().map(doubled).collect::<Option<String>>();
                ord(doubled.ok_or("\\mathbb ne prend que des lettres")?)
            }
            "vec" | "overrightarrow" => self.accent(Mark::Arrow)?,
            "bar" | "overline" => self.accent(Mark::Bar)?,
            "hat" | "widehat" => self.accent(Mark::Hat)?,
            "dot" => self.accent(Mark::Dot)?,
            "underline" => self.accent(Mark::Under)?,
            "sum" => Node::Big { symbol: '∑', limits: true },
            "prod" => Node::Big { symbol: '∏', limits: true },
            "int" => Node::Big { symbol: '∫', limits: false },
            "iint" => Node::Big { symbol: '∬', limits: false },
            "oint" => Node::Big { symbol: '∮', limits: false },
            "lim" | "max" | "min" | "sup" | "inf" => Node::Name { text: name.into(), limits: true },
            "sin" | "cos" | "tan" | "cot" | "sinh" | "cosh" | "tanh" | "arcsin" | "arccos" | "arctan"
            | "ln" | "log" | "exp" | "det" | "dim" | "ker" | "arg" | "gcd" | "deg" => {
                Node::Name { text: name.into(), limits: false }
            }
            "," => Node::Space(0.167),
            ":" | ">" => Node::Space(0.222),
            ";" => Node::Space(0.278),
            "!" => Node::Space(-0.167),
            " " => Node::Space(0.333),
            "quad" => Node::Space(1.0),
            "qquad" => Node::Space(2.0),
            "displaystyle" | "textstyle" | "limits" | "nolimits" => Node::Space(0.0),
            "begin" => self.environment()?,
            _ => return Err(format!("\\{name} inconnu")),
        })
    }

    fn accent(&mut self, mark: Mark) -> Result<Node, String> {
        Ok(Node::Accent { mark, body: Box::new(self.argument()?) })
    }

    fn fence(&mut self) -> Result<char, String> {
        self.skip_spaces();
        let Some(c) = self.peek() else { return Err("délimiteur manquant".into()) };
        if c != '\\' {
            self.at += 1;
            return match c {
                '(' | ')' | '[' | ']' | '|' | NO_FENCE => Ok(c),
                '/' => Ok('/'),
                _ => Err(format!("délimiteur « {c} » inconnu")),
            };
        }
        match self.take_command().as_deref() {
            Some("{" | "lbrace") => Ok('{'),
            Some("}" | "rbrace") => Ok('}'),
            Some("langle") => Ok('⟨'),
            Some("rangle") => Ok('⟩'),
            Some("|" | "Vert") => Ok('‖'),
            Some("vert" | "lvert" | "rvert") => Ok('|'),
            Some("lfloor") => Ok('⌊'),
            Some("rfloor") => Ok('⌋'),
            other => Err(format!("délimiteur « {} » inconnu", other.unwrap_or(""))),
        }
    }

    fn environment(&mut self) -> Result<Node, String> {
        let name = self.raw_group()?;
        let mut rows = vec![Vec::new()];
        loop {
            let cell = self.row(&["\\", "end"])?;
            rows.last_mut().expect("one row").push(cell);
            match self.peek() {
                Some('&') => self.at += 1,
                Some('\\') => match self.take_command().as_deref() {
                    Some("\\") => rows.push(Vec::new()),
                    _ => break,
                },
                _ => return Err("\\end manquant".into()),
            }
        }
        if self.raw_group()? != name {
            return Err("\\begin et \\end différents".into());
        }
        // A trailing `\\` starts a row that holds nothing.
        rows.retain(|row| row.iter().any(|cell| *cell != Node::Row(Vec::new())));
        let left = matches!(name.as_str(), "cases" | "aligned" | "align" | "align*");
        let grid = Box::new(Node::Grid { rows, left });
        let (open, close) = match name.as_str() {
            "pmatrix" => ('(', ')'),
            "bmatrix" => ('[', ']'),
            "vmatrix" => ('|', '|'),
            "cases" => ('{', NO_FENCE),
            "matrix" | "aligned" | "align" | "align*" | "gathered" => return Ok(*grid),
            _ => return Err(format!("environnement {name} inconnu")),
        };
        Ok(Node::Fence { open, close, body: grid })
    }
}

fn ord(text: String) -> Node {
    Node::Symbol { text, class: Class::Ord, italic: false }
}

fn symbol(c: char, class: Class) -> Node {
    Node::Symbol { text: c.into(), class, italic: false }
}

fn doubled(c: char) -> Option<char> {
    Some(match c {
        'C' => 'ℂ',
        'H' => 'ℍ',
        'N' => 'ℕ',
        'P' => 'ℙ',
        'Q' => 'ℚ',
        'R' => 'ℝ',
        'Z' => 'ℤ',
        'A'..='Z' => char::from_u32(0x1d538 + (c as u32 - 'A' as u32))?,
        _ => return None,
    })
}

fn symbol_named(name: &str) -> Option<(char, Class)> {
    use Class::{Bin, Close, Open, Ord, Punct, Rel};
    Some(match name {
        "alpha" => ('α', Ord),
        "beta" => ('β', Ord),
        "gamma" => ('γ', Ord),
        "delta" => ('δ', Ord),
        "epsilon" => ('ϵ', Ord),
        "varepsilon" => ('ε', Ord),
        "zeta" => ('ζ', Ord),
        "eta" => ('η', Ord),
        "theta" => ('θ', Ord),
        "vartheta" => ('ϑ', Ord),
        "iota" => ('ι', Ord),
        "kappa" => ('κ', Ord),
        "lambda" => ('λ', Ord),
        "mu" => ('μ', Ord),
        "nu" => ('ν', Ord),
        "xi" => ('ξ', Ord),
        "pi" => ('π', Ord),
        "rho" => ('ρ', Ord),
        "sigma" => ('σ', Ord),
        "tau" => ('τ', Ord),
        "upsilon" => ('υ', Ord),
        "phi" => ('ϕ', Ord),
        "varphi" => ('φ', Ord),
        "chi" => ('χ', Ord),
        "psi" => ('ψ', Ord),
        "omega" => ('ω', Ord),
        "Gamma" => ('Γ', Ord),
        "Delta" => ('Δ', Ord),
        "Theta" => ('Θ', Ord),
        "Lambda" => ('Λ', Ord),
        "Pi" => ('Π', Ord),
        "Sigma" => ('Σ', Ord),
        "Phi" => ('Φ', Ord),
        "Psi" => ('Ψ', Ord),
        "Omega" => ('Ω', Ord),
        "infty" => ('∞', Ord),
        "partial" => ('∂', Ord),
        "nabla" => ('∇', Ord),
        "ell" => ('ℓ', Ord),
        "hbar" => ('ℏ', Ord),
        "emptyset" | "varnothing" => ('∅', Ord),
        "forall" => ('∀', Ord),
        "exists" => ('∃', Ord),
        "neg" | "lnot" => ('¬', Ord),
        "degree" => ('°', Ord),
        "prime" => ('′', Ord),
        "angle" => ('∠', Ord),
        "dots" | "ldots" => ('…', Ord),
        "cdots" => ('⋯', Ord),
        "%" => ('%', Ord),
        "$" => ('$', Ord),
        "&" => ('&', Ord),
        "#" => ('#', Ord),
        "_" => ('_', Ord),
        "pm" => ('±', Bin),
        "mp" => ('∓', Bin),
        "times" => ('×', Bin),
        "div" => ('÷', Bin),
        "cdot" => ('⋅', Bin),
        "circ" => ('∘', Bin),
        "ast" => ('∗', Bin),
        "cup" => ('∪', Bin),
        "cap" => ('∩', Bin),
        "setminus" => ('∖', Bin),
        "wedge" | "land" => ('∧', Bin),
        "vee" | "lor" => ('∨', Bin),
        "oplus" => ('⊕', Bin),
        "otimes" => ('⊗', Bin),
        "leq" | "le" | "leqslant" => ('≤', Rel),
        "geq" | "ge" | "geqslant" => ('≥', Rel),
        "neq" | "ne" => ('≠', Rel),
        "approx" => ('≈', Rel),
        "equiv" => ('≡', Rel),
        "sim" => ('∼', Rel),
        "simeq" => ('≃', Rel),
        "propto" => ('∝', Rel),
        "ll" => ('≪', Rel),
        "gg" => ('≫', Rel),
        "in" => ('∈', Rel),
        "notin" => ('∉', Rel),
        "subset" => ('⊂', Rel),
        "subseteq" => ('⊆', Rel),
        "perp" => ('⊥', Rel),
        "parallel" => ('∥', Rel),
        "mid" => ('∣', Rel),
        "to" | "rightarrow" => ('→', Rel),
        "leftarrow" => ('←', Rel),
        "longrightarrow" => ('⟶', Rel),
        "leftrightarrow" => ('↔', Rel),
        "rightleftharpoons" => ('⇌', Rel),
        "mapsto" => ('↦', Rel),
        "Rightarrow" | "implies" => ('⇒', Rel),
        "Leftarrow" => ('⇐', Rel),
        "Leftrightarrow" | "iff" => ('⇔', Rel),
        "{" | "lbrace" => ('{', Open),
        "}" | "rbrace" => ('}', Close),
        "langle" => ('⟨', Open),
        "rangle" => ('⟩', Close),
        "lfloor" => ('⌊', Open),
        "rfloor" => ('⌋', Close),
        "|" => ('‖', Ord),
        "colon" => (':', Punct),
        _ => return None,
    })
}

// ----------------------------------------------------------------------------------- Layout --

#[derive(Debug, Clone)]
enum Ink {
    Glyphs { font: Font, at: (f32, f32), text: String },
    Line { points: Vec<(f32, f32)>, width: f32 },
    Fence { shape: char, area: Rect, width: f32 },
}

/// A laid-out formula. Its origin is the left end of the baseline; y grows downward.
#[derive(Debug, Clone, Default)]
pub struct MathBox {
    pub width: f32,
    pub above: f32,
    pub below: f32,
    ink: Vec<Ink>,
    /// What it was written as, to be copied.
    pub source: String,
}

impl MathBox {
    pub fn draw(&self, frame: &mut Frame<'_>, (x, baseline): (f32, f32), color: Color, clip: Rect) {
        for ink in &self.ink {
            match ink {
                Ink::Glyphs { font, at, text } => {
                    frame.text(*font, (x + at.0, baseline + at.1), text, color, clip);
                }
                Ink::Line { points, width } => {
                    let mut path = Path::new();
                    for (i, (px, py)) in points.iter().enumerate() {
                        match i {
                            0 => path.move_to(x + px, baseline + py),
                            _ => path.line_to(x + px, baseline + py),
                        };
                    }
                    frame.stroke_path(&path, StrokeStyle::new(*width), color, clip);
                }
                Ink::Fence { shape, area, width } => {
                    let area = Rect::new(x + area.x, baseline + area.y, area.w, area.h);
                    draw_fence(frame, *shape, area, *width, color, clip);
                }
            }
        }
    }

    /// Adds `other` with its baseline origin at (`x`, `y`).
    fn place(&mut self, other: MathBox, x: f32, y: f32) {
        self.width = self.width.max(x + other.width);
        self.above = self.above.max(other.above - y);
        self.below = self.below.max(other.below + y);
        self.ink.extend(other.ink.into_iter().map(|ink| match ink {
            Ink::Glyphs { font, at, text } => Ink::Glyphs { font, at: (at.0 + x, at.1 + y), text },
            Ink::Line { points, width } => {
                let points = points.into_iter().map(|p| (p.0 + x, p.1 + y)).collect();
                Ink::Line { points, width }
            }
            Ink::Fence { shape, area, width } => {
                let area = Rect::new(area.x + x, area.y + y, area.w, area.h);
                Ink::Fence { shape, area, width }
            }
        }));
    }

    fn append(&mut self, other: MathBox, gap: f32) {
        let x = self.width + gap;
        self.place(other, x, 0.0);
    }
}

fn draw_fence(frame: &mut Frame<'_>, shape: char, r: Rect, width: f32, color: Color, clip: Rect) {
    let (left, right, top, bottom) = (r.x, r.right(), r.y, r.bottom());
    let middle = (top + bottom) / 2.0;
    let mut path = Path::new();
    match shape {
        // Two arcs of different depth, so that the stroke swells in the middle as in print.
        '(' | ')' => {
            let (tip, back) = if shape == '(' { (right, left) } else { (left, right) };
            let inner = back + (tip - back) * 0.4;
            path.move_to(tip, top)
                .cubic_to(back, top + r.h * 0.26, back, bottom - r.h * 0.26, tip, bottom)
                .cubic_to(inner, bottom - r.h * 0.26, inner, top + r.h * 0.26, tip, top)
                .close();
            frame.fill_path(&path, FillRule::NonZero, color, clip);
            let hair = StrokeStyle::new(width * 0.5).cap(LineCap::Round);
            frame.stroke_path(&path, hair, color, clip);
            return;
        }
        '[' | '⌊' => {
            if shape == '[' {
                path.move_to(right, top).line_to(left, top);
            } else {
                path.move_to(left, top);
            }
            path.line_to(left, bottom).line_to(right, bottom);
        }
        ']' | '⌋' => {
            if shape == ']' {
                path.move_to(left, top).line_to(right, top);
            } else {
                path.move_to(right, top);
            }
            path.line_to(right, bottom).line_to(left, bottom);
        }
        '{' | '}' => {
            let (arm, tip) = if shape == '{' { (right, left) } else { (left, right) };
            let spine = (arm + tip) / 2.0;
            let bend = (r.h * 0.16).min(r.w * 1.3);
            path.move_to(arm, top)
                .quad_to(spine, top, spine, top + bend)
                .line_to(spine, middle - bend)
                .quad_to(spine, middle, tip, middle)
                .quad_to(spine, middle, spine, middle + bend)
                .line_to(spine, bottom - bend)
                .quad_to(spine, bottom, arm, bottom);
        }
        '⟨' => {
            path.move_to(right, top).line_to(left, middle).line_to(right, bottom);
        }
        '⟩' => {
            path.move_to(left, top).line_to(right, middle).line_to(left, bottom);
        }
        '/' => {
            path.move_to(right, top).line_to(left, bottom);
        }
        '‖' => {
            path.move_to(left, top).line_to(left, bottom).move_to(right, top).line_to(right, bottom);
        }
        _ => {
            let x = (left + right) / 2.0;
            path.move_to(x, top).line_to(x, bottom);
        }
    }
    frame.stroke_path(&path, StrokeStyle::new(width), color, clip);
}

impl Formula {
    /// Lays the formula out at `size`. `display` gives fractions and sums their full height.
    pub fn layout(&self, frame: &mut Frame<'_>, size: f32, display: bool) -> MathBox {
        Layout { frame, base: size }.node(&self.0, 0, display)
    }
}

struct Layout<'f, 'a> {
    frame: &'f mut Frame<'a>,
    base: f32,
}

/// The height of the fraction bar and of the middle of fences above the baseline, in em.
const AXIS: f32 = 0.27;
const RULE: f32 = 0.05;

impl Layout<'_, '_> {
    /// `level` 0 is the text, 1 its scripts, 2 the scripts of those.
    fn size(&self, level: usize) -> f32 {
        self.base * [1.0, 0.7, 0.55][level.min(2)]
    }

    fn glyphs(&mut self, font: Font, text: &str) -> MathBox {
        let (mut above, mut below) = (0.0_f32, 0.0_f32);
        for c in text.chars() {
            if let Some((up, down)) = self.frame.ink(font, c) {
                above = above.max(up);
                below = below.max(down);
            }
        }
        MathBox {
            width: self.frame.measure(font, text),
            above,
            below,
            ink: vec![Ink::Glyphs { font, at: (0.0, 0.0), text: text.into() }],
            source: String::new(),
        }
    }

    fn node(&mut self, node: &Node, level: usize, display: bool) -> MathBox {
        let em = self.size(level);
        let font = Font::new(FontKind::Math, em);
        match node {
            Node::Symbol { text, italic, .. } => {
                let text = if *italic { text.chars().map(slanted).collect() } else { text.clone() };
                self.glyphs(font, &text)
            }
            Node::Name { text, .. } => self.glyphs(font, text),
            Node::Text(text) => self.glyphs(font, text),
            Node::Space(width) => MathBox { width: width * em, ..MathBox::default() },
            Node::Big { symbol, .. } => {
                // Centred on the axis, like the bar of a fraction beside it.
                let large = Font::new(FontKind::Math, em * if display { 1.5 } else { 1.1 });
                let glyph = self.glyphs(large, &symbol.to_string());
                let shift = (glyph.above - glyph.below) / 2.0 - AXIS * em;
                let mut out = MathBox::default();
                out.place(glyph, 0.0, shift);
                out
            }
            Node::Row(nodes) => self.row(nodes, level, display),
            Node::Fraction { top, bottom, bar } => {
                let inner = if display { level } else { level + 1 };
                let top = self.node(top, inner, false);
                let bottom = self.node(bottom, inner, false);
                let (axis, gap) = (AXIS * em, if display { 0.2 } else { 0.12 } * em);
                let pad = 0.12 * em;
                let width = top.width.max(bottom.width) + 2.0 * pad;
                let up = -(axis + gap + top.below);
                let down = -axis + gap + bottom.above;
                let mut out = MathBox::default();
                let (top_x, bottom_x) = ((width - top.width) / 2.0, (width - bottom.width) / 2.0);
                out.place(top, top_x, up);
                out.place(bottom, bottom_x, down);
                out.width = width;
                if *bar {
                    let points = vec![(0.0, -axis), (width, -axis)];
                    out.ink.push(Ink::Line { points, width: (RULE * em).max(1.0) });
                }
                out
            }
            Node::Root { index, body } => {
                let body = self.node(body, level, display);
                let gap = 0.14 * em;
                let top = -(body.above.max(0.5 * em) + gap);
                let bottom = body.below.max(0.04 * em);
                let mut out = MathBox::default();
                if let Some(index) = index {
                    let index = self.node(index, 2, false);
                    out.place(index, 0.0, (top + bottom) / 2.0 - 0.12 * em);
                    out.width = (out.width - 0.22 * em).max(0.0);
                }
                let (x, sign) = (out.width, 0.62 * em);
                let end = x + sign + body.width + 0.08 * em;
                let knee = bottom - (bottom - top) * 0.45;
                let points = vec![
                    (x + 0.04 * em, knee + 0.05 * em),
                    (x + 0.16 * em, knee),
                    (x + 0.34 * em, bottom),
                    (x + sign - 0.06 * em, top),
                    (end, top),
                ];
                out.ink.push(Ink::Line { points, width: (RULE * em).max(1.0) });
                out.place(body, x + sign, 0.0);
                out.width = end + 0.04 * em;
                out.above = out.above.max(-top + RULE * em);
                out.below = out.below.max(bottom);
                out
            }
            Node::Scripts { base, below, above } => {
                let limits = display
                    && matches!(**base, Node::Big { limits: true, .. } | Node::Name { limits: true, .. });
                let slant = match &**base {
                    Node::Big { symbol: '∫' | '∬' | '∮', .. } => 0.18 * em,
                    _ => 0.0,
                };
                let prime = |n: &Node| {
                    matches!(n, Node::Row(nodes) if matches!(nodes.as_slice(),
                    [Node::Symbol { text, .. }] if text.starts_with('′')))
                };
                let primes = above.as_deref().is_some_and(prime).then_some(0.22);
                let base = self.node(base, level, display);
                let below = below.as_ref().map(|n| self.node(n, level + 1, false));
                let mut above = above.as_ref().map(|n| self.node(n, level + 1, false));
                // The font already draws a prime raised, so it needs less of the rise.
                if let (Some(laid), Some(primes)) = (&mut above, primes) {
                    let mut lowered = MathBox::default();
                    lowered.place(std::mem::take(laid), 0.0, primes * em);
                    *laid = lowered;
                }
                if limits { stacked(base, below, above, em) } else { beside(base, below, above, em, slant) }
            }
            Node::Fence { open, close, body } => {
                let body = self.node(body, level, display);
                let axis = AXIS * em;
                let reach = (body.above - axis).max(body.below + axis).max(0.5 * em) + 0.06 * em;
                let mut out = MathBox::default();
                self.fence(&mut out, *open, (axis, reach), em);
                out.append(body, 0.0);
                self.fence(&mut out, *close, (axis, reach), em);
                out
            }
            Node::Accent { mark, body } => {
                let body = self.node(body, level, false);
                let (w, above, below) = (body.width, body.above, body.below);
                let stroke = (RULE * em).max(1.0);
                let y = -(above + 0.14 * em);
                let mut out = body;
                let mut line = |points: Vec<(f32, f32)>| {
                    out.ink.push(Ink::Line { points, width: stroke });
                };
                match mark {
                    Mark::Bar => line(vec![(0.02 * em, y), (w, y)]),
                    Mark::Under => line(vec![(0.0, below + 0.14 * em), (w, below + 0.14 * em)]),
                    Mark::Hat => {
                        line(vec![
                            (w * 0.2, y + 0.04 * em),
                            (w * 0.55, y - 0.1 * em),
                            (w * 0.9, y + 0.04 * em),
                        ]);
                    }
                    Mark::Dot => line(vec![(w * 0.55 - stroke, y), (w * 0.55 + stroke, y)]),
                    Mark::Arrow => {
                        let (head, end) = (0.11 * em, w + 0.04 * em);
                        line(vec![(0.02 * em, y), (end, y)]);
                        line(vec![(end - head, y - head * 0.8), (end, y), (end - head, y + head * 0.8)]);
                    }
                }
                match mark {
                    Mark::Under => out.below = below + 0.2 * em,
                    _ => out.above = above + 0.28 * em,
                }
                out
            }
            Node::Grid { rows, left } => self.grid(rows, *left, level, em),
        }
    }

    fn fence(&mut self, out: &mut MathBox, shape: char, (axis, reach): (f32, f32), em: f32) {
        if shape == NO_FENCE {
            return;
        }
        let width = match shape {
            '(' | ')' => (0.22 * em + reach * 0.06).min(0.45 * em),
            '{' | '}' => 0.42 * em,
            '|' => 0.1 * em,
            '‖' => 0.2 * em,
            _ => 0.24 * em,
        };
        let (pad, top) = (0.08 * em, -(axis + reach));
        let area = Rect::new(out.width + pad, top, width, reach * 2.0);
        out.ink.push(Ink::Fence { shape, area, width: (0.055 * em).max(1.0) });
        out.width += width + 2.0 * pad;
        out.above = out.above.max(axis + reach);
        out.below = out.below.max(reach - axis);
    }

    fn row(&mut self, nodes: &[Node], level: usize, display: bool) -> MathBox {
        let em = self.size(level);
        let mut out = MathBox::default();
        let mut previous: Option<Class> = None;
        for node in nodes {
            let mut class = class_of(node);
            // A sign with nothing to its left is the sign of a number, not an operation.
            let unary = previous.is_none_or(|p| !matches!(p, Class::Ord | Class::Close));
            if class == Some(Class::Bin) && unary {
                class = Some(Class::Ord);
            }
            let gap = match (previous, class) {
                (Some(a), Some(b)) if level == 0 => spacing(a, b) * em,
                (Some(Class::Op), Some(Class::Ord)) | (Some(Class::Ord), Some(Class::Op)) => 0.167 * em,
                _ => 0.0,
            };
            let laid = self.node(node, level, display);
            out.append(laid, gap);
            previous = class.or(previous);
        }
        out
    }

    fn grid(&mut self, rows: &[Vec<Node>], left: bool, level: usize, em: f32) -> MathBox {
        let cells: Vec<Vec<MathBox>> =
            rows.iter().map(|row| row.iter().map(|cell| self.node(cell, level, false)).collect()).collect();
        let columns = cells.iter().map(Vec::len).max().unwrap_or(0);
        let widths: Vec<f32> = (0..columns)
            .map(|c| cells.iter().filter_map(|row| row.get(c)).map(|b| b.width).fold(0.0, f32::max))
            .collect();
        let heights: Vec<(f32, f32)> = cells
            .iter()
            .map(|row| {
                let above = row.iter().map(|b| b.above).fold(0.72 * em, f32::max);
                (above, row.iter().map(|b| b.below).fold(0.24 * em, f32::max))
            })
            .collect();
        let gap = 0.32 * em;
        let total: f32 =
            heights.iter().map(|(a, b)| a + b).sum::<f32>() + gap * heights.len().saturating_sub(1) as f32;
        let mut top = -AXIS * em - total / 2.0;
        let mut out = MathBox::default();
        for (row, (above, below)) in cells.into_iter().zip(heights) {
            let mut x = 0.0;
            for (cell, width) in row.into_iter().zip(&widths) {
                let inset = if left { 0.0 } else { (width - cell.width) / 2.0 };
                out.place(cell, x + inset, top + above);
                x += width + 0.9 * em;
            }
            top += above + below + gap;
        }
        out.width = widths.iter().sum::<f32>() + 0.9 * em * columns.saturating_sub(1) as f32;
        out
    }
}

fn stacked(base: MathBox, below: Option<MathBox>, above: Option<MathBox>, em: f32) -> MathBox {
    let widest = |b: &Option<MathBox>| b.as_ref().map_or(0.0, |b| b.width);
    let width = base.width.max(widest(&below)).max(widest(&above));
    let (up, down) = (base.above, base.below);
    let mut out = MathBox::default();
    let x = (width - base.width) / 2.0;
    out.place(base, x, 0.0);
    if let Some(above) = above {
        let (x, y) = ((width - above.width) / 2.0, -(up + 0.16 * em + above.below));
        out.place(above, x, y);
    }
    if let Some(below) = below {
        let (x, y) = ((width - below.width) / 2.0, down + 0.18 * em + below.above);
        out.place(below, x, y);
    }
    out.width = width;
    out
}

fn beside(base: MathBox, below: Option<MathBox>, above: Option<MathBox>, em: f32, slant: f32) -> MathBox {
    let (x, up, down) = (base.width, base.above, base.below);
    let mut out = base;
    let mut rise = (up - 0.32 * em).max(0.38 * em);
    let mut drop = (down + 0.06 * em).max(0.18 * em);
    if let (Some(above), Some(below)) = (&above, &below) {
        // Scripts on both sides never touch.
        let room = rise - above.below + drop - below.above;
        if room < 0.16 * em {
            rise += (0.16 * em - room) / 2.0;
            drop += (0.16 * em - room) / 2.0;
        }
    }
    if let Some(above) = above {
        out.place(above, x + 0.04 * em, -rise);
    }
    if let Some(below) = below {
        out.place(below, (x + 0.02 * em - slant).max(0.0), drop);
    }
    out.width += 0.05 * em;
    out
}

fn class_of(node: &Node) -> Option<Class> {
    Some(match node {
        Node::Symbol { class, .. } => *class,
        Node::Name { .. } | Node::Big { .. } => Class::Op,
        Node::Scripts { base, .. } => return class_of(base).or(Some(Class::Ord)),
        Node::Space(_) => return None,
        _ => Class::Ord,
    })
}

fn spacing(left: Class, right: Class) -> f32 {
    use Class::{Bin, Close, Op, Open, Ord, Punct, Rel};
    match (left, right) {
        (Open, _) | (_, Close | Punct) => 0.0,
        (Punct, _) => 0.167,
        (Rel, Rel) => 0.0,
        (Rel, _) | (_, Rel) => 0.278,
        (Bin, _) | (_, Bin) => 0.222,
        (Op, Open) => 0.0,
        (Op, _) | (Ord | Close, Op) => 0.167,
        _ => 0.0,
    }
}

/// The mathematical italic of a letter, which the math font holds as characters of their own.
fn slanted(c: char) -> char {
    let from = |start: u32, first: char| char::from_u32(start + (c as u32 - first as u32));
    match c {
        // Planck's constant keeps the place of the italic h.
        'h' => Some('ℎ'),
        'a'..='z' => from(0x1d44e, 'a'),
        'A'..='Z' => from(0x1d434, 'A'),
        'α'..='ω' => from(0x1d6fc, 'α'),
        'ϵ' => Some('𝜖'),
        'ϑ' => Some('𝜗'),
        'ϕ' => Some('𝜙'),
        'ϱ' => Some('𝜚'),
        _ => None,
    }
    .unwrap_or(c)
}

#[cfg(test)]
mod tests {
    use super::Formula;

    #[test]
    fn reads_the_formulas_of_the_courses() {
        for source in [
            r"f'(a) = \lim_{h \to 0} \frac{f(a+h) - f(a)}{h}",
            r"\left(\frac{u}{v}\right)' = \frac{u'v - uv'}{v^2}",
            r"\int_0^1 x^2\,dx = \left[\frac{x^3}{3}\right]_0^1",
            r"\sum_{k=0}^{n} \binom{n}{k} a^k b^{n-k}",
            r"\begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix}",
            r"|x| = \begin{cases} x & \text{si } x \geq 0 \\ -x & \text{sinon} \end{cases}",
            r"\sqrt[3]{8} = 2,\quad \vec{u} \cdot \vec{v} = 0",
            r"x \in \mathbb{R} \setminus \{0\}",
            r"\Delta = b^2 - 4ac",
        ] {
            assert!(Formula::parse(source).is_ok(), "{source}: {:?}", Formula::parse(source).err());
        }
    }

    #[test]
    fn refuses_what_it_cannot_show_whole() {
        for source in [r"\frac{1}", r"\inconnu{x}", "x^", "{x", r"\left( x", "a^b^c", r"\sqrt[3{x}"] {
            assert!(Formula::parse(source).is_err(), "{source}");
        }
        let nested = "{".repeat(5000);
        assert!(Formula::parse(&nested).is_err(), "deep nesting is refused, not a crash");
    }
}
