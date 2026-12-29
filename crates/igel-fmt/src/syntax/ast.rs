//! The syntax tree, in the shape of rustc's `rustc_ast` without what formatting has no use for:
//! node ids, token copies and the nodes of error recovery.

use std::fmt;

pub use GenericArgs::*;

pub use super::span::{Span, Spanned};
pub use super::stream::{DelimSpan, TokenStream};
pub use super::symbol::{Ident, Symbol, kw};
pub use super::token::{self, CommentKind, Delimiter};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mutability {
    Not,
    Mut,
}

impl Mutability {
    pub fn is_mut(self) -> bool {
        self == Mutability::Mut
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pinnedness {
    Not,
    Pinned,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Movability {
    Static,
    Movable,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Label {
    pub ident: Ident,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lifetime {
    pub ident: Ident,
}

impl fmt::Display for Lifetime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.ident.fmt(f)
    }
}

#[derive(Clone, Debug)]
pub struct Path {
    pub span: Span,
    pub segments: Segments,
}

/// Most paths are a single name, which needs no memory of its own.
#[derive(Clone, Debug)]
pub enum Segments {
    One(PathSegment),
    Many(Vec<PathSegment>),
}

impl Segments {
    pub const fn new() -> Segments {
        Segments::Many(Vec::new())
    }

    pub fn push(&mut self, segment: PathSegment) {
        *self = match std::mem::take(self) {
            Segments::Many(segments) if segments.is_empty() => Segments::One(segment),
            Segments::Many(mut segments) => {
                segments.push(segment);
                Segments::Many(segments)
            }
            Segments::One(first) => Segments::Many(vec![first, segment]),
        };
    }
}

impl Default for Segments {
    fn default() -> Segments {
        Segments::new()
    }
}

impl std::ops::Deref for Segments {
    type Target = [PathSegment];

    fn deref(&self) -> &[PathSegment] {
        match self {
            Segments::One(segment) => std::slice::from_ref(segment),
            Segments::Many(segments) => segments,
        }
    }
}

impl PartialEq<Symbol> for Path {
    fn eq(&self, name: &Symbol) -> bool {
        matches!(&self.segments[..], [s] if s.args.is_none() && s.ident.name == *name)
    }
}

impl Path {
    pub fn from_ident(ident: Ident) -> Path {
        Path {
            segments: Segments::One(PathSegment::from_ident(ident)),
            span: ident.span,
        }
    }

    pub fn is_global(&self) -> bool {
        self.segments
            .first()
            .is_some_and(|s| s.ident.name == kw::PathRoot)
    }
}

#[derive(Clone, Debug)]
pub struct PathSegment {
    pub ident: Ident,
    pub args: Option<Box<GenericArgs>>,
}

impl PathSegment {
    pub fn from_ident(ident: Ident) -> PathSegment {
        PathSegment { ident, args: None }
    }

    pub fn path_root(span: Span) -> PathSegment {
        PathSegment::from_ident(Ident::new(kw::PathRoot, span))
    }

    pub fn span(&self) -> Span {
        match &self.args {
            Some(args) => self.ident.span.to(args.span()),
            None => self.ident.span,
        }
    }
}

#[derive(Clone, Debug)]
pub enum GenericArgs {
    AngleBracketed(AngleBracketedArgs),
    Parenthesized(ParenthesizedArgs),
    /// `(..)`
    ParenthesizedElided(Span),
}

impl GenericArgs {
    pub fn is_angle_bracketed(&self) -> bool {
        matches!(self, AngleBracketed(..))
    }

    pub fn span(&self) -> Span {
        match self {
            AngleBracketed(data) => data.span,
            Parenthesized(data) => data.span,
            ParenthesizedElided(span) => *span,
        }
    }
}

#[derive(Clone, Debug)]
pub enum GenericArg {
    Lifetime(Lifetime),
    Type(Box<Ty>),
    Const(AnonConst),
}

impl GenericArg {
    pub fn span(&self) -> Span {
        match self {
            GenericArg::Lifetime(lt) => lt.ident.span,
            GenericArg::Type(ty) => ty.span,
            GenericArg::Const(ct) => ct.value.span,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AngleBracketedArgs {
    pub span: Span,
    pub args: Vec<AngleBracketedArg>,
}

#[derive(Clone, Debug)]
pub enum AngleBracketedArg {
    Arg(GenericArg),
    Constraint(AssocItemConstraint),
}

impl AngleBracketedArg {
    pub fn span(&self) -> Span {
        match self {
            AngleBracketedArg::Arg(arg) => arg.span(),
            AngleBracketedArg::Constraint(constraint) => constraint.span,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ParenthesizedArgs {
    pub span: Span,
    pub inputs: Vec<Box<Ty>>,
    pub inputs_span: Span,
    pub output: FnRetTy,
}

#[derive(Clone, Copy, Debug)]
pub struct TraitBoundModifiers {
    pub constness: BoundConstness,
    pub asyncness: BoundAsyncness,
    pub polarity: BoundPolarity,
}

#[derive(Clone, Debug)]
pub enum GenericBound {
    Trait(PolyTraitRef),
    Outlives(Lifetime),
    Use(Vec<PreciseCapturingArg>, Span),
}

impl GenericBound {
    pub fn span(&self) -> Span {
        match self {
            GenericBound::Trait(t) => t.span,
            GenericBound::Outlives(l) => l.ident.span,
            GenericBound::Use(_, span) => *span,
        }
    }
}

pub type GenericBounds = Vec<GenericBound>;

#[derive(Clone, Debug)]
pub enum GenericParamKind {
    Lifetime,
    Type {
        default: Option<Box<Ty>>,
    },
    Const {
        ty: Box<Ty>,
        /// From `const` to the end of the type or default.
        span: Span,
        default: Option<AnonConst>,
    },
}

#[derive(Clone, Debug)]
pub struct GenericParam {
    pub ident: Ident,
    pub attrs: AttrVec,
    pub bounds: GenericBounds,
    pub kind: GenericParamKind,
    pub colon_span: Option<Span>,
}

#[derive(Clone, Debug)]
pub struct Generics {
    pub params: Vec<GenericParam>,
    pub where_clause: WhereClause,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct WhereClause {
    pub has_where_token: bool,
    pub predicates: Vec<WherePredicate>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct WherePredicate {
    pub attrs: AttrVec,
    pub kind: WherePredicateKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum WherePredicateKind {
    BoundPredicate(WhereBoundPredicate),
    RegionPredicate(WhereRegionPredicate),
}

#[derive(Clone, Debug)]
pub struct WhereBoundPredicate {
    pub bound_generic_params: Vec<GenericParam>,
    pub bounded_ty: Box<Ty>,
    pub bounds: GenericBounds,
}

#[derive(Clone, Debug)]
pub struct WhereRegionPredicate {
    pub lifetime: Lifetime,
    pub bounds: GenericBounds,
}

#[derive(Clone, Debug)]
pub struct Crate {
    pub attrs: AttrVec,
    pub items: Vec<Box<Item>>,
    pub spans: ModSpans,
}

#[derive(Clone, Debug)]
pub struct MetaItem {
    pub path: Path,
    pub kind: MetaItemKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum MetaItemKind {
    Word,
    List(Vec<MetaItemInner>),
    NameValue(MetaItemLit),
}

#[derive(Clone, Debug)]
pub enum MetaItemInner {
    MetaItem(MetaItem),
    Lit(MetaItemLit),
}

impl MetaItem {
    pub fn has_name(&self, name: Symbol) -> bool {
        self.path == name
    }

    pub fn value(&self) -> Option<&MetaItemLit> {
        match &self.kind {
            MetaItemKind::NameValue(lit) => Some(lit),
            _ => None,
        }
    }
}

impl MetaItemInner {
    pub fn span(&self) -> Span {
        match self {
            MetaItemInner::MetaItem(m) => m.span,
            MetaItemInner::Lit(l) => l.span,
        }
    }

    pub fn meta_item(&self) -> Option<&MetaItem> {
        match self {
            MetaItemInner::MetaItem(m) => Some(m),
            MetaItemInner::Lit(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MetaItemLit {
    pub lit: token::Lit,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub rules: BlockCheckMode,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Pat {
    pub kind: PatKind,
    pub span: Span,
}

impl Pat {
    /// Whether the pattern is `!`, or matches nothing because of one inside.
    pub fn could_be_never_pattern(&self) -> bool {
        match &self.kind {
            PatKind::Never | PatKind::MacCall(_) => true,
            PatKind::Or(pats) => pats.iter().all(Pat::could_be_never_pattern),
            PatKind::Ident(_, _, Some(p))
            | PatKind::Box(p)
            | PatKind::Deref(p)
            | PatKind::Ref(p, ..)
            | PatKind::Paren(p)
            | PatKind::Guard(p, _) => p.could_be_never_pattern(),
            PatKind::Struct(_, _, fields, _) => {
                fields.iter().any(|f| f.pat.could_be_never_pattern())
            }
            PatKind::TupleStruct(_, _, pats) | PatKind::Tuple(pats) | PatKind::Slice(pats) => {
                pats.iter().any(Pat::could_be_never_pattern)
            }
            _ => false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct PatField {
    pub ident: Ident,
    pub pat: Box<Pat>,
    pub is_shorthand: bool,
    pub attrs: AttrVec,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByRef {
    Yes(Pinnedness, Mutability),
    No,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindingMode(pub ByRef, pub Mutability);

impl BindingMode {
    pub const NONE: Self = Self(ByRef::No, Mutability::Not);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RangeEnd {
    Included(RangeSyntax),
    Excluded,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RangeSyntax {
    DotDotDot,
    DotDotEq,
}

#[derive(Clone, Debug)]
pub enum PatKind {
    /// A parameter that is only a type.
    Missing,
    Wild,
    Ident(BindingMode, Ident, Option<Box<Pat>>),
    Struct(Option<Box<QSelf>>, Path, Vec<PatField>, PatFieldsRest),
    TupleStruct(Option<Box<QSelf>>, Path, Vec<Pat>),
    Or(Vec<Pat>),
    Path(Option<Box<QSelf>>, Path),
    Tuple(Vec<Pat>),
    Box(Box<Pat>),
    /// `deref!(..)`
    Deref(Box<Pat>),
    Ref(Box<Pat>, Pinnedness, Mutability),
    Expr(Box<Expr>),
    Range(Option<Box<Expr>>, Option<Box<Expr>>, Spanned<RangeEnd>),
    Slice(Vec<Pat>),
    Rest,
    Never,
    Guard(Box<Pat>, Box<Guard>),
    Paren(Box<Pat>),
    MacCall(Box<MacCall>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PatFieldsRest {
    Rest(Span),
    None,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BorrowKind {
    Ref,
    Raw,
    Pin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOpKind {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    And,
    Or,
    BitXor,
    BitAnd,
    BitOr,
    Shl,
    Shr,
    Eq,
    Lt,
    Le,
    Ne,
    Ge,
    Gt,
}

impl BinOpKind {
    pub fn as_str(&self) -> &'static str {
        use BinOpKind::*;
        match self {
            Add => "+",
            Sub => "-",
            Mul => "*",
            Div => "/",
            Rem => "%",
            And => "&&",
            Or => "||",
            BitXor => "^",
            BitAnd => "&",
            BitOr => "|",
            Shl => "<<",
            Shr => ">>",
            Eq => "==",
            Lt => "<",
            Le => "<=",
            Ne => "!=",
            Ge => ">=",
            Gt => ">",
        }
    }

    pub fn precedence(&self) -> ExprPrecedence {
        use BinOpKind::*;
        match self {
            Mul | Div | Rem => ExprPrecedence::Product,
            Add | Sub => ExprPrecedence::Sum,
            Shl | Shr => ExprPrecedence::Shift,
            BitAnd => ExprPrecedence::BitAnd,
            BitXor => ExprPrecedence::BitXor,
            BitOr => ExprPrecedence::BitOr,
            Lt | Gt | Le | Ge | Eq | Ne => ExprPrecedence::Compare,
            And => ExprPrecedence::LAnd,
            Or => ExprPrecedence::LOr,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExprPrecedence {
    /// `return`, `break`, `yield` and closures.
    Jump,
    Assign,
    Range,
    LOr,
    LAnd,
    Compare,
    BitOr,
    BitXor,
    BitAnd,
    Shift,
    Sum,
    Product,
    Cast,
    Prefix,
    Unambiguous,
}

pub type BinOp = Spanned<BinOpKind>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignOpKind {
    AddAssign,
    SubAssign,
    MulAssign,
    DivAssign,
    RemAssign,
    BitXorAssign,
    BitAndAssign,
    BitOrAssign,
    ShlAssign,
    ShrAssign,
}

impl AssignOpKind {
    pub fn as_str(&self) -> &'static str {
        use AssignOpKind::*;
        match self {
            AddAssign => "+=",
            SubAssign => "-=",
            MulAssign => "*=",
            DivAssign => "/=",
            RemAssign => "%=",
            BitXorAssign => "^=",
            BitAndAssign => "&=",
            BitOrAssign => "|=",
            ShlAssign => "<<=",
            ShrAssign => ">>=",
        }
    }
}

pub type AssignOp = Spanned<AssignOpKind>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Deref,
    Not,
    Neg,
}

impl UnOp {
    pub fn as_str(&self) -> &'static str {
        match self {
            UnOp::Deref => "*",
            UnOp::Not => "!",
            UnOp::Neg => "-",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum StmtKind {
    Let(Box<Local>),
    Item(Box<Item>),
    Expr(Box<Expr>),
    Semi(Box<Expr>),
    Empty,
    MacCall(Box<MacCallStmt>),
}

#[derive(Clone, Debug)]
pub struct MacCallStmt {
    pub mac: Box<MacCall>,
    pub style: MacStmtStyle,
    pub attrs: AttrVec,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MacStmtStyle {
    Semicolon,
    Braces,
    NoBraces,
}

#[derive(Clone, Debug)]
pub struct Local {
    pub super_: Option<Span>,
    pub pat: Box<Pat>,
    pub ty: Option<Box<Ty>>,
    pub kind: LocalKind,
    pub span: Span,
    pub colon_sp: Option<Span>,
    pub attrs: AttrVec,
}

#[derive(Clone, Debug)]
pub enum LocalKind {
    Decl,
    Init(Box<Expr>),
    InitElse(Box<Expr>, Box<Block>),
}

impl LocalKind {
    pub fn init(&self) -> Option<&Expr> {
        match self {
            LocalKind::Decl => None,
            LocalKind::Init(i) | LocalKind::InitElse(i, _) => Some(i),
        }
    }

    pub fn init_else_opt(&self) -> Option<(&Expr, Option<&Block>)> {
        match self {
            LocalKind::Decl => None,
            LocalKind::Init(init) => Some((init, None)),
            LocalKind::InitElse(init, els) => Some((init, Some(els))),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Arm {
    pub attrs: AttrVec,
    pub pat: Box<Pat>,
    pub guard: Option<Box<Guard>>,
    pub body: Option<Box<Expr>>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Guard {
    pub cond: Expr,
    pub span_with_leading_if: Span,
}

#[derive(Clone, Debug)]
pub struct ExprField {
    pub attrs: AttrVec,
    pub span: Span,
    pub ident: Ident,
    pub expr: Box<Expr>,
    pub is_shorthand: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BlockCheckMode {
    Default,
    Unsafe(UnsafeSource),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum UnsafeSource {
    UserProvided,
}

#[derive(Clone, Debug)]
pub struct AnonConst {
    pub value: Box<Expr>,
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
    pub attrs: AttrVec,
}

impl Expr {
    pub fn precedence(&self) -> ExprPrecedence {
        fn prefix_attrs_precedence(attrs: &[Attribute]) -> ExprPrecedence {
            if attrs.iter().any(|a| a.style == AttrStyle::Outer) {
                ExprPrecedence::Prefix
            } else {
                ExprPrecedence::Unambiguous
            }
        }
        match &self.kind {
            ExprKind::Closure(closure) => match closure.fn_decl.output {
                FnRetTy::Default(_) => ExprPrecedence::Jump,
                FnRetTy::Ty(_) => prefix_attrs_precedence(&self.attrs),
            },
            ExprKind::Break(_, Some(_))
            | ExprKind::Ret(Some(_))
            | ExprKind::Yield(YieldKind::Prefix(Some(_)))
            | ExprKind::Yeet(Some(_))
            | ExprKind::Become(_) => ExprPrecedence::Jump,
            ExprKind::Range(..) => ExprPrecedence::Range,
            ExprKind::Binary(op, ..) => op.node.precedence(),
            ExprKind::Cast(..) => ExprPrecedence::Cast,
            ExprKind::Assign(..) | ExprKind::AssignOp(..) => ExprPrecedence::Assign,
            ExprKind::AddrOf(..) | ExprKind::Let(..) | ExprKind::Unary(..) => {
                ExprPrecedence::Prefix
            }
            _ => prefix_attrs_precedence(&self.attrs),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ForLoop {
    pub pat: Box<Pat>,
    pub iter: Box<Expr>,
    pub body: Box<Block>,
    pub label: Option<Label>,
    pub kind: ForLoopKind,
}

#[derive(Clone, Debug)]
pub struct Closure {
    pub binder: ClosureBinder,
    pub capture_clause: CaptureBy,
    pub constness: Const,
    pub coroutine_marker: Option<CoroutineMarker>,
    pub movability: Movability,
    pub fn_decl: Box<FnDecl>,
    pub body: Box<Expr>,
    pub fn_decl_span: Span,
    pub fn_arg_span: Span,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum RangeLimits {
    HalfOpen,
    Closed,
}

impl RangeLimits {
    pub fn as_str(&self) -> &'static str {
        match self {
            RangeLimits::HalfOpen => "..",
            RangeLimits::Closed => "..=",
        }
    }
}

#[derive(Clone, Debug)]
pub struct MethodCall {
    pub seg: PathSegment,
    pub receiver: Box<Expr>,
    pub args: Vec<Box<Expr>>,
    /// From the name to the closing parenthesis.
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum StructRest {
    Base(Box<Expr>),
    Rest(Span),
    None,
}

#[derive(Clone, Debug)]
pub struct StructExpr {
    pub qself: Option<Box<QSelf>>,
    pub path: Path,
    pub fields: Vec<ExprField>,
    pub rest: StructRest,
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    Array(Vec<Box<Expr>>),
    ConstBlock(AnonConst),
    Call(Box<Expr>, Vec<Box<Expr>>),
    /// `move(value)`, with the span of `move`.
    Move(Box<Expr>, Span),
    MethodCall(Box<MethodCall>),
    Tup(Vec<Box<Expr>>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Unary(UnOp, Box<Expr>),
    Lit(token::Lit),
    Cast(Box<Expr>, Box<Ty>),
    Let(Box<Pat>, Box<Expr>, Span),
    If(Box<Expr>, Box<Block>, Option<Box<Expr>>),
    While(Box<Expr>, Box<Block>, Option<Label>),
    ForLoop(Box<ForLoop>),
    Loop(Box<Block>, Option<Label>, Span),
    Match(Box<Expr>, Vec<Arm>, MatchKind),
    Closure(Box<Closure>),
    Block(Box<Block>, Option<Label>),
    Gen(CaptureBy, Box<Block>, CoroutineKind, Span),
    Await(Box<Expr>, Span),
    Use(Box<Expr>, Span),
    TryBlock(Box<Block>, Option<Box<Ty>>),
    Assign(Box<Expr>, Box<Expr>, Span),
    AssignOp(AssignOp, Box<Expr>, Box<Expr>),
    Field(Box<Expr>, Ident),
    Index(Box<Expr>, Box<Expr>, Span),
    Range(Option<Box<Expr>>, Option<Box<Expr>>, RangeLimits),
    Underscore,
    Path(Option<Box<QSelf>>, Path),
    AddrOf(BorrowKind, Mutability, Box<Expr>),
    Break(Option<Label>, Option<Box<Expr>>),
    Continue(Option<Label>),
    Ret(Option<Box<Expr>>),
    /// `builtin # name(..)`: syntax the standard library's macros expand to.
    Builtin(Box<DelimArgs>),
    MacCall(Box<MacCall>),
    Struct(Box<StructExpr>),
    Repeat(Box<Expr>, AnonConst),
    Paren(Box<Expr>),
    Try(Box<Expr>),
    Yield(YieldKind),
    Yeet(Option<Box<Expr>>),
    Become(Box<Expr>),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ForLoopKind {
    For,
    ForAwait,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum CoroutineKind {
    Async,
    Gen,
    AsyncGen,
}

impl fmt::Display for CoroutineKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl CoroutineKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            CoroutineKind::Async => "async",
            CoroutineKind::Gen => "gen",
            CoroutineKind::AsyncGen => "async gen",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CoroutineMarker {
    pub kind: CoroutineKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct QSelf {
    pub ty: Box<Ty>,
    /// The path before the `>`; empty for `<T>::a`.
    pub path_span: Span,
    /// How many of the path's segments are inside the `<>`.
    pub position: usize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum CaptureBy {
    Value { move_kw: Span },
    Ref,
    Use { use_kw: Span },
}

#[derive(Clone, Debug)]
pub enum ClosureBinder {
    NotPresent,
    For {
        span: Span,
        generic_params: Vec<GenericParam>,
    },
}

#[derive(Clone, Debug)]
pub struct MacCall {
    pub path: Path,
    pub args: Box<DelimArgs>,
}

impl MacCall {
    pub fn span(&self) -> Span {
        self.path.span.to(self.args.dspan.entire())
    }
}

#[derive(Clone, Debug)]
pub enum AttrArgs {
    Empty,
    Delimited(DelimArgs),
    Eq { eq_span: Span, expr: Box<Expr> },
}

#[derive(Clone, Debug)]
pub struct DelimArgs {
    pub dspan: DelimSpan,
    pub delim: Delimiter,
    pub tokens: TokenStream,
}

impl DelimArgs {
    pub fn need_semicolon(&self) -> bool {
        self.delim != Delimiter::Brace
    }
}

#[derive(Clone, Debug)]
pub struct MacroDef {
    pub body: Box<DelimArgs>,
    pub macro_rules: bool,
    /// `macro name(args) { body }`: `body` covers both parts.
    pub has_args: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MatchKind {
    Prefix,
    Postfix,
}

#[derive(Clone, Debug)]
pub enum YieldKind {
    Prefix(Option<Box<Expr>>),
    Postfix(Box<Expr>),
}

/// The string of an ABI.
#[derive(Clone, Copy, Debug)]
pub struct StrLit {
    /// The text between the quotes.
    pub symbol_unescaped: Symbol,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct FnSig {
    pub header: FnHeader,
    pub decl: Box<FnDecl>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct AssocItemConstraint {
    pub ident: Ident,
    pub gen_args: Option<GenericArgs>,
    pub kind: AssocItemConstraintKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum Term {
    Ty(Box<Ty>),
    Const(AnonConst),
}

#[derive(Clone, Debug)]
pub enum AssocItemConstraintKind {
    Equality { term: Term },
    Bound { bounds: GenericBounds },
}

#[derive(Clone, Debug)]
pub struct Ty {
    pub kind: TyKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct FnPtrTy {
    pub safety: Safety,
    pub ext: Extern,
    pub generic_params: Vec<GenericParam>,
    pub decl: Box<FnDecl>,
    pub decl_span: Span,
}

#[derive(Clone, Debug)]
pub struct UnsafeBinderTy {
    pub generic_params: Vec<GenericParam>,
    pub inner_ty: Box<Ty>,
}

#[derive(Clone, Debug)]
pub enum TyKind {
    Slice(Box<Ty>),
    Array(Box<Ty>, AnonConst),
    Ptr(Box<Ty>, Mutability),
    Ref(Option<Lifetime>, Box<Ty>, Mutability),
    PinnedRef(Option<Lifetime>, Box<Ty>, Mutability),
    FnPtr(Box<FnPtrTy>),
    UnsafeBinder(Box<UnsafeBinderTy>),
    Never,
    Tup(Vec<Box<Ty>>),
    Path(Option<Box<QSelf>>, Path),
    TraitObject(GenericBounds, TraitObjectSyntax),
    ImplTrait(GenericBounds),
    Paren(Box<Ty>),
    Infer,
    ImplicitSelf,
    MacCall(Box<MacCall>),
    CVarArgs,
    /// `builtin # name(..)`, `typeof(..)`
    Builtin,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TraitObjectSyntax {
    Dyn,
    None,
}

#[derive(Clone, Debug)]
pub enum PreciseCapturingArg {
    Lifetime(Lifetime),
    Arg(Path),
}

#[derive(Clone, Debug)]
pub struct Param {
    pub attrs: AttrVec,
    pub ty: Box<Ty>,
    pub pat: Box<Pat>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum SelfKind {
    /// `self`, `mut self`
    Value(Mutability),
    /// `&'lt self`, `&'lt mut self`
    Region(Option<Lifetime>, Mutability),
    /// `&'lt pin const self`, `&'lt pin mut self`
    Pinned(Option<Lifetime>, Mutability),
    /// `self: TYPE`, `mut self: TYPE`
    Explicit(Box<Ty>, Mutability),
}

pub type ExplicitSelf = Spanned<SelfKind>;

impl Param {
    pub fn to_self(&self) -> Option<ExplicitSelf> {
        let PatKind::Ident(BindingMode(ByRef::No, mutbl), ident, _) = self.pat.kind else {
            return None;
        };
        if ident.name != kw::SelfLower || ident.raw {
            return None;
        }
        Some(match &self.ty.kind {
            TyKind::ImplicitSelf => super::span::respan(self.pat.span, SelfKind::Value(mutbl)),
            TyKind::Ref(lt, ty, mutbl) if matches!(ty.kind, TyKind::ImplicitSelf) => {
                super::span::respan(self.pat.span, SelfKind::Region(*lt, *mutbl))
            }
            TyKind::PinnedRef(lt, ty, mutbl) if matches!(ty.kind, TyKind::ImplicitSelf) => {
                super::span::respan(self.pat.span, SelfKind::Pinned(*lt, *mutbl))
            }
            _ => super::span::respan(
                self.pat.span.to(self.ty.span),
                SelfKind::Explicit(self.ty.clone(), mutbl),
            ),
        })
    }

    pub fn is_self(&self) -> bool {
        matches!(self.pat.kind, PatKind::Ident(_, i, _) if i.name == kw::SelfLower && !i.raw)
    }
}

#[derive(Clone, Debug)]
pub struct FnDecl {
    pub inputs: Vec<Param>,
    pub output: FnRetTy,
}

impl FnDecl {
    pub fn has_self(&self) -> bool {
        self.inputs.first().is_some_and(Param::is_self)
    }

    pub fn c_variadic(&self) -> bool {
        self.inputs
            .last()
            .is_some_and(|arg| matches!(arg.ty.kind, TyKind::CVarArgs))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum IsAuto {
    Yes,
    No,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Safety {
    Unsafe(Span),
    Safe(Span),
    Default,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Const {
    Yes(Span),
    No,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Defaultness {
    Implicit,
    Default(Span),
    Final(Span),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ImplPolarity {
    Positive,
    Negative(Span),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BoundPolarity {
    Positive,
    Negative(Span),
    Maybe(Span),
}

impl BoundPolarity {
    pub fn as_str(self) -> &'static str {
        match self {
            BoundPolarity::Positive => "",
            BoundPolarity::Negative(_) => "!",
            BoundPolarity::Maybe(_) => "?",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BoundConstness {
    Never,
    Always(Span),
    Maybe(Span),
}

impl BoundConstness {
    pub fn as_str(self) -> &'static str {
        match self {
            BoundConstness::Never => "",
            BoundConstness::Always(_) => "const",
            BoundConstness::Maybe(_) => "[const]",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BoundAsyncness {
    Normal,
    Async(Span),
}

impl BoundAsyncness {
    pub fn as_str(self) -> &'static str {
        match self {
            BoundAsyncness::Normal => "",
            BoundAsyncness::Async(_) => "async",
        }
    }
}

#[derive(Clone, Debug)]
pub enum FnRetTy {
    /// Nothing written; an empty span where it would be.
    Default(Span),
    Ty(Box<Ty>),
}

impl FnRetTy {
    pub fn span(&self) -> Span {
        match self {
            FnRetTy::Default(span) => *span,
            FnRetTy::Ty(ty) => ty.span,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Inline {
    Yes,
    No,
}

#[derive(Clone, Debug)]
pub enum ModKind {
    Loaded(Vec<Box<Item>>, Inline, ModSpans),
    Unloaded,
}

#[derive(Clone, Copy, Debug, Default)]
/// Up to and with the closing brace.
pub struct ModSpans {
    pub inner_span: Span,
}

#[derive(Clone, Debug)]
pub struct ForeignMod {
    pub extern_span: Span,
    pub safety: Safety,
    pub abi: Option<StrLit>,
    pub items: Vec<Box<ForeignItem>>,
}

#[derive(Clone, Debug)]
pub struct EnumDef {
    pub variants: Vec<Variant>,
}

#[derive(Clone, Debug)]
pub struct Variant {
    pub attrs: AttrVec,
    pub span: Span,
    pub vis: Visibility,
    pub ident: Ident,
    pub data: VariantData,
    pub disr_expr: Option<AnonConst>,
}

#[derive(Clone, Debug)]
pub enum UseTreeKind {
    Simple(Option<Ident>),
    Nested { items: Vec<UseTree>, span: Span },
    Glob(Span),
}

#[derive(Clone, Debug)]
pub struct UseTree {
    pub prefix: Path,
    pub kind: UseTreeKind,
}

impl UseTree {
    pub fn span(&self) -> Span {
        self.prefix.span.to(match self.kind {
            UseTreeKind::Simple(None) => self.prefix.span,
            UseTreeKind::Simple(Some(name)) => name.span,
            UseTreeKind::Nested { span, .. } => span,
            UseTreeKind::Glob(span) => span,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AttrStyle {
    Outer,
    Inner,
}

pub type AttrVec = Vec<Attribute>;

#[derive(Clone, Debug)]
pub struct Attribute {
    pub kind: AttrKind,
    pub style: AttrStyle,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum AttrKind {
    Normal(Box<AttrItem>),
    DocComment(CommentKind),
    /// Not in the source: the item has to stay as it is.
    Keep,
}

#[derive(Clone, Debug)]
pub struct AttrItem {
    pub unsafety: Safety,
    pub path: Path,
    pub args: AttrArgs,
    pub span: Span,
}

impl Attribute {
    pub fn is_doc_comment(&self) -> bool {
        matches!(self.kind, AttrKind::DocComment(..))
    }

    pub fn get_normal_item(&self) -> Option<&AttrItem> {
        match &self.kind {
            AttrKind::Normal(item) => Some(item),
            AttrKind::DocComment(_) | AttrKind::Keep => None,
        }
    }

    pub fn has_name(&self, name: Symbol) -> bool {
        self.get_normal_item().is_some_and(|i| i.path == name)
    }

    pub fn name(&self) -> Option<Symbol> {
        match &self.get_normal_item()?.path.segments[..] {
            [segment] => Some(segment.ident.name),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct TraitRef {
    pub path: Path,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Parens {
    Yes,
    No,
}

#[derive(Clone, Debug)]
pub struct PolyTraitRef {
    pub bound_generic_params: Vec<GenericParam>,
    pub modifiers: TraitBoundModifiers,
    pub trait_ref: TraitRef,
    pub span: Span,
    pub parens: Parens,
}

#[derive(Clone, Debug)]
pub struct Visibility {
    pub kind: VisibilityKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum VisibilityKind {
    Public,
    Restricted { path: Box<Path>, shorthand: bool },
    Inherited,
}

/// `impl(in path)` on a trait, `mut(in path)` on a field.
#[derive(Clone, Debug)]
pub struct Restriction {
    pub kind: RestrictionKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum RestrictionKind {
    Unrestricted,
    Restricted { path: Box<Path>, shorthand: bool },
}

#[derive(Clone, Debug)]
pub struct FieldDef {
    pub attrs: AttrVec,
    pub span: Span,
    pub vis: Visibility,
    pub mut_restriction: Restriction,
    pub safety: Safety,
    pub ident: Option<Ident>,
    pub ty: Box<Ty>,
    pub default: Option<AnonConst>,
}

#[derive(Clone, Debug)]
pub enum VariantData {
    Struct { fields: Vec<FieldDef> },
    Tuple(Vec<FieldDef>),
    Unit,
}

impl VariantData {
    pub fn fields(&self) -> &[FieldDef] {
        match self {
            VariantData::Struct { fields } | VariantData::Tuple(fields) => fields,
            VariantData::Unit => &[],
        }
    }
}

#[derive(Clone, Debug)]
pub struct Item<K = ItemKind> {
    pub attrs: AttrVec,
    pub span: Span,
    pub vis: Visibility,
    pub kind: K,
}

#[derive(Clone, Copy, Debug)]
pub enum Extern {
    None,
    Implicit(Span),
    Explicit(StrLit, Span),
}

impl Extern {
    pub fn from_abi(abi: Option<StrLit>, span: Span) -> Extern {
        match abi {
            Some(name) => Extern::Explicit(name, span),
            None => Extern::Implicit(span),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FnHeader {
    pub constness: Const,
    pub coroutine_marker: Option<CoroutineMarker>,
    pub safety: Safety,
    pub ext: Extern,
}

#[derive(Clone, Debug)]
pub struct TraitAlias {
    pub constness: Const,
    pub ident: Ident,
    pub generics: Generics,
    pub bounds: GenericBounds,
}

#[derive(Clone, Debug)]
pub struct Trait {
    pub impl_restriction: Restriction,
    pub constness: Const,
    pub safety: Safety,
    pub is_auto: IsAuto,
    pub ident: Ident,
    pub generics: Generics,
    pub bounds: GenericBounds,
    pub items: Vec<Box<AssocItem>>,
}

#[derive(Clone, Debug)]
pub struct TyAlias {
    pub defaultness: Defaultness,
    pub ident: Ident,
    pub generics: Generics,
    pub after_where_clause: WhereClause,
    pub bounds: GenericBounds,
    pub ty: Option<Box<Ty>>,
}

#[derive(Clone, Debug)]
pub struct Impl {
    pub generics: Generics,
    pub constness: Const,
    pub of_trait: Option<Box<TraitImplHeader>>,
    pub self_ty: Box<Ty>,
    pub items: Vec<Box<AssocItem>>,
}

#[derive(Clone, Debug)]
pub struct TraitImplHeader {
    pub defaultness: Defaultness,
    pub safety: Safety,
    pub polarity: ImplPolarity,
    pub trait_ref: TraitRef,
}

#[derive(Clone, Debug)]
pub struct Fn {
    pub defaultness: Defaultness,
    pub ident: Ident,
    pub generics: Generics,
    pub sig: FnSig,

    pub body: Option<Box<Block>>,
}

#[derive(Clone, Debug)]
pub struct StaticItem {
    pub ident: Ident,
    pub ty: Box<Ty>,
    pub safety: Safety,
    pub mutability: Mutability,
    pub expr: Option<Box<Expr>>,
}

#[derive(Clone, Debug)]
pub struct ConstItem {
    pub defaultness: Defaultness,
    /// `type const NAME`
    pub is_type: bool,
    pub ident: Ident,
    pub generics: Generics,
    pub ty: Box<Ty>,
    pub body: Option<Box<Expr>>,
}

#[derive(Clone, Debug)]
pub struct ConstBlockItem {
    pub span: Span,
    pub block: Box<Block>,
}

#[derive(Clone, Debug)]
pub enum ItemKind {
    ExternCrate(Option<Symbol>, Ident),
    Use(UseTree),
    Static(Box<StaticItem>),
    Const(Box<ConstItem>),
    ConstBlock(ConstBlockItem),
    Fn(Box<Fn>),
    Mod(Safety, Ident, ModKind),
    ForeignMod(ForeignMod),
    TyAlias(Box<TyAlias>),
    Enum(Ident, Generics, EnumDef),
    Struct(Ident, Generics, VariantData),
    Union(Ident, Generics, VariantData),
    Trait(Box<Trait>),
    TraitAlias(Box<TraitAlias>),
    Impl(Impl),
    MacCall(Box<MacCall>),
    MacroDef(Ident, MacroDef),
    /// `reuse path::name;`, single, as a list or as a glob.
    Delegation,
}

pub type AssocItem = Item<AssocItemKind>;

#[derive(Clone, Debug)]
pub enum AssocItemKind {
    Const(Box<ConstItem>),
    Fn(Box<Fn>),
    Type(Box<TyAlias>),
    MacCall(Box<MacCall>),
    Delegation,
}

pub type ForeignItem = Item<ForeignItemKind>;

#[derive(Clone, Debug)]
pub enum ForeignItemKind {
    Static(Box<StaticItem>),
    Fn(Box<Fn>),
    TyAlias(Box<TyAlias>),
    MacCall(Box<MacCall>),
}
