//! Syntax tree (`ScriptFile`, declarations, statements, expressions) with exact byte `Span`s
//! so both **Cards** and **Text** operate on a single `.pscript` source of truth.

use crate::types::{ScriptType, Span};
use serde::{Deserialize, Serialize};

/// Parsed `.pscript` file (`SCRIPTING_DESIGN.md` §Language v1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptFile {
    /// Optional `module qualified.name` header.
    pub module_name: Option<(String, Span)>,
    /// `import qualified.Type` headers.
    pub imports: Vec<(String, Span)>,
    /// Single `object Name [extends Parent] ... end` definition.
    pub object: ObjectDecl,
}

/// Top-level `object` declaration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectDecl {
    /// Object type identifier (`Guide`, `Villager`, etc.).
    pub name: String,
    /// Span of `name`.
    pub name_span: Span,
    /// Optional parent object type (`extends Villager`).
    pub extends: Option<(String, Span)>,
    /// Member declarations (`state`, `param`, `signal`, `on`, `proc`, `verb`).
    pub members: Vec<MemberDecl>,
    /// Full span of `object ... end`.
    pub span: Span,
}

/// Member inside an `object` block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemberDecl {
    /// `[@id("...")] state name: Type = constant`
    State(FieldDecl),
    /// `[@id("...")] [override] param name: Type = constant`
    Param(FieldDecl),
    /// `[@id("...")] signal name(p: Type, ...)`
    Signal(SignalDecl),
    /// `[@id("...")] on trigger(p1, p2) ... end`
    Handler(HandlerDecl),
    /// `[override] proc name(p: Type, ...) [-> Type] ... end`
    Proc(ProcDecl),
    /// `[override] verb name(player: Entity, ...) label "..." require expr ... end`
    Verb(VerbDecl),
}

/// `state` or `param` field declaration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldDecl {
    /// Optional `@id("old_name")` stable persistence ID.
    pub stable_id_attr: Option<String>,
    /// True when `override param` is written.
    pub is_override: bool,
    /// Authored field identifier.
    pub name: String,
    /// Span of `name`.
    pub name_span: Span,
    /// Declared static type.
    pub ty: ScriptType,
    /// Default constant expression.
    pub default_expr: Expr,
    /// Enclosing line span.
    pub span: Span,
}

impl FieldDecl {
    /// Effective stable persistence key (`@id(...)` if present, otherwise `self.name`).
    pub fn stable_id(&self) -> &str {
        self.stable_id_attr.as_deref().unwrap_or(&self.name)
    }
}

/// Local `signal` declaration for `after ... ticks emit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignalDecl {
    /// Optional `@id("...")`.
    pub stable_id_attr: Option<String>,
    /// Signal name.
    pub name: String,
    /// Span of `name`.
    pub name_span: Span,
    /// Typed parameters.
    pub params: Vec<TypedParam>,
    /// Full span.
    pub span: Span,
}

/// Typed parameter `name: Type`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypedParam {
    /// Parameter name.
    pub name: String,
    /// Span of `name`.
    pub name_span: Span,
    /// Parameter type.
    pub ty: ScriptType,
}

/// Event handler `on trigger(names) ... end`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandlerDecl {
    /// Optional `@id("...")`.
    pub stable_id_attr: Option<String>,
    /// Authored trigger name (`"interact"` or `"patina.interact"` or signal name).
    pub trigger: String,
    /// Span of `trigger`.
    pub trigger_span: Span,
    /// Bound parameter names (`(player)`).
    pub params: Vec<(String, Span)>,
    /// The type written on each parameter in `params`, if any (`(player: Entity)`), with its
    /// span. The trigger decides the types; a written one must match.
    #[serde(default)]
    pub param_types: Vec<Option<(crate::types::ScriptType, Span)>>,
    /// Handler body statements.
    pub body: Vec<Stmt>,
    /// Full span `on ... end`.
    pub span: Span,
}

/// Reusable procedure `[override] proc name(...) [-> Type] ... end`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcDecl {
    /// Whether `override` was specified.
    pub is_override: bool,
    /// Procedure name.
    pub name: String,
    /// Span of `name`.
    pub name_span: Span,
    /// Typed parameters.
    pub params: Vec<TypedParam>,
    /// Optional return type (`Some(ty)` => pure value-returning proc).
    pub return_type: Option<ScriptType>,
    /// Body statements.
    pub body: Vec<Stmt>,
    /// Full span.
    pub span: Span,
}

/// Player-invokable `[override] verb name(...) label "..." require expr ... end`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerbDecl {
    /// Whether `override` was specified.
    pub is_override: bool,
    /// Verb identifier.
    pub name: String,
    /// Span of `name`.
    pub name_span: Span,
    /// Typed parameters (first must be `Entity` initiating player).
    pub params: Vec<TypedParam>,
    /// Display label (`"Talk"`).
    pub label: String,
    /// Precondition predicate (`require ...`).
    pub require_expr: Expr,
    /// Body statements.
    pub body: Vec<Stmt>,
    /// Full span.
    pub span: Span,
}

/// Named argument `name: expr`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedArg {
    /// Argument name.
    pub name: String,
    /// Span of `name`.
    pub name_span: Span,
    /// Value expression.
    pub value: Expr,
}

/// Statement node with exact byte `Span`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stmt {
    /// Statement payload.
    pub kind: StmtKind,
    /// Enclosing span.
    pub span: Span,
}

/// Statement variants in Patina Script v1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StmtKind {
    /// `let name = expr`
    Let {
        name: String,
        name_span: Span,
        value: Expr,
    },
    /// `set name = expr`
    Set {
        name: String,
        name_span: Span,
        value: Expr,
    },
    /// `say <text> to <recipient>` (desugars to `do patina.show_dialogue(text: ..., to: ...)`).
    Say { text: Expr, recipient: Expr },
    /// `do qualified.action(arg: expr, ...)`
    Do {
        target: String,
        target_span: Span,
        args: Vec<NamedArg>,
    },
    /// `call proc_or_super(arg: expr, ...)`
    Call {
        target: String,
        target_span: Span,
        args: Vec<NamedArg>,
    },
    /// `return [expr]`
    Return { value: Option<Expr> },
    /// `after <ticks> ticks emit <trigger>(arg: expr, ...)`
    AfterTicksEmit {
        delay: Expr,
        trigger: String,
        trigger_span: Span,
        args: Vec<NamedArg>,
    },
    /// `repeat <count> ... end`
    Repeat { count: Expr, body: Vec<Stmt> },
    /// `if <cond> ... [else ...] end`
    If {
        cond: Expr,
        then_branch: Vec<Stmt>,
        else_branch: Vec<Stmt>,
    },
}

/// Binary operators in Patina Script v1 (`or`, `and`, `==`, `!=`, `<`, `<=`, `>`, `>=`, `+`, `-`, `*`, `/`, `%`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BinOp {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

impl BinOp {
    /// True when this operator is a non-chainable comparison (`==`, `!=`, `<`, `<=`, `>`, `>=`).
    pub fn is_comparison(self) -> bool {
        matches!(
            self,
            Self::Eq | Self::Ne | Self::Lt | Self::Le | Self::Gt | Self::Ge
        )
    }
}

/// Unary operators (`not`, unary `-`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnaryOp {
    Not,
    Neg,
}

/// Expression node with exact byte `Span`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expr {
    /// Expression payload.
    pub kind: ExprKind,
    /// Exact span in `.pscript` source (for string literals, includes surrounding quotes `"..."`).
    pub span: Span,
}

/// Expression variants in Patina Script v1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExprKind {
    /// `true` / `false`
    Bool(bool),
    /// 64-bit integer literal
    Int(i64),
    /// String literal `"..."`
    Text(String),
    /// `self`
    SelfEntity,
    /// Variable, parameter, or state identifier
    Ident(String),
    /// `tile(x: i32, y: i32)`
    TileLiteral { x: i32, y: i32 },
    /// `asset("project/relative/path")`
    AssetLiteral(String),
    /// Unary `not expr` or `-expr`
    Unary { op: UnaryOp, expr: Box<Expr> },
    /// Binary `lhs op rhs`
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    /// Pure procedure call `score(player: self)` or registry query `inventory.count(owner: self)`
    Call {
        target: String,
        target_span: Span,
        args: Vec<NamedArg>,
    },
}
