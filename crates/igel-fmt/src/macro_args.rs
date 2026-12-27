//! Reading the arguments of macro calls as expressions, types, patterns and items.
//!
//! Ported from rustfmt's `parse::macros`.

use crate::macros::MacroArg;
use crate::rewrite::RewriteContext;
use crate::syntax::PResult;
use crate::syntax::ast;
use crate::syntax::parser::Parser;
use crate::syntax::span::DUMMY_SP;
use crate::syntax::stream::TokenStream;
use crate::syntax::symbol::{Ident, kw};
use crate::syntax::token::{Delimiter, Token, TokenKind};

fn try_parse<T>(parser: &mut Parser, parse: fn(&mut Parser) -> PResult<T>) -> Option<T> {
    let mut attempt = parser.clone();
    let result = parse(&mut attempt).ok()?;
    *parser = attempt;
    Some(result)
}

fn parse_macro_arg(context: &RewriteContext<'_>, parser: &mut Parser) -> Option<MacroArg> {
    let edition = context.config.edition();
    let token = parser.token;
    let is_doc = matches!(token.kind, TokenKind::DocComment(..));

    let may_begin_expr = |t: &Token| {
        (t.can_begin_expr(edition) || t.is_keyword(kw::Underscore)) && !t.is_keyword(kw::Let)
    };
    if (is_doc || may_begin_expr(&token))
        && let Some(expr) = try_parse(parser, Parser::parse_expr)
    {
        return Some(MacroArg::Expr(expr));
    }
    if (is_doc || token.can_begin_type(edition))
        && let Some(ty) = try_parse(parser, Parser::parse_ty)
    {
        return Some(MacroArg::Ty(ty));
    }
    if (is_doc || token.can_begin_pattern())
        && let Some(pat) = try_parse(parser, Parser::parse_pat_no_top_alt)
    {
        return Some(MacroArg::Pat(Box::new(pat)));
    }
    if token.kind == TokenKind::Eof {
        return None;
    }
    try_parse(parser, Parser::parse_item)?.map(|item| MacroArg::Item(Box::new(item)))
}

pub(crate) struct ParsedMacroArgs {
    /// `vec![value; count]`
    pub(crate) vec_with_semi: bool,
    pub(crate) trailing_comma: bool,
    pub(crate) args: Vec<MacroArg>,
}

fn check_keyword(context: &RewriteContext<'_>, parser: &mut Parser) -> Option<MacroArg> {
    if parser.token.is_reserved_ident(context.config.edition())
        && parser.look_ahead(1, |t| {
            matches!(t.kind, TokenKind::Eof | TokenKind::Comma)
        })
    {
        let name = parser.token.non_raw_name()?;
        parser.bump();
        Some(MacroArg::Keyword(
            Ident::new(name, DUMMY_SP),
            parser.prev_token.span,
        ))
    } else {
        None
    }
}

pub(crate) fn parse_macro_args(
    context: &RewriteContext<'_>,
    tokens: TokenStream,
    style: Delimiter,
    forced_bracket: bool,
) -> Option<ParsedMacroArgs> {
    let mut parser = Parser::of_stream(&tokens);
    let mut parsed = ParsedMacroArgs {
        vec_with_semi: false,
        trailing_comma: false,
        args: Vec::new(),
    };
    if style == Delimiter::Brace {
        return Some(parsed);
    }
    loop {
        let arg = check_keyword(context, &mut parser)
            .or_else(|| parse_macro_arg(context, &mut parser))?;
        parsed.args.push(arg);

        match parser.token.kind {
            TokenKind::Eof => break,
            TokenKind::Comma => (),
            TokenKind::Semi => {
                // Only `vec!`, and only as `value; count`.
                if !forced_bracket {
                    return None;
                }
                parser.bump();
                if parser.token.kind == TokenKind::Eof {
                    return None;
                }
                parsed.args.push(parse_macro_arg(context, &mut parser)?);
                parser.bump();
                if parser.token.kind == TokenKind::Eof && parsed.args.len() == 2 {
                    parsed.vec_with_semi = true;
                    break;
                }
                return None;
            }
            _ if parsed.args.last().is_some_and(MacroArg::is_item) => continue,
            _ => return None,
        }

        parser.bump();
        if parser.token.kind == TokenKind::Eof {
            parsed.trailing_comma = true;
            break;
        }
    }
    Some(parsed)
}

pub(crate) fn parse_expr(tokens: TokenStream) -> Option<Box<ast::Expr>> {
    Parser::of_stream(&tokens).parse_expr().ok()
}

pub(crate) type LazyStatic = (ast::Visibility, Ident, Box<ast::Ty>, Box<ast::Expr>);

pub(crate) fn parse_lazy_static(tokens: TokenStream) -> Option<Vec<LazyStatic>> {
    let mut result = vec![];
    let mut parser = Parser::of_stream(&tokens);
    while parser.token.kind != TokenKind::Eof {
        let vis = parser.parse_visibility().ok()?;
        parser.eat_keyword(kw::Static);
        parser.eat_keyword(kw::Ref);
        let id = parser.parse_ident().ok()?;
        parser.eat(TokenKind::Colon);
        let ty = parser.parse_ty().ok()?;
        parser.eat(TokenKind::Eq);
        let expr = parser.parse_expr().ok()?;
        parser.eat(TokenKind::Semi);
        result.push((vis, id, ty, expr));
    }
    Some(result)
}
