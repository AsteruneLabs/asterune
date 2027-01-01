use serde::Serialize;

use super::*;
use crate::analysis::CallInfo;
use crate::display;
use crate::display::parameters;
use crate::lexer::TokenKind;
use crate::types::*;
use crate::workspace::Workspace;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Signature {
    pub label: String,
    pub parameters: Vec<(u32, u32)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub documentation: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignatureHelp {
    pub signatures: Vec<Signature>,
    pub active_signature: usize,
    pub active_parameter: usize,
    pub anchor: u32,
}

pub fn signature_help(workspace: &Workspace, doc: DocId, offset: u32) -> Option<SignatureHelp> {
    let analysis = workspace.analysis(doc)?;
    if in_comment(&analysis, offset) {
        return None;
    }
    let call = call_at(&analysis, offset)?;
    let active = active_argument(&analysis, call.args_span, &call.arg_spans, offset);
    let functions = callable(&analysis, call.callee);
    if functions.is_empty() {
        return None;
    }
    let env = workspace.env();
    let tree = workspace.tree();
    let mut signatures = Vec::new();
    let mut active_signature = 0;
    for (index, function) in functions.iter().enumerate() {
        let skip_self = call.method;
        let params = parameters(&analysis.store, env, tree, function, skip_self);
        let mut label = format!("{}(", call.name);
        let mut ranges = Vec::new();
        for (position, param) in params.iter().enumerate() {
            if position > 0 {
                label.push_str(", ");
            }
            let start = label.len() as u32;
            label.push_str(param);
            ranges.push((start, label.len() as u32));
        }
        label.push(')');
        let returns = display::signature(&analysis.store, env, tree, "", function, skip_self);
        if let Some(at) = returns.find("): ") {
            label.push_str(&returns[at + 1..]);
        }
        let fits =
            active < params.len() || function.vararg.is_some() || function.vararg_pack.is_some();
        if fits && active_signature == 0 && index > 0 && active >= functions[0].params.len() {
            active_signature = index;
        }
        signatures.push(Signature {
            label,
            parameters: ranges,
            documentation: doc_text(function.doc.as_deref()),
        });
    }
    let parameter_count = signatures[active_signature].parameters.len();
    let variadic = functions[active_signature].vararg.is_some()
        || functions[active_signature].vararg_pack.is_some();
    let active_parameter = if variadic && active >= parameter_count {
        parameter_count.saturating_sub(1)
    } else {
        active
    };
    Some(SignatureHelp {
        signatures,
        active_signature,
        active_parameter,
        anchor: call.args_span.start,
    })
}

pub(crate) fn callable(analysis: &Analysis, callee: TypeId) -> Vec<std::sync::Arc<FunctionType>> {
    match analysis.store.get(callee) {
        Type::Function(function) => vec![function.clone()],
        Type::Intersection(parts) => parts
            .iter()
            .filter_map(|part| analysis.store.function_arc(*part))
            .collect(),
        Type::Union(parts) => parts
            .iter()
            .filter_map(|part| analysis.store.function_arc(*part))
            .take(1)
            .collect(),
        _ => Vec::new(),
    }
}

pub(crate) fn call_at(analysis: &Analysis, offset: u32) -> Option<&CallInfo> {
    analysis
        .calls
        .iter()
        .filter(|call| {
            let span = call.args_span;
            let opens = analysis.source.as_bytes().get(span.start as usize) == Some(&b'(');
            let closed = analysis
                .source
                .as_bytes()
                .get(span.end.saturating_sub(1) as usize)
                == Some(&b')');
            let open_to = || {
                let tokens = &analysis.parsed.tokens;
                let next = tokens.partition_point(|token| token.span.start < span.end);
                tokens
                    .get(next)
                    .filter(|token| token.kind != TokenKind::Eof)
                    .is_none_or(|token| offset <= token.span.start)
            };
            opens
                && span.start < offset
                && (offset < span.end
                    || (!closed && open_to())
                    || span.end == span.start + 1 && offset == span.end)
        })
        .min_by_key(|call| call.args_span.len())
}

pub(crate) fn active_argument(
    analysis: &Analysis,
    args: Span,
    arg_spans: &[Span],
    offset: u32,
) -> usize {
    let mut depth = 0i32;
    let mut commas = 0;
    for token in &analysis.parsed.tokens {
        if token.span.start <= args.start {
            continue;
        }
        if token.span.start >= offset {
            break;
        }
        if arg_spans
            .iter()
            .any(|arg| arg.start <= token.span.start && token.span.end <= arg.end)
        {
            continue;
        }
        match token.kind {
            TokenKind::LeftParen | TokenKind::LeftBrace | TokenKind::LeftBracket => depth += 1,
            TokenKind::RightParen | TokenKind::RightBrace | TokenKind::RightBracket => depth -= 1,
            TokenKind::Comma if depth == 0 => commas += 1,
            _ => {}
        }
    }
    commas
}
